package ai.humem.tiervec;

import com.sun.management.OperatingSystemMXBean;
import java.io.IOException;
import java.lang.management.ManagementFactory;
import java.nio.file.Files;
import java.nio.file.Path;
import java.time.Instant;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.HashMap;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.concurrent.locks.LockSupport;

/**
 * The timed rules of the agent-memory benchmark (docs/AGENT-MEMORY-BENCHMARK.md, "Rules for a timed run"; issue #159). It replays the writes and
 * searches of one runbook (one collection) into one arm at an offered rate: operation {@code i} is scheduled at {@code start + i / rate}, and a
 * late operation does not move the schedule, so a slow operation delays the ones behind it and that waiting counts. Latency runs from the
 * scheduled start to the return. A write is finished when a search sees it, so the refresh of an arm that needs one is inside the write.
 * Checkpoints, exact answers, probes, and violation counts are not done here: the untimed replay ({@link AgentMemory}) has to pass first.
 *
 * <p>One offered rate is one rung of the ladder and has a fresh arm. A rung is sustained when the backlog (the lateness of the last operation
 * minus that of the first measured one) is at most {@code --backlog-ms} and no write failed. The first {@code --warmup} share of the
 * operations is not measured. Per rung it reports latency (p50, p99, maximum, count) of writes and searches, the achieved rate, process CPU
 * time per 1,000 operations, rows built per row written, and memory per live row (heap after full collections, {@code VmRSS}, {@code VmHWM},
 * {@code RssFile}, and {@code bytesHeld}). For an arm that persists it also times a restart, after a clean stop and after a kill with writes
 * that were not persisted, split into the open, the log, and the first correct answer. The page cache is not dropped.
 *
 * <p>Options are {@code --key value} pairs, see {@link #defaults()}. Exit code 1 when a write failed, a restart answered wrongly, or no
 * rung was sustained and {@code --require-sustained} is true; 2 for a wrong option. {@code --self-test true} runs the checks of its own
 * arithmetic.
 */
public final class AgentMemoryTimed {

    private AgentMemoryTimed() {}

    static Map<String, String> defaults() {
        Map<String, String> d = new LinkedHashMap<>();
        d.put("variant", "tier tier"); // 'name arm key=value ...'
        d.put("rows", "3000"); // live rows of the collection
        d.put("seed", "1");
        d.put("dim", "64");
        d.put("mix", "read"); // read: 4 searches per written row; write: 1 search per 8 written rows
        d.put("turnover", "3");
        d.put("rates", "2000,8000"); // the ladder: offered operations per second, a batch is one operation
        d.put("warmup", "0.2"); // the first share of the operations, not measured
        d.put("backlog-ms", "1000"); // a rung is sustained when the backlog grows by at most this
        d.put("max-ops", "0"); // the first operations of the runbook only (0: all)
        d.put("restarts", "clean,kill"); // which restarts to time, or none
        d.put("kill-tail", "0.1"); // the share of the operations that a kill leaves unpersisted
        d.put("require-sustained", "false"); // fail when no rung is sustained
        d.put("host-label", "unlabelled");
        d.put("out", "target/agent-memory-timed/out");
        d.put("runbook", ""); // a runbook file (Runbook.write) to replay instead of generating one: every engine of one study reads the same bytes
        d.put("write-runbook", ""); // generate the runbook, write it to this file, print its SHA-256, and stop
        d.put("pool", ""); // a pool of real vectors (research/632-churn/prep_pool_bin.py) instead of generated ones: 8 clusters, 768 dimensions
        d.put("latent", "0"); // the kind of data of the generator, see Runbook
        d.put("window-ops", "0"); // the operations after the load that are replayed (0: all)
        d.put("score-queries", "0"); // after the window (untimed): recall at 10 of this many queries against exact search over the live rows (0: none)
        d.put("self-test", "false");
        return d;
    }

    /** nearest rank percentile of a sorted array, {@code p} in (0, 1]; 0 for an empty one */
    static long percentile(long[] sorted, double p) {
        if (sorted.length == 0) return 0;
        int rank = (int) Math.ceil(p * sorted.length);
        return sorted[Math.min(sorted.length, Math.max(1, rank)) - 1];
    }

