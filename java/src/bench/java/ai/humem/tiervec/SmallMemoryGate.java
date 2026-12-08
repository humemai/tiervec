package ai.humem.tiervec;

import java.io.IOException;
import java.io.InputStream;
import java.lang.management.ManagementFactory;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.Collections;
import java.util.Comparator;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.PriorityQueue;
import java.util.Properties;
import java.util.Random;
import java.util.SplittableRandom;
import java.util.concurrent.Executor;
import java.util.concurrent.LinkedBlockingQueue;
import java.util.concurrent.ScheduledThreadPoolExecutor;
import java.util.concurrent.ThreadFactory;
import java.util.concurrent.ThreadPoolExecutor;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicLong;
import java.util.stream.Stream;

/**
 * The small-memory gates of issue #331 (docs/BENCHMARKS.md, "The small-memory gates"): thousands of small collections on one machine, one
 * {@link TieredIndex} per collection, one {@link HostEnv} for all, the library's defaults, and no call of {@code sealNow}. The program prints
 * one line per check (gates 1 to 7, 9 and 10 of the issue) against the pass values of {@value #POSTED}. Gate 8 (one hour of mixed load) and
 * gate 11 (SIGKILLs across many collections) are not in this program yet: they print {@code NOT-RUN}, and the exit code says so.
 *
 * <p>Commands: {@code gate} (the default) and {@code self-check}. Exit code 0: every gate was measured and passed; 1: a check failed; 2: a wrong
 * option; 3: nothing failed but a gate was not measured or not run (with {@code --report-only}: 0 when every check of the measured gates ran,
 * so that a run that is expected to miss a bar still ends green and its figures are the result). The result is {@code result.txt} and
 * {@code gates.tsv} in {@code --dir}.
 *
 * <p>The host has a timer by default ({@code --host-timer false} gives it none, so that the library asks for {@code maintain()} calls instead):
 * a task that the library hands to the timer is not cancelled when its tier closes, so a timer that has one keeps the closed tier until the task
 * runs, which gate 1 shows.
 *
 * <p>The vectors are generated (clustered unit vectors, seeded): the issue asks for real vectors at 768 and 1,536 dimensions, and this first
 * program says {@code data=generated} on every result line. The memory and latency of a collection depend on its rows and dimensions, not on
 * their values, except for recall, which the generated clusters do not stress as real embeddings do.
 */
public final class SmallMemoryGate {
    private SmallMemoryGate() {}

    static final String POSTED = "results/331/bars.properties";
    static final int K = 10, ID_BITS = 20, TOPICS = 8;
    /** rows of the four sizes of the mix, and how many collections of each per scale step (10,000 collections at scale 10) */
    static final int[] SIZES = {20, 200, 2000, 20000};
    static final int[] MIX = {80, 15, 4, 1};
    static final long SEED = 331L;
    static final String PASS = "PASS", FAIL = "FAIL", NOT_MEASURED = "NOT-MEASURED", NOT_RUN = "NOT-RUN";

    // ---------------------------------------------------------------- pure helpers

    static long mix(long a, long b, long c) {
        long z = SEED * 0x9E3779B97F4A7C15L + a;
        z = (z ^ (z >>> 30)) * 0xBF58476D1CE4E5B9L + b;
        z = (z ^ (z >>> 27)) * 0x94D049BB133111EBL + c;
        return z ^ (z >>> 31);
    }

    static long id(int c, int i) {
        return ((long) c << ID_BITS) | i;
    }

    /** the rows of each collection: the mix of the issue scaled by {@code scale} (10 gives 10,000 collections), in a seeded order */
    static int[] shape(int scale, boolean smoke) {
        int[] counts = smoke ? new int[] {8, 2, 1, 0} : new int[] {MIX[0] * scale, MIX[1] * scale, MIX[2] * scale, MIX[3] * scale};
        List<Integer> l = new ArrayList<>();
        for (int s = 0; s < SIZES.length; s++) for (int i = 0; i < counts[s]; i++) l.add(SIZES[s]);
        Collections.shuffle(l, new Random(SEED));
        return l.stream().mapToInt(Integer::intValue).toArray();
    }