    /** whether a rung is sustained: the lateness of the last operation grew by at most the limit and no write failed */
    static boolean sustained(long firstLateNs, long lastLateNs, long backlogLimitNs, long refused) {
        return refused == 0 && lastLateNs - firstLateNs <= backlogLimitNs;
    }

    private record Rung(
        double rate,
        long operations,
        long writes,
        long searches,
        long refused,
        double windowSeconds,
        double achievedOps,
        double writeRowsPerSecond,
        long[] writeLat,
        long[] searchLat,
        long backlogNs,
        boolean sustained,
        double cpuPer1000,
        double rowsBuiltPerRowWritten,
        long liveRows,
        double heapPerRow,
        double bytesHeldPerRow,
        long rssBytes,
        long rssPeakBytes,
        long rssFileBytes,
        long rssDeltaBytes,
        long hwmDeltaBytes,
        double recall,
        int scored,
        String failure
    ) {}

    private static final class Plan {

        final List<Runbook.Op> ops = new ArrayList<>();
        final Map<Long, float[]> live = new HashMap<>();
        /** the operations before the first checkpoint of the runbook: the load, which is not measured */
        int loadOps = -1;
    }

    /** the writes and searches of the first collection, cut at {@code maxOps}, and the live rows at the end */
    private static Plan plan(Runbook runbook, int maxOps, int windowOps) {
        Plan p = new Plan();
        for (Runbook.Op op : runbook.collections.get(0)) {
            switch (op.kind()) {
                case SEARCH -> p.ops.add(op);
                case BATCH -> {
                    p.ops.add(op);
                    for (Runbook.Op w : op.writes()) track(p.live, w);
                }
                case CREATE, UPDATE, DELETE, REUSE -> {
                    p.ops.add(op);
                    track(p.live, op);
                }
                case CHECKPOINT -> {
                    if (p.loadOps < 0) p.loadOps = p.ops.size(); // not a timed operation; the first one ends the load
                }
                default -> {
                } // filtered searches and restarts: not part of a timed run
            }
            if (maxOps > 0 && p.ops.size() >= maxOps) break;
            if (windowOps > 0 && p.loadOps >= 0 && p.ops.size() >= p.loadOps + windowOps) break;
        }
        if (p.loadOps < 0) p.loadOps = p.ops.size();
        return p;
    }

    private static void track(Map<Long, float[]> live, Runbook.Op w) {
        if (w.kind() == Runbook.Kind.DELETE) live.remove(w.id());
        else live.put(w.id(), w.vec());
    }

    private static int rowsWritten(Runbook.Op op) {
        if (op.kind() == Runbook.Kind.BATCH) {
            int n = 0;
            for (Runbook.Op w : op.writes()) if (w.kind() != Runbook.Kind.DELETE) n++;
            return n;
        }
        return op.kind() == Runbook.Kind.SEARCH || op.kind() == Runbook.Kind.DELETE ? 0 : 1;
    }

    /** applies one write operation, maintenance included, and makes it visible to the next search */
    private static void apply(MemoryArm arm, Runbook.Op op) {
        if (op.kind() == Runbook.Kind.BATCH) {
            if (arm.atomicBatches()) {
                arm.applyBatch(op.writes());
            } else {
                for (Runbook.Op w : op.writes()) single(arm, w);
            }
        } else {
            single(arm, op);
        }
        arm.maintain();
        arm.refresh();
    }

    private static void single(MemoryArm arm, Runbook.Op w) {
        if (w.kind() == Runbook.Kind.DELETE) arm.delete(w.id());
        else arm.put(w.id(), w.vec());
    }

    private static long usedHeap() {
        for (int i = 0; i < 3; i++) System.gc();
        return ManagementFactory.getMemoryMXBean().getHeapMemoryUsage().getUsed();
    }

    private static void waitUntil(long target) {
        for (long left = target - System.nanoTime(); left > 0; left = target - System.nanoTime()) {
            if (left > 200_000) LockSupport.parkNanos(left - 100_000);
            else Thread.onSpinWait();
        }
    }

    private static Rung rung(MemoryArm.Variant variant, int dim, Plan plan, double rate, double warmup, long backlogLimitNs, int scoreQueries) {
        OperatingSystemMXBean os = (OperatingSystemMXBean) ManagementFactory.getOperatingSystemMXBean();
        int n = plan.ops.size();
        // the load is not measured, and neither is the first share of the operations after it
        int warm = plan.loadOps + (int) ((n - plan.loadOps) * warmup);
        if (warm >= n) throw new IllegalArgumentException(
            "no operation is left to measure after the load (" + plan.loadOps + " operations) and the warm-up: raise --max-ops or lower --warmup"
        );
        long[] writeLat = new long[n],
            searchLat = new long[n];
        long heapBase = usedHeap();
        // the memory of the engine is what the process holds beyond what it held before the engine opened (the runbook is in the heap of this
        // program): the resident set before, and the peak after the peak counter was reset (clear_refs 5)
        long rssBase = Bench.statusKb("VmRSS") * 1024;
        resetPeak();
        int nw = 0,
            ns = 0;
        long refused = 0,
            writtenRows = 0;
        String failure = null;
        long cpu0 = 0,
            built0 = 0,
            firstLate = 0,
            lastLate = 0,
            windowStart = 0,
            windowEnd = 0;
        int measured = 0;
        MemoryArm arm = variant.open(dim);
        try {
            long start = 0;
            arm.beginLoad();
            for (int i = 0; i < n; i++) {
                Runbook.Op op = plan.ops.get(i);
                if (i < plan.loadOps) {
                    // the load is not paced and not measured
                    if (op.kind() != Runbook.Kind.SEARCH) apply(arm, op);
                    continue;
                }
                if (i == plan.loadOps) {
                    arm.endLoad();
                    start = System.nanoTime() + 20_000_000L;
                }
                long sched = start + (long) (((i - plan.loadOps) * 1e9) / rate);
                waitUntil(sched);
                if (i == warm) {
                    cpu0 = os.getProcessCpuTime();
                    built0 = arm.rowsBuilt();
                    windowStart = sched;
                }
                boolean isSearch = op.kind() == Runbook.Kind.SEARCH;
                boolean failed = false;
                try {
                    if (isSearch) arm.search(op.vec(), MemoryReplay.K, null);
                    else apply(arm, op);
                } catch (RuntimeException e) {
                    failed = true;
                    refused++;
                    failure = "operation " + i + " (" + op.kind() + "): " + e;
                }
                long done = System.nanoTime();
                if (i >= warm) {
                    long lat = done - sched;
                    if (isSearch) searchLat[ns++] = lat;
                    else {
                        writeLat[nw++] = lat;
                        if (!failed) writtenRows += rowsWritten(op);
                    }
                    if (measured++ == 0) firstLate = lat;
                    lastLate = lat;
                    windowEnd = done;
                }
                if (failed) break;
            }
            long cpu1 = os.getProcessCpuTime();
            long built1 = arm.rowsBuilt();
            String arm_failure = arm.failure();
            if (arm_failure != null) {
                refused++;
                failure = "maintenance: " + arm_failure;
            }
            double seconds = Math.max(1e-9, (windowEnd - windowStart) / 1e9);
            long live = plan.live.size();
            // before the sorted copies exist, so that the latency arrays (allocated before the baseline) are the only ones in both samples
            long heapAfter = usedHeap();
            long[] wl = Arrays.copyOf(writeLat, nw),
                sl = Arrays.copyOf(searchLat, ns);
            Arrays.sort(wl);
            Arrays.sort(sl);
            long bytesHeld = arm.bytesHeld();
            long rss = Bench.statusKb("VmRSS") * 1024,
                hwm = Bench.statusKb("VmHWM") * 1024,
                file = Bench.statusKb("RssFile") * 1024;
            double recall = 0;
            int scored = 0;
            if (scoreQueries > 0) {
                // untimed, after the memory was read
                Object[] r = score(arm, plan, scoreQueries);
                recall = (double) r[0];
                scored = (int) r[1];
            }
            double cpuPer1000 = measured == 0 ? 0 : ((cpu1 - cpu0) / 1e9 / measured) * 1000.0;
            return new Rung(
                rate,
                measured,
                nw,
                ns,
                refused,
                seconds,
                measured / seconds,
                writtenRows / seconds,
                wl,
                sl,
                lastLate - firstLate,
                sustained(firstLate, lastLate, backlogLimitNs, refused),
                cpuPer1000,
                writtenRows == 0 ? 0 : (double) (built1 - built0) / writtenRows,
                live,
                (double) (heapAfter - heapBase) / live,
                (double) bytesHeld / live,
                rss,
                hwm,
                file,
                rss - rssBase,
                hwm - rssBase,
                recall,
                scored,
                failure
            );
        } finally {
            arm.close();
        }
    }