    static int sizeClass(int rows) {
        for (int s = 0; s < SIZES.length; s++) if (rows == SIZES[s]) return s;
        throw new IllegalArgumentException("rows " + rows);
    }

    static double percentile(long[] sorted, double p) {
        if (sorted.length == 0) return Double.NaN;
        int k = (int) Math.ceil(p * sorted.length) - 1;
        return sorted[Math.max(0, Math.min(sorted.length - 1, k))];
    }

    static float[] vec(int c, int i, int dim) {
        SplittableRandom r = new SplittableRandom(mix(c, i, 1));
        int topic = r.nextInt(TOPICS);
        SplittableRandom cr = new SplittableRandom(mix(c, topic, 7));
        float[] v = new float[dim];
        double[] center = new double[dim];
        double cn = 0, vn = 0;
        for (int d = 0; d < dim; d++) {
            center[d] = cr.nextGaussian();
            cn += center[d] * center[d];
        }
        cn = Math.sqrt(cn);
        for (int d = 0; d < dim; d++) {
            double x = center[d] / cn + 0.5 * r.nextGaussian() / Math.sqrt(dim);
            v[d] = (float) x;
            vn += x * x;
        }
        float inv = (float) (1.0 / Math.sqrt(vn));
        for (int d = 0; d < dim; d++) v[d] *= inv;
        return v;
    }

    /** a query: a new point near a random row of collection c */
    static float[] query(int c, int rows, int j, int dim) {
        SplittableRandom r = new SplittableRandom(mix(c, j, 3));
        float[] v = vec(c, r.nextInt(rows), dim);
        double n = 0;
        for (int d = 0; d < dim; d++) {
            v[d] += (float) (0.2 * r.nextGaussian() / Math.sqrt(dim));
            n += (double) v[d] * v[d];
        }
        float inv = (float) (1.0 / Math.sqrt(n));
        for (int d = 0; d < dim; d++) v[d] *= inv;
        return v;
    }

    /** the ids of the exact top k by dot product (the vectors are unit length) over rows 0..rows-1 of collection c */
    static long[] exact(int c, int rows, float[] q, int dim, int k) {
        PriorityQueue<double[]> heap = new PriorityQueue<>(Comparator.comparingDouble(a -> a[0]));
        for (int i = 0; i < rows; i++) {
            float[] v = vec(c, i, dim);
            double s = 0;
            for (int d = 0; d < dim; d++) s += (double) q[d] * v[d];
            if (heap.size() < k) heap.add(new double[] {s, i});
            else if (s > heap.peek()[0]) {
                heap.poll();
                heap.add(new double[] {s, i});
            }
        }
        long[] out = new long[heap.size()];
        int n = 0;
        for (double[] e : heap) out[n++] = id(c, (int) e[1]);
        return out;
    }

    static double overlap(long[] truth, Hit[] hits) {
        if (truth.length == 0) return 1.0;
        int found = 0;
        for (long t : truth) for (Hit h : hits) if (h.id() == t) {
            found++;
            break;
        }
        return (double) found / truth.length;
    }

    // ---------------------------------------------------------------- bars and results

    record Check(String gate, String name, String value, String op, String bar, String status) {}

    static final class Bars {
        final Properties p = new Properties();

        Bars(Path file) throws IOException {
            try (InputStream in = Files.newInputStream(file)) {
                p.load(new java.io.InputStreamReader(in, StandardCharsets.UTF_8));
            }
        }

        double d(String key) {
            String v = p.getProperty(key);
            if (v == null) throw new IllegalArgumentException("the bars file has no key " + key);
            return Double.parseDouble(v.trim());
        }
    }

    static final List<Check> CHECKS = new ArrayList<>();

    static String num(double v) {
        if (Double.isNaN(v)) return "NaN";
        return v == Math.rint(v) && Math.abs(v) < 1e15 ? Long.toString((long) v) : String.format(java.util.Locale.ROOT, "%.4f", v);
    }

    /** a check that passes when value <= bar */
    static void le(String gate, String name, double value, double bar) {
        CHECKS.add(new Check(gate, name, num(value), "<=", num(bar), !Double.isNaN(value) && value <= bar ? PASS : FAIL));
    }

    /** a check that passes when value >= bar */
    static void ge(String gate, String name, double value, double bar) {
        CHECKS.add(new Check(gate, name, num(value), ">=", num(bar), !Double.isNaN(value) && value >= bar ? PASS : FAIL));
    }

    static void note(String gate, String name, String why, String status) {
        CHECKS.add(new Check(gate, name, why, "", "", status));
    }

    // ---------------------------------------------------------------- the host

    static final class Env implements HostEnv, AutoCloseable {
        final ThreadPoolExecutor pool;
        final ScheduledThreadPoolExecutor timer;
        final long budget;
        final boolean timers;
        final AtomicLong permits = new AtomicLong();

        /** @param timers whether the host has a timer for {@link #schedule}; without one the library asks for {@code maintain()} calls instead */
        Env(int threads, long budgetBytes, boolean timers) {
            this.timers = timers;
            ThreadFactory f = r -> {
                Thread t = new Thread(r, "host");
                t.setDaemon(true);
                return t;
            };
            pool = new ThreadPoolExecutor(threads, threads, 0, TimeUnit.SECONDS, new LinkedBlockingQueue<>(), f);
            pool.prestartAllCoreThreads();
            timer = new ScheduledThreadPoolExecutor(1, f);
            timer.prestartAllCoreThreads();
            timer.setRemoveOnCancelPolicy(true);
            budget = budgetBytes;
        }

        @Override
        public Executor executor() {
            return pool;
        }

        @Override
        public Permit acquireBuild(BuildKind kind, long estimatedPeakBytes) {
            permits.incrementAndGet();
            return () -> {};
        }

        @Override
        public long memoryBudgetBytes() {
            return budget;
        }

        @Override
        public boolean schedule(Runnable task, long delayNanos) {
            if (!timers) return false;
            timer.schedule(task, delayNanos, TimeUnit.NANOSECONDS);
            return true;
        }

        @Override
        public void close() {
            timer.shutdownNow();
            pool.shutdownNow();
        }
    }

    // ---------------------------------------------------------------- measuring

    static long heapUsed() throws InterruptedException {
        for (int i = 0; i < 4; i++) {
            System.gc();
            Thread.sleep(150);
        }
        return ManagementFactory.getMemoryMXBean().getHeapMemoryUsage().getUsed();
    }

    static long procKb(String key) throws IOException {
        for (String line : Files.readAllLines(Path.of("/proc/self/status"))) {
            if (line.startsWith(key + ":")) return Long.parseLong(line.substring(key.length() + 1).replaceAll("[^0-9]", ""));
        }
        return -1;
    }

    static int threads() {
        return ManagementFactory.getThreadMXBean().getThreadCount();
    }

    /** the open file descriptors of this process that point below {@code dir} */
    static int fdsUnder(Path dir) throws IOException {
        Path real = dir.toRealPath();
        int n = 0;
        try (Stream<Path> s = Files.list(Path.of("/proc/self/fd"))) {
            for (Path fd : (Iterable<Path>) s::iterator) {
                try {
                    if (Files.readSymbolicLink(fd).startsWith(real)) n++;
                } catch (IOException gone) {
                    // the descriptor of the listing itself, or one that closed meanwhile
                }
            }
        }
        return n;
    }

    static void deleteTree(Path dir) throws IOException {
        if (!Files.exists(dir)) return;
        try (Stream<Path> s = Files.walk(dir)) {
            for (Path p : (Iterable<Path>) s.sorted(Comparator.reverseOrder())::iterator) Files.delete(p);
        }
    }

    static Path tierDir(Path root, int c) {
        return root.resolve(String.format("t%05d", c));
    }

    static void check(boolean ok, String what) {
        if (!ok) throw new IllegalStateException("CHECK FAILED: " + what);
    }