    /** resets the peak resident set (VmHWM) of this process, so that the peak after it is the peak of the engine and what was there before */
    private static void resetPeak() {
        try {
            Files.writeString(Path.of("/proc/self/clear_refs"), "5");
        } catch (IOException e) {
            throw new IllegalStateException("cannot reset VmHWM through /proc/self/clear_refs: " + e);
        }
    }

    /**
     * Recall at 10 of {@code count} queries (search operations of the plan, spread evenly) against exact search over the live rows of the
     * plan, which are the rows the arm holds when the window has ended. The vectors have length 1, so the dot product is the cosine.
     * Returns {recall, queries scored}.
     */
    private static Object[] score(MemoryArm arm, Plan plan, int count) {
        List<float[]> all = new ArrayList<>();
        for (Runbook.Op op : plan.ops) if (op.kind() == Runbook.Kind.SEARCH) all.add(op.vec());
        int step = Math.max(1, all.size() / count);
        List<float[]> picked = new ArrayList<>();
        for (int i = 0; i < all.size() && picked.size() < count; i += step) picked.add(all.get(i));
        long[] ids = new long[plan.live.size()];
        float[][] vecs = new float[ids.length][];
        int m = 0;
        for (Map.Entry<Long, float[]> e : plan.live.entrySet()) {
            ids[m] = e.getKey();
            vecs[m++] = e.getValue();
        }
        final int k = MemoryReplay.K;
        double[] per = new double[picked.size()];
        java.util.stream.IntStream.range(0, picked.size())
            .parallel()
            .forEach(qi -> {
                float[] q = picked.get(qi);
                java.util.PriorityQueue<long[]> heap = new java.util.PriorityQueue<>((a, b) ->
                    Float.compare(Float.intBitsToFloat((int) a[0]), Float.intBitsToFloat((int) b[0]))
                );
                for (int r = 0; r < vecs.length; r++) {
                    float dot = 0;
                    float[] v = vecs[r];
                    for (int d = 0; d < v.length; d++) dot += v[d] * q[d];
                    if (heap.size() < k) heap.add(new long[] { Float.floatToIntBits(dot), ids[r] });
                    else if (dot > Float.intBitsToFloat((int) heap.peek()[0])) {
                        heap.poll();
                        heap.add(new long[] { Float.floatToIntBits(dot), ids[r] });
                    }
                }
                java.util.Set<Long> exact = new java.util.HashSet<>();
                for (long[] h : heap) exact.add(h[1]);
                int hit = 0;
                for (Hit h : arm.search(q, k, null)) if (exact.contains(h.id())) hit++;
                per[qi] = (double) hit / Math.min(k, ids.length);
            });
        double sum = 0;
        for (double x : per) sum += x;
        return new Object[] { per.length == 0 ? 0.0 : sum / per.length, per.length };
    }

    private record Restart(String mode, boolean supported, double openMs, double logMs, double firstAnswerMs, long logWrites, long probes, long misses) {}