    static void build(TieredIndex t, int c, int rows, int dim) {
        List<TieredIndex.IdVector> adds = new ArrayList<>();
        for (int i = 0; i < rows; i++) {
            adds.add(new TieredIndex.IdVector(id(c, i), vec(c, i, dim)));
            if (adds.size() == 500 || i == rows - 1) {
                t.apply(new TieredIndex.Batch(adds, List.of()));
                adds = new ArrayList<>();
            }
        }
        check(t.awaitIdle(600_000), "tier " + c + " did not become idle");
    }

    static long[] sorted(List<Long> l) {
        long[] a = l.stream().mapToLong(Long::longValue).toArray();
        Arrays.sort(a);
        return a;
    }

    // ---------------------------------------------------------------- the gates

    static final class Options {
        final Map<String, String> m = new LinkedHashMap<>();

        String get(String k, String def) {
            return m.getOrDefault(k, def);
        }

        boolean flag(String k) {
            return m.containsKey(k);
        }
    }

    static final java.util.Set<String> OPTIONS = java.util.Set.of("dim", "scale", "threads", "memory-budget-gb", "drop-cache", "dir", "bars", "host-label",
            "report-only", "smoke", "host-timer");

    static Options parse(String[] args, int from) {
        Options o = new Options();
        for (int i = from; i < args.length; i++) {
            if (!args[i].startsWith("--")) throw new IllegalArgumentException("not an option: " + args[i]);
            String k = args[i].substring(2);
            if (!OPTIONS.contains(k)) throw new IllegalArgumentException("unknown option --" + k);
            if (k.equals("report-only") || k.equals("smoke")) o.m.put(k, "true");
            else if (i + 1 < args.length) o.m.put(k, args[++i]);
            else throw new IllegalArgumentException("option " + args[i] + " needs a value");
        }
        return o;
    }

    static void runGates(Options o) throws Exception {
        int dim = Integer.parseInt(o.get("dim", "768"));
        int scale = Integer.parseInt(o.get("scale", "1"));
        boolean smoke = o.flag("smoke");
        int threadsOfHost = Integer.parseInt(o.get("threads", "4"));
        double budgetGiB = Double.parseDouble(o.get("memory-budget-gb", "48"));
        String dropCmd = o.get("drop-cache", "");
        Path root = Path.of(o.get("dir", "")).toAbsolutePath();
        check(!o.get("dir", "").isEmpty(), "--dir is required");
        Bars bars = new Bars(Path.of(o.get("bars", POSTED)));
        Files.createDirectories(root);
        try (Stream<Path> s = Files.list(root)) {
            check(s.findAny().isEmpty(), "--dir must be empty: " + root);
        }
        int[] rows = shape(scale, smoke);
        int n = rows.length;
        int[] perClass = new int[SIZES.length];
        for (int r : rows) perClass[sizeClass(r)]++;
        long totalRows = 0;
        for (int r : rows) totalRows += r;
        Path data = root.resolve("data");
        Files.createDirectories(data);
        boolean hostTimer = !o.get("host-timer", "true").equals("false");
        Env env = new Env(threadsOfHost, (long) (budgetGiB * (1L << 30)), hostTimer);
        TieredIndex.Config cfg = TieredIndex.Config.defaults();
        System.out.printf("SMALLGATE-START dim=%d collections=%d rows=%d perSize=%s data=generated hostTimer=%b host=%s%n", dim, n, totalRows,
                Arrays.toString(perClass), hostTimer, o.get("host-label", "unlabelled"));

        // the peak of the anonymous memory, sampled
        AtomicLong peakAnonKb = new AtomicLong();
        Thread sampler = new Thread(() -> {
            try {
                while (!Thread.currentThread().isInterrupted()) {
                    peakAnonKb.accumulateAndGet(procKb("RssAnon"), Math::max);
                    Thread.sleep(200);
                }
            } catch (IOException | InterruptedException stop) {
                // the run ends
            }
        }, "sampler");
        sampler.setDaemon(true);
        sampler.start();

        // load the classes of every path below, so that the baseline holds them
        for (int r : new int[] {30, 1200}) {
            Path d = root.resolve("warm" + r);
            TieredIndex t = new TieredIndex(dim, Metric.COSINE, cfg, env);
            build(t, n, r, dim);
            t.search(vec(n, 1, dim), K, null);
            t.checkpoint(d);
            t.close();
            TieredIndex u = TieredIndex.open(d, cfg, env);
            u.search(vec(n, 2, dim), K, null);
            u.checkpoint(d);
            u.close();
            deleteTree(d);
        }
        Thread.sleep(500);
        long heap0 = heapUsed();
        int threads0 = threads();

        // gate 2: an empty open collection
        int e = Math.min(n, 1000);
        TieredIndex[] empty = new TieredIndex[e];
        for (int i = 0; i < e; i++) empty[i] = new TieredIndex(dim, Metric.COSINE, cfg, env);
        long heapEmpty = heapUsed();
        for (TieredIndex t : empty) t.close();
        empty = null;
        le("2", "emptyHeapBytesPerCollection", (double) (heapEmpty - heap0) / e, bars.d("empty.maxHeapBytes"));

        // build every collection, checkpoint it, close it
        long t0 = System.nanoTime();
        int half = n / 2;
        long heapHalf = -1;
        for (int c = 0; c < n; c++) {
            TieredIndex t = new TieredIndex(dim, Metric.COSINE, cfg, env);
            build(t, c, rows[c], dim);
            t.checkpoint(tierDir(data, c));
            t.close();
            if (c + 1 == half && half >= 1) heapHalf = heapUsed();
        }
        System.out.printf("SMALLGATE-BUILD seconds=%.1f%n", (System.nanoTime() - t0) / 1e9);
        long heapClosed = heapUsed();
        // the slope over the second half: what one more closed collection leaves behind, without the one-off state of the first (class
        // data, caches) that the baseline does not hold
        double perClosed = heapHalf >= 0 && n - half > 0 ? (double) (heapClosed - heapHalf) / (n - half) : (double) (heapClosed - heap0) / n;
        le("1", "closedHeapBytesPerCollection", perClosed, bars.d("closed.maxHeapBytesPerCollection"));
        le("1", "openFilesAfterClose", fdsUnder(data), bars.d("closed.maxOpenFiles"));

        // gates 3 and 5: every collection open and idle
        TieredIndex[] tiers = new TieredIndex[n];
        double[] idleAvg = new double[SIZES.length];
        double idleSum = 0, barSum = 0;
        for (int s = 0; s < SIZES.length; s++) {
            if (perClass[s] == 0) continue;
            long before = heapUsed();
            for (int c = 0; c < n; c++) if (rows[c] == SIZES[s]) tiers[c] = TieredIndex.open(tierDir(data, c), cfg, env);
            for (int c = 0; c < n; c++) if (tiers[c] != null && rows[c] == SIZES[s]) check(tiers[c].awaitIdle(600_000), "opened tier did not become idle");
            long after = heapUsed();
            idleAvg[s] = (double) (after - before) / perClass[s];
            double raw = (double) SIZES[s] * dim * 4;
            double bar = bars.d("idle.heapFactor") * raw + bars.d("idle.slackBytes");
            idleSum += after - before;
            barSum += bar * perClass[s];
            le("3", "idleHeapBytes.rows" + SIZES[s], idleAvg[s], bar);
        }
        long heapOpen = heapUsed();
        double held = 0;
        for (TieredIndex t : tiers) held += t.bytesHeld();
        int threads1 = threads();
        int fdsOpen = fdsUnder(data);
        le("3", "idleHeapBytesAllOpen", idleSum, barSum);
        le("5", "usedHeapOverHeld", heapOpen - heapClosed,
                bars.d("memory.heldFactor") * held + bars.d("memory.slackBytesPerCollection") * n);
        le("10", "threadsAdded", threads1 - threads0, bars.d("threads.maxAdded"));
        le("10", "openFilesPerCollection", (double) fdsOpen / n, bars.d("files.maxPerCollection"));

        // gate 4: collections that take writes
        boolean[] changed = new boolean[n];
        for (int s = 0; s < SIZES.length; s++) {
            if (perClass[s] == 0) continue;
            int want = Math.max(1, Math.min(5, perClass[s] / 2));
            List<Integer> pick = new ArrayList<>();
            for (int c = 0; c < n && pick.size() < want; c++) if (rows[c] == SIZES[s]) pick.add(c);
            long before = heapUsed();
            for (int c : pick) {
                int extra = Math.max(1, SIZES[s] / 20);
                List<TieredIndex.IdVector> adds = new ArrayList<>();
                for (int i = 0; i < extra; i++) adds.add(new TieredIndex.IdVector(id(c, rows[c] + i), vec(c, rows[c] + i, dim)));
                tiers[c].apply(new TieredIndex.Batch(adds, List.of()));
                for (int j = 0; j < 3; j++) tiers[c].search(query(c, rows[c], j, dim), K, null);
                check(tiers[c].awaitIdle(600_000), "written tier did not become idle");
                changed[c] = true;
            }
            long after = heapUsed();
            double active = idleAvg[s] + (double) (after - before) / pick.size();
            double raw = (double) SIZES[s] * dim * 4;
            le("4", "activeHeapBytes.rows" + SIZES[s], active, bars.d("active.heapFactor") * raw + bars.d("active.slackBytes"));
        }

        // gate 9: recall on collections that were not written to, and no hit from another collection
        double recallSum = 0;
        int recallN = 0, foreign = 0;
        for (int s = 0; s < SIZES.length; s++) {
            double classSum = 0;
            int classN = 0, taken = 0;
            for (int c = n - 1; c >= 0 && taken < 20; c--) {
                if (rows[c] != SIZES[s] || changed[c]) continue;
                taken++;
                for (int j = 0; j < 5; j++) {
                    float[] q = query(c, rows[c], 10 + j, dim);
                    Hit[] h = tiers[c].search(q, K, null);
                    for (Hit x : h) if ((x.id() >>> ID_BITS) != c) foreign++;
                    classSum += overlap(exact(c, rows[c], q, dim, K), h);
                    classN++;
                }
            }
            if (classN > 0) {
                ge("9", "recallAt10.rows" + SIZES[s], classSum / classN, bars.d("recall.min"));
                recallSum += classSum;
                recallN += classN;
            }
        }
        le("9", "hitsFromOtherCollections", foreign, 0);

        // gate 7, unchanged: checkpoint and close of a collection that has not changed since it was opened
        List<List<Long>> unchanged = new ArrayList<>(), changedMs = new ArrayList<>(), cold = new ArrayList<>();
        for (int s = 0; s < SIZES.length; s++) {
            unchanged.add(new ArrayList<>());
            changedMs.add(new ArrayList<>());
            cold.add(new ArrayList<>());
        }
        for (int c = 0; c < n; c++) {
            long a = System.nanoTime();
            tiers[c].checkpoint(tierDir(data, c));
            tiers[c].close();
            long ms = (System.nanoTime() - a) / 1_000;
            (changed[c] ? changedMs : unchanged).get(sizeClass(rows[c])).add(ms);
            tiers[c] = null;
        }

        // gate 6: open and first search with a cold file cache
        boolean droppedCache = false;
        if (!dropCmd.isEmpty()) {
            Process p = new ProcessBuilder("sh", "-c", dropCmd).inheritIO().start();
            check(p.waitFor() == 0, "the cache drop command failed: " + dropCmd);
            droppedCache = true;
        }
        List<Integer> order = new ArrayList<>();
        for (int c = 0; c < n; c++) order.add(c);
        Collections.shuffle(order, new Random(SEED + 1));
        for (int c : order) {
            float[] q = query(c, rows[c], 99, dim);
            long a = System.nanoTime();
            tiers[c] = TieredIndex.open(tierDir(data, c), cfg, env);
            Hit[] h = tiers[c].search(q, K, null);
            long us = (System.nanoTime() - a) / 1_000;
            check(h.length > 0, "first search of collection " + c + " found nothing");
            cold.get(sizeClass(rows[c])).add(us);
        }

        // gate 7, changed: add one vector, then checkpoint and close
        for (int c = 0; c < n; c++) {
            tiers[c].add(id(c, 1_000_000), vec(c, 1_000_000, dim));
            long a = System.nanoTime();
            tiers[c].checkpoint(tierDir(data, c));
            tiers[c].close();
            changedMs.get(sizeClass(rows[c])).add((System.nanoTime() - a) / 1_000);
        }
        for (int s = 0; s < SIZES.length; s++) {
            long[] u = sorted(unchanged.get(s)), ch = sorted(changedMs.get(s)), co = sorted(cold.get(s));
            boolean large = SIZES[s] >= 20000;
            String sz = ".rows" + SIZES[s];
            if (co.length > 0) {
                if (droppedCache) {
                    le("6", "coldOpenFirstSearchP50Ms" + sz, percentile(co, 0.5) / 1000.0, bars.d(large ? "open.large.p50MaxMs" : "open.small.p50MaxMs"));
                    le("6", "coldOpenFirstSearchP99Ms" + sz, percentile(co, 0.99) / 1000.0, bars.d(large ? "open.large.p99MaxMs" : "open.small.p99MaxMs"));
                } else {
                    note("6", "coldOpenFirstSearch" + sz, "no --drop-cache command: the file cache was warm, p50 "
                            + num(percentile(co, 0.5) / 1000.0) + " ms, p99 " + num(percentile(co, 0.99) / 1000.0) + " ms", NOT_MEASURED);
                }
            }
            if (u.length > 0) {
                le("7", "unloadUnchangedP50Ms" + sz, percentile(u, 0.5) / 1000.0, bars.d("unload.p50MaxMs"));
                le("7", "unloadUnchangedP99Ms" + sz, percentile(u, 0.99) / 1000.0, bars.d("unload.p99MaxMs"));
            }
            if (ch.length > 0) {
                le("7", "unloadChangedP50Ms" + sz, percentile(ch, 0.5) / 1000.0, bars.d("unload.p50MaxMs"));
                le("7", "unloadChangedP99Ms" + sz, percentile(ch, 0.99) / 1000.0, bars.d("unload.p99MaxMs"));
            }
        }
        sampler.interrupt();
        le("5", "peakAnonymousGiB", peakAnonKb.get() / 1048576.0, bars.d("memory.peakAnonMaxGiB"));
        note("8", "mixedLoadOneHour", "not in this program yet (issue #331)", NOT_RUN);
        note("11", "crashSafetyManyCollections", "not in this program yet (issue #331)", NOT_RUN);
        env.close();
    }