    /**
     * Loads the plan (untimed), persists, and for a kill applies the last {@code killTail} share of the operations before the stop. Then it
     * times the open, the log of the writes that were not persisted, and the answers: every probe is a search with the vector of a live
     * row, correct when the row's own id is among the hits. The first correct answer ends {@code firstAnswerMs}.
     */
    private static Restart restart(MemoryArm.Variant variant, int dim, Plan plan, boolean kill, double killTail) {
        MemoryArm arm = variant.open(dim);
        try {
            if (!arm.persists()) return new Restart(kill ? "kill" : "clean", false, 0, 0, 0, 0, 0, 0);
            int n = plan.ops.size();
            int cut = kill ? (int) (n * (1 - killTail)) : n;
            for (int i = 0; i < cut; i++) if (plan.ops.get(i).kind() != Runbook.Kind.SEARCH) apply(arm, plan.ops.get(i));
            arm.persist();
            for (int i = cut; i < n; i++) if (plan.ops.get(i).kind() != Runbook.Kind.SEARCH) apply(arm, plan.ops.get(i));
            long t0 = System.nanoTime();
            arm.reopen();
            long t1 = System.nanoTime();
            long logWrites = 0;
            for (int i = cut; i < n; i++) {
                Runbook.Op op = plan.ops.get(i);
                if (op.kind() == Runbook.Kind.SEARCH) continue;
                apply(arm, op);
                logWrites += op.kind() == Runbook.Kind.BATCH ? op.writes().size() : 1;
            }
            long t2 = System.nanoTime();
            List<Long> ids = new ArrayList<>(plan.live.keySet());
            ids.sort(Long::compare);
            int step = Math.max(1, ids.size() / 200);
            long probes = 0,
                misses = 0,
                firstOk = -1;
            for (int j = 0; j < ids.size(); j += step) {
                long id = ids.get(j);
                boolean ok = false;
                for (Hit h : arm.search(plan.live.get(id), MemoryReplay.K, null)) ok |= h.id() == id;
                if (ok && firstOk < 0) firstOk = System.nanoTime();
                probes++;
                if (!ok) misses++;
            }
            return new Restart(
                kill ? "kill" : "clean",
                true,
                (t1 - t0) / 1e6,
                (t2 - t1) / 1e6,
                firstOk < 0 ? -1 : (firstOk - t0) / 1e6,
                logWrites,
                probes,
                misses
            );
        } finally {
            arm.close();
        }
    }

    public static void main(String[] args) throws IOException {
        Map<String, String> o = defaults();
        try {
            if (args.length % 2 != 0) throw new IllegalArgumentException("options are --key value pairs");
            for (int i = 0; i < args.length; i += 2) {
                if (!args[i].startsWith("--") || !o.containsKey(args[i].substring(2))) {
                    throw new IllegalArgumentException("bad option " + args[i] + " (options are --key value pairs: " + o.keySet() + ")");
                }
                o.put(args[i].substring(2), args[i + 1]);
            }
        } catch (IllegalArgumentException e) {
            System.err.println(e);
            System.exit(2);
        }
        if (o.get("self-test").equals("true")) System.exit(selfTest());
        MemoryArm.Variant variant;
        String runbookSha = "generated";
        List<Double> rates = new ArrayList<>();
        Plan plan;
        int dim = Integer.parseInt(o.get("dim"));
        double warmup = Double.parseDouble(o.get("warmup")),
            killTail = Double.parseDouble(o.get("kill-tail"));
        long backlogNs = Long.parseLong(o.get("backlog-ms")) * 1_000_000L;
        try {
            variant = MemoryArm.Variant.parse(o.get("variant"));
            // the timed plan has no checkpoints, and the hook that sets up a reopened tier is a checkpoint hook (MemoryArm.Tier.beforeCheckpoint)
            if (variant.settings().containsKey("reopen") || "MAPPED".equalsIgnoreCase(variant.settings().get("vectorStorage"))) {
                throw new IllegalArgumentException(
                    "a timed run does not take reopen or vectorStorage=MAPPED yet: the plan has no checkpoint that sets them up"
                );
            }
            for (String r : o.get("rates").split(",")) rates.add(Double.parseDouble(r.strip()));
            if (rates.isEmpty() || rates.stream().anyMatch(r -> !(r > 0))) throw new IllegalArgumentException("--rates are positive numbers");
            for (int i = 1; i < rates.size(); i++) if (rates.get(i) <= rates.get(i - 1)) throw new IllegalArgumentException("--rates increase");
            if (!(warmup >= 0 && warmup < 1) || !(killTail > 0 && killTail < 1)) throw new IllegalArgumentException("--warmup and --kill-tail are shares");
            double spw = switch (o.get("mix")) {
                case "read" -> 4.0;
                case "write" -> 0.125;
                default -> throw new IllegalArgumentException("--mix is read or write");
            };
            int rows = Integer.parseInt(o.get("rows"));
            Runbook runbook;
            if (!o.get("runbook").isEmpty()) {
                Runbook.Read read = Runbook.read(Path.of(o.get("runbook")));
                runbook = read.runbook();
                dim = runbook.params.dim();
                runbookSha = read.sha256();
            } else {
                boolean real = !o.get("pool").isEmpty();
                Runbook.Params params = new Runbook.Params(
                    Long.parseLong(o.get("seed")),
                    dim,
                    rows,
                    1,
                    Double.parseDouble(o.get("turnover")),
                    real ? RealPool.CLUSTERS : Math.max(4, Math.min(16, rows / 20)),
                    spw,
                    10,
                    50,
                    50,
                    Integer.parseInt(o.get("latent"))
                );
                if (real) {
                    RealPool pool = new RealPool(Path.of(o.get("pool")), params.seed(), 2000);
                    Runbook.poolCentres = pool.centres();
                    runbook = Runbook.generate(params, pool);
                    runbookSha = "pool " + pool.describe();
                } else {
                    runbook = Runbook.generate(params);
                }
            }
            if (!o.get("write-runbook").isEmpty()) {
                String sha = runbook.write(Path.of(o.get("write-runbook")));
                System.out.println("RUNBOOK sha256=" + sha + " params=" + runbook.params.describe());
                System.exit(0);
            }
            plan = plan(runbook, Integer.parseInt(o.get("max-ops")), Integer.parseInt(o.get("window-ops")));
            if (plan.loadOps + (int) ((plan.ops.size() - plan.loadOps) * warmup) >= plan.ops.size()) {
                throw new IllegalArgumentException(
                    "no operation is left to measure after the load (" +
                        plan.loadOps +
                        " of " +
                        plan.ops.size() +
                        " operations): raise --max-ops or lower --warmup"
                );
            }
        } catch (IllegalArgumentException | IOException e) {
            System.err.println(e);
            System.exit(2);
            return;
        }
        List<String> lines = new ArrayList<>();
        lines.add("AGENT-MEMORY-TIMED format=1");
        lines.add(
            "RUN started=" +
                Instant.now() +
                " host=" +
                o.get("host-label") +
                " jdk=" +
                System.getProperty("java.runtime.version") +
                " arch=" +
                System.getProperty("os.arch") +
                " kernels=" +
                (Kernels.VECTOR ? "vector" : "scalar") +
                " cpus=" +
                Runtime.getRuntime().availableProcessors() +
                " cpusAllowed=" +
                cpusAllowed() +
                " pagecache=not dropped"
        );
        lines.add("OPTIONS " + o);
        lines.add("RUNBOOK sha256=" + runbookSha + " dim=" + dim);
        long writesInPlan = plan.ops
            .stream()
            .filter(x -> x.kind() != Runbook.Kind.SEARCH)
            .count();
        lines.add(
            "PLAN operations=" +
                plan.ops.size() +
                " writeOperations=" +
                writesInPlan +
                " liveRowsAtEnd=" +
                plan.live.size() +
                " variant=" +
                variant.name() +
                " settings=" +
                variant.describe()
        );
        int failures = 0;
        boolean anySustained = false;
        double bestSustainedRows = 0;
        for (double rate : rates) {
            Rung r = rung(variant, dim, plan, rate, warmup, backlogNs, Integer.parseInt(o.get("score-queries")));
            lines.add(
                String.format(
                    java.util.Locale.ROOT,
                    "RUNG rate=%.1f sustained=%s operations=%d achievedOps=%.1f backlogMs=%.1f refused=%d writeRowsPerSecond=%.1f writeLatencyUs" +
                        "(p50=%d p99=%d max=%d n=%d) searchLatencyUs(p50=%d p99=%d max=%d n=%d) cpuSecondsPer1000Ops=%.4f rowsBuiltPerRowWritten=%.3f" +
                        " liveRows=%d heapBytesPerRow=%.1f bytesHeldPerRow=%.1f vmRssBytes=%d vmHwmBytes=%d rssFileBytes=%d rssDeltaBytes=%d hwmDeltaBytes=%d recallAt10=%.4f scoredQueries=%d%s",
                    r.rate(),
                    r.sustained(),
                    r.operations(),
                    r.achievedOps(),
                    r.backlogNs() / 1e6,
                    r.refused(),
                    r.writeRowsPerSecond(),
                    percentile(r.writeLat(), 0.5) / 1000,
                    percentile(r.writeLat(), 0.99) / 1000,
                    percentile(r.writeLat(), 1.0) / 1000,
                    r.writeLat().length,
                    percentile(r.searchLat(), 0.5) / 1000,
                    percentile(r.searchLat(), 0.99) / 1000,
                    percentile(r.searchLat(), 1.0) / 1000,
                    r.searchLat().length,
                    r.cpuPer1000(),
                    r.rowsBuiltPerRowWritten(),
                    r.liveRows(),
                    r.heapPerRow(),
                    r.bytesHeldPerRow(),
                    r.rssBytes(),
                    r.rssPeakBytes(),
                    r.rssFileBytes(),
                    r.rssDeltaBytes(),
                    r.hwmDeltaBytes(),
                    r.recall(),
                    r.scored(),
                    r.failure() == null ? "" : " failure=" + r.failure().replace(' ', '_')
                )
            );
            if (r.refused() > 0) failures++;
            if (r.sustained()) {
                anySustained = true;
                bestSustainedRows = r.writeRowsPerSecond();
            }
        }
        lines.add(
            String.format(
                java.util.Locale.ROOT,
                "SUSTAINED any=%s highestSustainedRate=%s writeRowsPerSecondAtIt=%.1f",
                anySustained,
                highest(rates, lines),
                bestSustainedRows
            )
        );
        for (String mode : o.get("restarts").split(",")) {
            if (mode.isBlank() || mode.equals("none")) continue;
            if (!mode.equals("clean") && !mode.equals("kill")) {
                System.err.println("--restarts is a list of clean and kill, or none");
                System.exit(2);
            }
            Restart x = restart(variant, dim, plan, mode.equals("kill"), killTail);
            lines.add(
                x.supported()
                    ? String.format(
                          java.util.Locale.ROOT,
                          "RESTART mode=%s openMs=%.2f logMs=%.2f firstAnswerMs=%.2f logWrites=%d probes=%d misses=%d",
                          x.mode(),
                          x.openMs(),
                          x.logMs(),
                          x.firstAnswerMs(),
                          x.logWrites(),
                          x.probes(),
                          x.misses()
                      )
                    : "RESTART mode=" + x.mode() + " supported=false (the arm persists nothing)"
            );
            if (x.supported() && (x.misses() > 0 || x.firstAnswerMs() < 0)) failures++;
        }
        if (o.get("require-sustained").equals("true") && !anySustained) failures++;
        lines.add("SUMMARY status=" + (failures == 0 ? "OK" : "FAILED") + " failures=" + failures);
        Path out = Path.of(o.get("out"));
        Files.createDirectories(out);
        Files.write(out.resolve("result.txt"), lines);
        lines.forEach(System.out::println);
        System.exit(failures == 0 ? 0 : 1);
    }