    // ---------------------------------------------------------------- the result

    static int finish(Path dir, boolean reportOnly) throws IOException {
        int failed = 0, missing = 0;
        StringBuilder tsv = new StringBuilder("gate\tcheck\tvalue\top\tbar\tstatus\n");
        for (Check c : CHECKS) {
            tsv.append(String.join("\t", c.gate(), c.name(), c.value(), c.op(), c.bar(), c.status())).append('\n');
            System.out.printf("CHECK gate=%s name=%s value=%s op=%s bar=%s status=%s%n", c.gate(), c.name(), c.value(), c.op(), c.bar(), c.status());
            if (c.status().equals(FAIL)) failed++;
            else if (!c.status().equals(PASS)) missing++;
        }
        String verdict = failed > 0 ? "FAIL" : missing > 0 ? "INCOMPLETE" : "PASS";
        String summary = String.format("SMALLGATE-SUMMARY checks=%d failed=%d notMeasuredOrNotRun=%d verdict=%s data=generated", CHECKS.size(), failed,
                missing, verdict);
        System.out.println(summary);
        if (dir != null) {
            Files.writeString(dir.resolve("gates.tsv"), tsv.toString());
            Files.writeString(dir.resolve("result.txt"), summary + "\n");
        }
        if (failed > 0) return reportOnly ? 0 : 1;
        if (missing > 0) return reportOnly ? 0 : 3;
        return 0;
    }

    // ---------------------------------------------------------------- self-check

    static void selfCheck() throws Exception {
        long[] a = {1, 2, 3, 4, 5, 6, 7, 8, 9, 10};
        check(percentile(a, 0.5) == 5 && percentile(a, 0.99) == 10 && percentile(new long[] {7}, 0.99) == 7, "percentile");
        check(Double.isNaN(percentile(new long[0], 0.5)), "percentile of nothing");
        int[] s = shape(1, false);
        check(s.length == 100 && Arrays.stream(s).filter(x -> x == 20).count() == 80 && Arrays.stream(s).filter(x -> x == 20000).count() == 1, "shape");
        check(shape(10, false).length == 1000, "shape at scale 10");
        check(shape(1, true).length == 11, "smoke shape");
        check(sizeClass(2000) == 2, "size class");
        float[] v = vec(3, 4, 64);
        double n = 0;
        for (float x : v) n += (double) x * x;
        check(Math.abs(n - 1.0) < 1e-5, "unit length");
        check(Arrays.equals(v, vec(3, 4, 64)) && !Arrays.equals(v, vec(3, 5, 64)), "seeded rows");
        long[] ex = exact(2, 50, vec(2, 7, 64), 64, 5);
        check(ex.length == 5 && Arrays.stream(ex).anyMatch(x -> x == id(2, 7)), "exact finds the row itself");
        TieredIndex t = new TieredIndex(64, Metric.COSINE);
        for (int i = 0; i < 50; i++) t.add(id(2, i), vec(2, i, 64));
        t.awaitIdle(60_000);
        check(overlap(ex, t.search(vec(2, 7, 64), 5, null)) >= 0.99, "the tier agrees with the exact answer on a tiny set");
        t.close();
        CHECKS.clear();
        le("x", "a", 1, 2);
        le("x", "b", 3, 2);
        ge("x", "c", 3, 2);
        ge("x", "d", Double.NaN, 2);
        note("x", "e", "why", NOT_RUN);
        List<String> st = CHECKS.stream().map(Check::status).toList();
        check(st.equals(List.of(PASS, FAIL, PASS, FAIL, NOT_RUN)), "verdicts " + st);
        check(finish(null, false) == 1 && finish(null, true) == 0, "exit codes of a failing run");
        CHECKS.clear();
        note("x", "e", "why", NOT_RUN);
        check(finish(null, false) == 3, "exit code of an incomplete run");
        CHECKS.clear();
        le("x", "a", 1, 2);
        check(finish(null, false) == 0, "exit code of a passing run");
        Path tmp = Files.createTempDirectory("smallgate");
        check(fdsUnder(tmp) == 0, "no descriptor below a fresh directory");
        try (java.io.RandomAccessFile f = new java.io.RandomAccessFile(tmp.resolve("x").toFile(), "rw")) {
            check(fdsUnder(tmp) == 1, "one descriptor below it while a file is open");
        }
        deleteTree(tmp);
        System.out.println("SMALLGATE-SELFCHECK ok");
    }

    public static void main(String[] args) throws Exception {
        String cmd = args.length > 0 && !args[0].startsWith("--") ? args[0] : "gate";
        int from = args.length > 0 && !args[0].startsWith("--") ? 1 : 0;
        try {
            if (cmd.equals("self-check")) {
                selfCheck();
                return;
            }
            if (!cmd.equals("gate")) throw new IllegalArgumentException("unknown command " + cmd);
            Options o = parse(args, from);
            runGates(o);
            System.exit(finish(Path.of(o.get("dir", "")).toAbsolutePath(), o.flag("report-only")));
        } catch (IllegalArgumentException wrong) {
            System.err.println("SMALLGATE-USAGE " + wrong.getMessage());
            System.exit(2);
        }
    }
}