    /** the highest rate of the lines that says sustained=true, or none */
    private static String highest(List<Double> rates, List<String> lines) {
        String best = "none";
        for (String l : lines) {
            if (l.startsWith("RUNG ") && l.contains(" sustained=true ")) best = l.split(" ")[1].substring("rate=".length());
        }
        return best;
    }

    private static String cpusAllowed() {
        for (String l : Bench.readLines("/proc/self/status")) if (l.startsWith("Cpus_allowed_list:")) return l.substring(18).trim();
        return "unknown";
    }

    private static int selfTest() {
        int bad = 0;
        long[] s = { 1, 2, 3, 4, 5, 6, 7, 8, 9, 10 };
        if (percentile(s, 0.5) != 5 || percentile(s, 0.99) != 10 || percentile(s, 1.0) != 10 || percentile(new long[0], 0.5) != 0) bad++;
        if (!sustained(5, 400, 500, 0) || sustained(5, 600, 500, 0) || sustained(5, 6, 500, 1)) bad++;
        // a known runbook: 4 writes, 2 searches, one delete; the plan keeps the order and the live rows
        Runbook.Op c = Runbook.Op.write(Runbook.Kind.CREATE, 1, new float[] { 1, 0 }),
            d = Runbook.Op.write(Runbook.Kind.DELETE, 1, null);
        Map<Long, float[]> live = new HashMap<>();
        track(live, c);
        track(live, Runbook.Op.write(Runbook.Kind.CREATE, 2, new float[] { 0, 1 }));
        track(live, d);
        if (live.size() != 1 || !live.containsKey(2L)) bad++;
        if (rowsWritten(Runbook.Op.batch(List.of(c, d))) != 1 || rowsWritten(d) != 0 || rowsWritten(Runbook.Op.search(new float[] { 1, 0 })) != 0) bad++;
        System.out.println(bad == 0 ? "SELFTEST-OK" : "SELFTEST-FAILURE " + bad);
        return bad == 0 ? 0 : 1;
    }
}
