package com.humemai.vec.harness;

import com.humemai.vec.Hit;
import com.humemai.vec.Metric;
import com.humemai.vec.VecIndex;

import java.io.IOException;
import java.nio.file.*;
import java.util.*;

/**
 * Bench: measurement runner. Sub-commands (all options as --key value):
 *   gt      --dataset D --n N --nq Q                         exact ground truth (top 100) into the cache; checks against the shipped gt.npy top 10 at n=100000
 *   recall  --dataset D --n N --nq Q --index I [--ctor k=v,k=v] [--sweep key=v1:v2:..] [--set k=v,..] [--warmup 1] [--passes 3] [--reopen 1]
 *           (fix2: RSS split at three points; for an index with serialize/load also disk bytes, reload into a fresh object, reopen timings, and the recall after the reload must
 *           equal the recall before; --reopen 0 turns the reload off; see Resource.java and the README rule R-res)
 *   all commands: --mmap 1 reads the npy base through memory-mapped segments (Datasets.row copies a row on demand, the base is not in the heap); suite.sh sets it for dbpedia1536m
 *   build   --dataset D --n N --index I [--ctor ..]          build time, insert rate, bytesHeld, heap after full GC, RSS
 *   mixed   --dataset D --n N --index I [--ctor ..] [--set ..] [--turns 500] [--insertsPerTurn 1]   k inserts (default 1) then 4 queries per turn after a base build of N
 *           (fix5: a tier row also carries q_/ins_ latency per phase (quiet, seal, merge: TieredIndex.activity()), loop_<counter> deltas and write amplification, tier_start_*)
 *           (fix6: --p99 1 adds, for the README rules T13 to T16: a second warm-up pass, --quietQueries n (default 3000) timed queries before and after the loop (quiet_pre_*, quiet_post_*), a trace file --traceOut PATH with
 *           one line per timed query (start System.nanoTime(), duration, bytes allocated by the thread), the task log of the tiered index (tier_task*), GC, JIT, CPU and allocation columns, cfg_* (the Config in force),
 *           --arm and --rep labels, and two System.gc() calibration calls at the end; --dryInserts 1 generates the insert vectors and runs every timer but never calls idx.add; fix7: --insertRate R paces the turns to R inserts per second on a fixed schedule (0 = unpaced, the default and the old behaviour), --settleMs M bounds the settle of p99 mode (default 120000), --loopStatsAfterSettle 1 reads the loop_ counters after the settle so the tasks the loop's inserts triggered are counted)
 *           fix8: --warmTurns N (p99 mode and an unpaced loop only; default 0 = the fix6 behaviour and columns, unchanged) runs N untimed turns of the same workload (insertsPerTurn inserts, then 4 queries) after the quiet_pre baseline and before the timed loop, with its own RNG stream (Datasets.SEED + 78) and its own ids (b.n and up; the timed loop's ids start after them), settles the tier, then runs the timed loop on an index that holds N x insertsPerTurn more vectors; the row then has warm_turns, warm_inserts, warm_queries, warm_fresh_hits, warm_s, warm_settle_ms, loop_start_size and warm_note
 *   table   [--in DIR] [--out FILE]                          markdown comparison from the jsonl rows
 * Sweep values are separated by ':' (',' separates --ctor and --set entries). Every measurement prints one jsonl row on stdout and appends it to --results
 * (default RESULTS/<cmd>.jsonl). Info goes to stderr.
 */
public final class Bench {
    static final Path RESULTS = Paths.get(System.getenv().getOrDefault("OWNVEC_RESULTS", "~/build-scratch/own-vector-20261107/results"));

    public static void main(String[] argv) throws Exception {
        if (argv.length == 0) { System.err.println("usage: Bench gt|recall|build|mixed|table --key value ... (see Bench.java header)"); System.exit(2); }
        final String cmd = argv[0];
        final Map<String, String> a = new HashMap<>();
        for (int i = 1; i + 1 < argv.length; i += 2) a.put(argv[i].replaceFirst("^--", ""), argv[i + 1]);
        switch (cmd) {
            case "gt": gt(a); break;
            case "recall": recall(a); break;
            case "build": build(a); break;
            case "mixed": mixed(a); break;
            case "table": Table.run(a.containsKey("in") ? Paths.get(a.get("in")) : RESULTS, a.get("out")); break;
            default: System.err.println("unknown command " + cmd); System.exit(2);
        }
    }

    // ------------------------------------------------------------------ helpers
    static int geti(Map<String, String> a, String k, int d) { return a.containsKey(k) ? Integer.parseInt(a.get(k)) : d; }

    static Map<String, String> kvs(String s) {
        final Map<String, String> m = new LinkedHashMap<>();
        if (s != null && !s.isBlank()) for (final String p : s.split(",")) { final int e = p.indexOf('='); m.put(p.substring(0, e).trim(), p.substring(e + 1).trim()); }
        return m;
    }

    static void emit(String cmd, Map<String, String> a, String row) throws IOException {
        System.out.println(row);
        final Path f = a.containsKey("results") ? Paths.get(a.get("results")) : RESULTS.resolve(cmd + ".jsonl");
        Files.createDirectories(f.toAbsolutePath().getParent());
        if (!Files.exists(f)) Files.writeString(f, header() + "\n", StandardOpenOption.CREATE, StandardOpenOption.APPEND);
        Files.writeString(f, row + "\n", StandardOpenOption.CREATE, StandardOpenOption.APPEND);
    }

    /** first line of every results file: the machine (CPU model, ISA flags avx2 and avx512*, kernel) and the JVM; the table writer prints it */
    static String header() {
        String model = "unknown"; final StringBuilder isa = new StringBuilder();
        try {
            for (final String l : Files.readAllLines(Paths.get("/proc/cpuinfo"))) {
                if (l.startsWith("model name")) model = l.substring(l.indexOf(':') + 1).trim();
                if (l.startsWith("flags")) { for (final String f : l.substring(l.indexOf(':') + 1).trim().split(" ")) if (f.equals("avx2") || f.startsWith("avx512") || f.equals("fma")) isa.append(f).append(' '); break; }
            }
        } catch (IOException e) { }
        return Json.row("cmd", "header", "harness", "own-vector-20261107", "cpu", model, "isa", isa.toString().trim().isEmpty() ? "no avx2/avx512/fma" : isa.toString().trim(), "kernel", System.getProperty("os.version"),
            "jdk", System.getProperty("java.version"), "cpus", Runtime.getRuntime().availableProcessors(), "jvm_flags", String.join(" ", java.lang.management.ManagementFactory.getRuntimeMXBean().getInputArguments()),
            "ts", java.time.OffsetDateTime.now().toString(), "reopen_note", Resource.REOPEN_NOTE);
    }

    static long heapAfterGc() {
        for (int i = 0; i < 3; i++) { final long g0 = System.nanoTime(); System.gc(); gcMark(g0, System.nanoTime()); try { Thread.sleep(50); } catch (InterruptedException e) { Thread.currentThread().interrupt(); } }
        final Runtime r = Runtime.getRuntime();
        return r.totalMemory() - r.freeMemory();
    }

    static long rssBytes() {
        try { for (final String l : Files.readAllLines(Paths.get("/proc/self/status"))) if (l.startsWith("VmRSS")) return Long.parseLong(l.replaceAll("\\D+", "")) * 1024; } catch (IOException e) { }
        return -1;
    }

    static double pct(long[] sortedNs, double p) { return sortedNs[Math.max(0, (int) Math.ceil(p * sortedNs.length) - 1)] / 1e3; }
    static double mb(long b) { return b / 1048576.0; }
    static int threads(Map<String, String> a) { return geti(a, "gtThreads", Runtime.getRuntime().availableProcessors()); }

    static void gt(Map<String, String> a) throws Exception {
        final int n = geti(a, "n", 20000);
        final Datasets ds = Datasets.load(a.getOrDefault("dataset", "sift128"), n, geti(a, "nq", 1000), geti(a, "mmap", 0) != 0);
        final long t0 = System.nanoTime();
        final int[][] g = GroundTruth.get(ds, n, threads(a));
        String chk = "none";
        if (ds.rowsAvailable == n && n >= 100000) { // the whole directory (100k, 1000000 or, for dbpedia1536m, 999000 rows): the shipped gt.npy has the same queries
            final int[][] s = Datasets.npyInts(Datasets.dirOf(ds.name).resolve("gt.npy"));
            int same = 0;
            final int m = Math.min(s.length, g.length);
            for (int q = 0; q < m; q++) {
                final Set<Integer> w = new HashSet<>();
                for (int j = 0; j < 10; j++) w.add(s[q][j]);
                int h = 0;
                for (int j = 0; j < 10; j++) if (w.contains(g[q][j])) h++;
                if (h == 10) same++;
            }
            chk = same + "/" + m + " identical top-10 sets vs shipped gt.npy";
        }
        emit("gt", a, Json.row("cmd", "gt", "dataset", ds.name, "n", n, "nq", ds.queries.length, "metric", ds.metric.name(), "k", GroundTruth.K, "seconds", (System.nanoTime() - t0) / 1e9, "check", chk));
    }

    /** the build phase shared by recall, build and mixed */
    static final class Built {
        VecIndex idx; Datasets ds; int n; String index, ctorStr; Map<String, String> ctor;
        double addS, buildS; long heapDelta, heapAbs, rss, held;
        Resource.Rss rssBefore, rssAfterBuild; int buildNo; Object[] reopenFields;
    }

    /** builds started in this JVM so far (jvm_build_no of a row: 1 = the first build of the process, whose RSS starts from a clean JVM) */
    static int builds = 0;

    static Built buildPhase(Map<String, String> a) throws Exception {
        final Built b = new Built();
        b.buildNo = ++builds;
        b.n = geti(a, "n", 20000);
        b.ds = Datasets.load(a.getOrDefault("dataset", "sift128"), b.n, geti(a, "nq", 1000), geti(a, "mmap", 0) != 0);
        b.index = a.getOrDefault("index", "brute");
        b.ctorStr = a.getOrDefault("ctor", "");
        b.ctor = kvs(b.ctorStr);
        final long h0 = heapAfterGc();
        b.rssBefore = Resource.read(); // first RSS point: after a full GC, dataset in the heap, no index yet
        b.idx = Registry.create(b.index, b.ds.dim, b.ds.metric, b.ctor);
        final long t0 = System.nanoTime();
        for (int i = 0; i < b.n; i++) b.idx.add(i, b.ds.row(i));
        final long t1 = System.nanoTime();
        Registry.build(b.idx);
        final long t2 = System.nanoTime();
        b.addS = (t1 - t0) / 1e9; b.buildS = (t2 - t1) / 1e9;
        b.heapAbs = heapAfterGc(); b.heapDelta = b.heapAbs - h0; b.rss = rssBytes(); b.rssAfterBuild = Resource.read(); b.held = b.idx.bytesHeld();
        if (b.idx.size() != b.n) throw new IllegalStateException("size " + b.idx.size() + " != " + b.n);
        System.err.println("INFO built " + b.index + " " + b.ctorStr + " n=" + b.n + " dim=" + b.ds.dim + " addS=" + b.addS + " buildS=" + b.buildS + " heapDeltaMB=" + mb(b.heapDelta)
            + (b.idx instanceof JvectorIndex ? " " + ((JvectorIndex) b.idx).describe() : ""));
        return b;
    }

    static Object[] common(String cmd, Built b) {
        Object[] r = new Object[] {"cmd", cmd, "index", b.index, "ctor", b.ctorStr, "dataset", b.ds.name, "n", b.n, "dim", b.ds.dim, "metric", b.ds.metric.name(), "jdk", System.getProperty("java.version"),
            "cpus", Runtime.getRuntime().availableProcessors(), "ts", java.time.OffsetDateTime.now().toString()};
        final String tag = System.getenv("OWNVEC_TAG");
        if (tag != null && !tag.isEmpty()) r = cat(r, "harness", tag);
        if (b.idx instanceof JvectorIndex) r = cat(r, "jv_search", ((JvectorIndex) b.idx).searchParams(10));
        r = cat(r, TierShims.statsFields(b.idx)); // fix3: tier_<field> columns of a tiered index (segment count and sizes, tail, seals, merges); no columns for any other index
        return r;
    }

    static Object[] cat(Object[] x, Object... y) { final Object[] r = Arrays.copyOf(x, x.length + y.length); System.arraycopy(y, 0, r, x.length, y.length); return r; }

    /** the RSS columns of a row: before_build and after_build from the build phase, after_sweep and the process peak (VmHWM) when a third reading is given */
    static Object[] resourceFields(Built b, Resource.Rss sweep) {
        Object[] r = cat(Resource.fields("rss_before_build", b.rssBefore), Resource.fields("rss_after_build", b.rssAfterBuild));
        if (sweep != null) { r = cat(r, Resource.fields("rss_after_sweep", sweep)); r = cat(r, "rss_hwm_mb", Resource.mbOrNull(sweep.hwm)); }
        return r;
    }

    static void applySet(Built b, Map<String, String> a) throws Exception {
        for (final Map.Entry<String, String> e : kvs(a.get("set")).entrySet())
            if (!Registry.setParam(b.idx, e.getKey(), e.getValue())) throw new IllegalStateException("no setter for --set " + e.getKey() + " on " + b.index);
    }

    static void build(Map<String, String> a) throws Exception {
        final Built b = buildPhase(a);
        emit("build", a, Json.row(cat(cat(common("build", b), "add_s", b.addS, "build_s", b.buildS, "total_s", b.addS + b.buildS, "insert_per_s", b.n / Math.max(1e-9, b.addS),
            "bytes_held_mb", mb(b.held), "heap_after_gc_mb", mb(b.heapAbs), "heap_delta_mb", mb(b.heapDelta), "rss_mb", mb(b.rss),
            "dataset_mb", mb((long) b.n * b.ds.dim * 4L), "jvm_build_no", b.buildNo), resourceFields(b, null))));
        b.idx.close();
    }

    static void recall(Map<String, String> a) throws Exception {
        Built b = buildPhase(a);
        final int k = 10, nq = b.ds.queries.length, passes = geti(a, "passes", 3), warm = geti(a, "warmup", 1);
        final int[][] gt = GroundTruth.get(b.ds, b.n, threads(a));
        applySet(b, a);
        String skey = "", svals = "";
        if (a.containsKey("sweep")) { final int e = a.get("sweep").indexOf('='); skey = a.get("sweep").substring(0, e); svals = a.get("sweep").substring(e + 1); }
        for (final String sv : svals.isEmpty() ? new String[] {""} : svals.split(":")) {
            if (!skey.isEmpty() && !Registry.setParam(b.idx, skey, sv)) {
                // no search-time setter (e.g. flat rerankFactor): rebuild with the value as a constructor parameter
                b.idx.close();
                final Map<String, String> c = new LinkedHashMap<>(b.ctor); c.put(skey, sv);
                final Map<String, String> a2 = new HashMap<>(a);
                a2.put("ctor", c.entrySet().stream().map(e -> e.getKey() + "=" + e.getValue()).collect(java.util.stream.Collectors.joining(",")));
                b = buildPhase(a2); applySet(b, a);
            }
            final long[][] ret = new long[nq][];
            for (int w = 0; w < warm; w++) for (int q = 0; q < nq; q++) b.idx.search(b.ds.queries[q], k, null);
            final long[] lat = new long[passes * nq];
            for (int p = 0; p < passes; p++) for (int q = 0; q < nq; q++) {
                final long t = System.nanoTime();
                final Hit[] h = b.idx.search(b.ds.queries[q], k, null);
                lat[p * nq + q] = System.nanoTime() - t;
                if (p == 0) { ret[q] = new long[Math.min(k, h.length)]; for (int j = 0; j < ret[q].length; j++) ret[q][j] = h[j].id(); }
            }
            Arrays.sort(lat);
            final double rec = GroundTruth.recall(gt, ret, k);
            final Object[] swf = TierShims.sweepFields(b.idx, skey); // fix4: sweep_meaning, read before the reopen block can replace b.idx
            final Resource.Rss rssSweep = Resource.readAfterGc(); // third RSS point, taken before the reopen block loads a second object
            if (b.reopenFields == null) b.reopenFields = Resource.reopenBlock(a, b, gt, rec, geti(a, "reopen", 1) != 0); // once per built index; may replace b.idx by the reloaded object
            emit("recall", a, Json.row(cat(cat(cat(cat(common("recall", b), "sweep_key", skey, "sweep_val", sv, "set", a.getOrDefault("set", ""), "recall10", rec, "p50_us", pct(lat, 0.5), "p99_us", pct(lat, 0.99),
                "mean_us", Arrays.stream(lat).average().orElse(0) / 1e3, "nq", nq, "passes", passes, "warmup", warm, "build_s", b.addS + b.buildS, "bytes_held_mb", mb(b.held),
                "heap_delta_mb", mb(b.heapDelta), "rss_mb", mb(b.rss), "jvm_build_no", b.buildNo, "reopen_at_sweep_val", sv), resourceFields(b, rssSweep)), b.reopenFields), swf)));
        }
        b.idx.close();
    }

    /** fix5: per phase (quiet, seal, merge) the count, p50, p99 and max in microseconds of the timed calls whose activity flag (read before and after the call) said so; the flag is racy, a task that starts or ends during a call is counted by the larger of the two readings */
    static Object[] phaseFields(String prefix, long[] lat, byte[] phase) {
        Object[] r = new Object[0];
        final String[] names = {"quiet", "seal", "merge"};
        for (int c = 0; c < 3; c++) {
            int n = 0;
            for (final byte p : phase) if (p == c) n++;
            final long[] x = new long[n];
            int i = 0;
            for (int k = 0; k < lat.length; k++) if (phase[k] == c) x[i++] = lat[k];
            Arrays.sort(x);
            r = cat(r, prefix + "_n_" + names[c], n, prefix + "_p50_" + names[c] + "_us", n > 0 ? pct(x, 0.5) : Double.NaN, prefix + "_p99_" + names[c] + "_us", n > 0 ? pct(x, 0.99) : Double.NaN,
                prefix + "_max_" + names[c] + "_us", n > 0 ? x[n - 1] / 1e3 : Double.NaN);
        }
        return r;
    }

    // ---------------------------------------------------------------- fix6: p99 mode of the mixed command (README, "Tier p99 under heavy inserts: rules T13 to T16")

    /** start and end System.nanoTime() of every System.gc() the harness calls (heapAfterGc and the two calibration calls): the classifier puts the GC log (JVM uptime clock) on this clock with them */
    static final long[] gcMarks = new long[64];
    static int gcMarkN = 0;

    static synchronized void gcMark(long t0, long t1) { if (gcMarkN + 2 <= gcMarks.length) { gcMarks[gcMarkN++] = t0; gcMarks[gcMarkN++] = t1; } }

    static synchronized String gcMarkText() {
        final StringBuilder sb = new StringBuilder();
        for (int i = 0; i + 1 < gcMarkN; i += 2) { if (sb.length() > 0) sb.append(';'); sb.append(gcMarks[i]).append(':').append(gcMarks[i + 1]); }
        return sb.toString();
    }

    /** collection count and collection milliseconds summed over the collector beans */
    static long[] gcSnap() {
        long c = 0, ms = 0;
        for (final java.lang.management.GarbageCollectorMXBean g : java.lang.management.ManagementFactory.getGarbageCollectorMXBeans()) { c += Math.max(0L, g.getCollectionCount()); ms += Math.max(0L, g.getCollectionTime()); }
        return new long[] {c, ms};
    }

    static String gcNames() {
        final StringBuilder sb = new StringBuilder();
        for (final java.lang.management.GarbageCollectorMXBean g : java.lang.management.ManagementFactory.getGarbageCollectorMXBeans()) { if (sb.length() > 0) sb.append(';'); sb.append(g.getName()); }
        return sb.toString();
    }

    static long jitMs() {
        final java.lang.management.CompilationMXBean c = java.lang.management.ManagementFactory.getCompilationMXBean();
        return c != null && c.isCompilationTimeMonitoringSupported() ? c.getTotalCompilationTime() : -1L;
    }

    static long cpuNs() { return ((com.sun.management.OperatingSystemMXBean) java.lang.management.ManagementFactory.getOperatingSystemMXBean()).getProcessCpuTime(); }

    static void kv(List<Object> l, String k, Object v) { l.add(k); l.add(v); }

    /** n timed searches of the test queries, no inserts, the same timing code as the mixed loop: start, duration (ns) and bytes allocated by this thread per call into the arrays */
    static void quietPass(VecIndex idx, float[][] queries, int n, long[] t0, long[] dur, long[] alloc, com.sun.management.ThreadMXBean tmx, long tid) {
        final int nq = queries.length;
        for (int i = 0; i < n; i++) {
            final long al0 = tmx.getThreadAllocatedBytes(tid);
            final long tq = System.nanoTime();
            idx.search(queries[i % nq], 10, null);
            final long d = System.nanoTime() - tq;
            t0[i] = tq; dur[i] = d; alloc[i] = tmx.getThreadAllocatedBytes(tid) - al0;
        }
    }

    /** n, p50, p99, p99.9 and max (us) of a latency array (ns), as row columns prefix_n, prefix_p50_us, prefix_p99_us, prefix_p999_us, prefix_max_us */
    static Object[] dist(String prefix, long[] lat) {
        final long[] s = lat.clone();
        Arrays.sort(s);
        final int n = s.length;
        return new Object[] {prefix + "_n", n, prefix + "_p50_us", n > 0 ? pct(s, 0.5) : Double.NaN, prefix + "_p99_us", n > 0 ? pct(s, 0.99) : Double.NaN,
            prefix + "_p999_us", n > 0 ? pct(s, 0.999) : Double.NaN, prefix + "_max_us", n > 0 ? s[n - 1] / 1e3 : Double.NaN};
    }

    static void mixed(Map<String, String> a) throws Exception {
        final int turns = geti(a, "turns", 500), qPerTurn = 4, ipt = Math.max(1, geti(a, "insertsPerTurn", 1)); // fix5: insertsPerTurn (default 1 = the old workload, same RNG order and ids)
        final boolean p99 = geti(a, "p99", 0) != 0, dry = geti(a, "dryInserts", 0) != 0; // fix6: p99 mode; dryInserts: the vectors are generated and every timer runs, idx.add is not called (the floor of the harness)
        final int quietN = Math.max(1, geti(a, "quietQueries", 3000));
        final int warmTurns = geti(a, "warmTurns", 0); // fix8: untimed warm-up turns of the same workload before the timed loop (p99 mode only; 0 = the old behaviour: no new code runs, no new column)
        final long insertRate = geti(a, "insertRate", 0), settleMs = geti(a, "settleMs", 120_000); // fix7: paced loop (inserts per second), settle bound
        final boolean loopAfterSettle = geti(a, "loopStatsAfterSettle", 0) != 0; // fix7: the loop_ counters of p99 mode are read after the settle
        if (warmTurns < 0 || (warmTurns > 0 && (!p99 || insertRate > 0))) throw new IllegalArgumentException("--warmTurns needs a value >= 0, --p99 1 and an unpaced loop (--insertRate 0)"); // fix8: fail before the build, never a silent no-op
        final Built b = buildPhase(a);
        applySet(b, a);
        final int nq = b.ds.queries.length;
        for (int i = 0; i < Math.min(200, 2 * nq); i++) b.idx.search(b.ds.queries[i % nq], 10, null); // warm
        final com.sun.management.ThreadMXBean tmx = (com.sun.management.ThreadMXBean) java.lang.management.ManagementFactory.getThreadMXBean();
        final long tid = Thread.currentThread().threadId();
        final Path trace = a.containsKey("traceOut") ? Paths.get(a.get("traceOut")) : RESULTS.resolve("trace").resolve("mixed-" + ProcessHandle.current().pid() + "-" + System.currentTimeMillis() + ".csv");
        long[] preT0 = null, preDur = null, preAl = null;
        if (p99) {
            for (int i = 0; i < 1000; i++) b.idx.search(b.ds.queries[i % nq], 10, null); // fix6: the second warm-up pass of the recall protocol, not timed
            preT0 = new long[quietN]; preDur = new long[quietN]; preAl = new long[quietN];
            quietPass(b.idx, b.ds.queries, quietN, preT0, preDur, preAl, tmx, tid); // fix6: the quiet baseline of this JVM, before any insert
        }
        // fix8: warm-up turns, untimed, the same workload as the timed loop (ipt inserts, then 4 queries, query 0 is the vector just inserted), after the quiet_pre baseline and before everything the timed loop reads (statsBefore, GC, JIT, CPU and allocation snapshots are taken below, after the warm-up).
        // Own RNG stream and own ids (b.n and up); the timed loop keeps its RNG stream (SEED + 77) and so its vectors, and its ids start after the warm-up's (idBase), so the ids stay contiguous. With warmTurns 0 nothing here runs and idBase is b.n.
        long warmInserts = 0L, warmQueries = 0L, warmFresh = 0L;
        double warmS = 0.0, warmSettleMs = 0.0;
        if (warmTurns > 0) {
            final Random wr = new Random(Datasets.SEED + 78);
            final long tw0 = System.nanoTime();
            for (int t = 0; t < warmTurns; t++) {
                float[] iv = null;
                long id = -1;
                for (int u = 0; u < ipt; u++) {
                    final float[] src = b.ds.row(wr.nextInt(b.n)), v = src.clone();
                    for (int j = 0; j < v.length; j++) v[j] += 0.02f * (float) wr.nextGaussian() * (b.ds.metric == Metric.L2 ? Math.max(1f, Math.abs(src[j])) : 1f / (float) Math.sqrt(v.length));
                    iv = b.ds.metric == Metric.COSINE ? Vec.normalized(v) : v;
                    id = (long) b.n + (long) t * ipt + u;
                    if (!dry) { b.idx.add(id, iv); warmInserts++; }
                }
                for (int j = 0; j < qPerTurn; j++) {
                    final float[] q = j == 0 ? iv : b.ds.queries[(t * 3 + j) % nq];
                    final Hit[] h = b.idx.search(q, 10, null);
                    warmQueries++;
                    if (j == 0) for (final Hit x : h) if (x.id() == id) { warmFresh++; break; }
                }
            }
            warmS = (System.nanoTime() - tw0) / 1e9;
            final long tws = System.nanoTime();
            if (b.idx instanceof TierShims.Wrap && !((TierShims.Wrap) b.idx).settle(settleMs)) System.err.println("WARN warm-up settle timed out after " + settleMs + " ms");
            warmSettleMs = (System.nanoTime() - tws) / 1e6; // the timed loop starts with no seal or merge running, as the unwarmed loop does after the base build
        }
        final long idBase = (long) b.n + warmInserts;
        final long loopStartSize = warmTurns > 0 ? (long) b.idx.size() : -1L;
        final Random r = new Random(Datasets.SEED + 77);
        final long[] ins = new long[turns * ipt], qs = new long[turns * qPerTurn];
        final byte[] insPhase = new byte[ins.length], qPhase = new byte[qs.length]; // fix5: 0 quiet, 1 a seal running, 2 a merge running (tier only; all 0 for other indexes)
        final long[] qT0 = p99 ? new long[qs.length] : null, qAl = p99 ? new long[qs.length] : null; // fix6: per query start, allocated bytes and the query's place in its turn, arrays made before the loop
        final byte[] qJ = p99 ? new byte[qs.length] : null;
        final java.util.function.IntSupplier act = TierShims.activityProbe(b.idx);
        final Object[] statsBefore = TierShims.statsFields(b.idx);
        final long[] gc0 = p99 ? gcSnap() : null;
        final long jit0 = p99 ? jitMs() : 0L, cpu0 = p99 ? cpuNs() : 0L, alloc0 = p99 ? tmx.getThreadAllocatedBytes(tid) : 0L;
        int fresh = 0, qi = 0, ii = 0;
        final long tAll = System.nanoTime();
        for (int t = 0; t < turns; t++) {
            if (insertRate > 0) { // fix7: open loop on a fixed schedule: turn t starts at tAll + t * ipt / rate; a late turn does not sleep
                final long due = tAll + (long) t * ipt * 1_000_000_000L / insertRate;
                long rem;
                while ((rem = due - System.nanoTime()) > 0) java.util.concurrent.locks.LockSupport.parkNanos(rem);
            }
            float[] iv = null;
            long id = -1;
            for (int u = 0; u < ipt; u++) {
                // the inserted vector is a seeded perturbation of a base row (every dataset has base rows to perturb; the base need not have spare rows)
                final float[] src = b.ds.row(r.nextInt(b.n)), v = src.clone();
                for (int j = 0; j < v.length; j++) v[j] += 0.02f * (float) r.nextGaussian() * (b.ds.metric == Metric.L2 ? Math.max(1f, Math.abs(src[j])) : 1f / (float) Math.sqrt(v.length));
                iv = b.ds.metric == Metric.COSINE ? Vec.normalized(v) : v;
                id = idBase + (long) t * ipt + u;
                final int actBefore = act == null ? 0 : act.getAsInt();
                final long ti = System.nanoTime();
                if (!dry) b.idx.add(id, iv);
                ins[ii] = System.nanoTime() - ti;
                insPhase[ii++] = (byte) Math.max(actBefore, act == null ? 0 : act.getAsInt());
            }
            for (int j = 0; j < qPerTurn; j++) {
                final float[] q = j == 0 ? iv : b.ds.queries[(t * 3 + j) % nq]; // query 0 of the turn is the vector just inserted (the last of the turn's inserts): read-your-writes check
                final int actBefore = act == null ? 0 : act.getAsInt();
                final long al0 = p99 ? tmx.getThreadAllocatedBytes(tid) : 0L;
                final long tq = System.nanoTime();
                final Hit[] h = b.idx.search(q, 10, null);
                qs[qi] = System.nanoTime() - tq;
                if (p99) { qT0[qi] = tq; qAl[qi] = tmx.getThreadAllocatedBytes(tid) - al0; qJ[qi] = (byte) j; }
                qPhase[qi++] = (byte) Math.max(actBefore, act == null ? 0 : act.getAsInt());
                if (j == 0) for (final Hit x : h) if (x.id() == id) { fresh++; break; }
            }
        }
        final long tEnd = System.nanoTime();
        final double loopS = (tEnd - tAll) / 1e9;
        long[] gc1 = null, postT0 = null, postDur = null, postAl = null;
        long jit1 = 0L, cpu1 = 0L, alloc1 = 0L, settleNs = 0L;
        Object[] statsLoopEnd = null;
        if (p99) {
            gc1 = gcSnap(); jit1 = jitMs(); cpu1 = cpuNs(); alloc1 = tmx.getThreadAllocatedBytes(tid);
            statsLoopEnd = TierShims.statsFields(b.idx); // the loop's counters are read at the loop end, before the settle below lets a running task finish
            final long ts0 = System.nanoTime();
            if (b.idx instanceof TierShims.Wrap && !((TierShims.Wrap) b.idx).settle(settleMs)) System.err.println("WARN settle timed out after " + settleMs + " ms");
            settleNs = System.nanoTime() - ts0;
            if (loopAfterSettle) statsLoopEnd = TierShims.statsFields(b.idx); // fix7: every task the loop triggered is in the loop_ deltas
            postT0 = new long[quietN]; postDur = new long[quietN]; postAl = new long[quietN];
            quietPass(b.idx, b.ds.queries, quietN, postT0, postDur, postAl, tmx, tid); // fix6: quiet again, after the worker went idle: the state without the activity
            for (int i = 0; i < 2; i++) { final long g0 = System.nanoTime(); System.gc(); gcMark(g0, System.nanoTime()); } // fix6: two known pauses at the end of the run (calibration of the GC log clock)
        }
        final Resource.Rss rssEnd = Resource.readAfterGc(); // third RSS point of a mixed row: after the turns
        final Object[] statsAfter = TierShims.statsFields(b.idx);
        final Object[] tierCols = act == null ? new Object[0] : cat(cat(phaseFields("q", qs, qPhase), phaseFields("ins", ins, insPhase)), TierShims.loopFields(statsBefore, p99 ? statsLoopEnd : statsAfter)); // before the sort: the phase arrays are aligned with the call order
        if (p99) { // fix6: the trace, in call order (before the sort): Q,phase,i,turn,j,t0_ns,dur_ns,alloc_bytes,activity flag
            final StringBuilder tr = new StringBuilder("# kind,phase,i,turn,j,t0_ns,dur_ns,alloc_b,act\n");
            for (int i = 0; i < quietN; i++) tr.append("Q,pre,").append(i).append(",-1,-1,").append(preT0[i]).append(',').append(preDur[i]).append(',').append(preAl[i]).append(",-1\n");
            for (int i = 0; i < qs.length; i++) tr.append("Q,loop,").append(i).append(',').append(i / qPerTurn).append(',').append(qJ[i]).append(',').append(qT0[i]).append(',').append(qs[i]).append(',').append(qAl[i]).append(',').append(qPhase[i]).append('\n');
            for (int i = 0; i < quietN; i++) tr.append("Q,post,").append(i).append(",-1,-1,").append(postT0[i]).append(',').append(postDur[i]).append(',').append(postAl[i]).append(",-1\n");
            Files.createDirectories(trace.toAbsolutePath().getParent());
            Files.writeString(trace, tr.toString());
        }
        Arrays.sort(ins); Arrays.sort(qs);
        Object[] p99Cols = new Object[0];
        if (p99) {
            final long[] alS = qAl.clone();
            Arrays.sort(alS);
            double alMean = 0;
            for (final long x : qAl) alMean += x;
            alMean /= Math.max(1, qAl.length);
            final double loopCpu = (cpu1 - cpu0) / 1e9;
            final List<Object> pc = new ArrayList<>();
            kv(pc, "p99_mode", 1); kv(pc, "arm", a.getOrDefault("arm", "")); kv(pc, "rep", geti(a, "rep", 0)); kv(pc, "dry_inserts", dry ? 1 : 0);
            kv(pc, "trace_path", trace.toString()); kv(pc, "gclog_path", System.getenv().getOrDefault("OWNVEC_GCLOG", ""));
            kv(pc, "jvm_flags", String.join(" ", java.lang.management.ManagementFactory.getRuntimeMXBean().getInputArguments()));
            kv(pc, "java_tool_options", System.getenv().getOrDefault("JAVA_TOOL_OPTIONS", ""));
            kv(pc, "heap_max_mb", mb(Runtime.getRuntime().maxMemory())); kv(pc, "gc_beans", gcNames()); kv(pc, "gc_marks_ns", gcMarkText());
            kv(pc, "loop_t0_ns", tAll); kv(pc, "loop_t1_ns", tEnd);
            kv(pc, "pre_t0_ns", preT0[0]); kv(pc, "pre_t1_ns", preT0[quietN - 1] + preDur[quietN - 1]);
            kv(pc, "post_t0_ns", postT0[0]); kv(pc, "post_t1_ns", postT0[quietN - 1] + postDur[quietN - 1]);
            kv(pc, "settle_ms", settleNs / 1e6); kv(pc, "settle_ms_max", settleMs); kv(pc, "insert_rate", insertRate); kv(pc, "loop_stats_after_settle", loopAfterSettle ? 1 : 0);
            kv(pc, "q_p999_us", pct(qs, 0.999)); kv(pc, "q_max_us", qs[qs.length - 1] / 1e3);
            kv(pc, "q_alloc_mean_b", alMean); kv(pc, "q_alloc_p50_b", (double) alS[alS.length / 2]); kv(pc, "q_alloc_p99_b", (double) alS[Math.max(0, (int) Math.ceil(0.99 * alS.length) - 1)]);
            kv(pc, "loop_alloc_mb", mb(alloc1 - alloc0));
            kv(pc, "gc_count_loop", gc1[0] - gc0[0]); kv(pc, "gc_ms_loop", gc1[1] - gc0[1]); kv(pc, "gc_count_total", gcSnap()[0]);
            kv(pc, "jit_ms_loop", jit1 - jit0); kv(pc, "loop_cpu_s", loopCpu); kv(pc, "loop_cores_busy", loopCpu / Math.max(1e-9, loopS));
            pc.addAll(Arrays.asList(dist("quiet_pre", preDur))); pc.addAll(Arrays.asList(dist("quiet_post", postDur)));
            pc.addAll(Arrays.asList(TierShims.configFields(b.idx)));
            if (warmTurns > 0) { // fix8: only a warmed run has these columns; the rows of a run without --warmTurns keep the fix6 columns exactly
                kv(pc, "warm_turns", warmTurns); kv(pc, "warm_inserts", warmInserts); kv(pc, "warm_queries", warmQueries); kv(pc, "warm_fresh_hits", warmFresh);
                kv(pc, "warm_s", warmS); kv(pc, "warm_settle_ms", warmSettleMs); kv(pc, "loop_start_size", loopStartSize);
                kv(pc, "warm_note", "the timed loop starts from " + loopStartSize + " vectors, " + warmInserts + " more than an unwarmed run (" + warmTurns + " warm turns x " + ipt + " inserts); its vectors and RNG stream are the unwarmed run's, its ids start at " + idBase + "; quiet_pre was measured before the warm-up");
            }
            p99Cols = pc.toArray();
        }
        Object[] row = cat(common("mixed", b), "set", a.getOrDefault("set", ""), "turns", turns, "queries", qs.length, "q_p50_us", pct(qs, 0.5), "q_p99_us", pct(qs, 0.99),
            "ins_p50_us", pct(ins, 0.5), "ins_p99_us", pct(ins, 0.99), "fresh_hit_rate", dry ? Double.NaN : fresh / (double) turns, "loop_s", loopS, "final_size", b.idx.size(), "build_s", b.addS + b.buildS,
            "bytes_held_mb", mb(b.idx.bytesHeld()), "jvm_build_no", b.buildNo, "inserts_per_turn", ipt, "inserts", ins.length);
        row = cat(row, resourceFields(b, rssEnd));
        row = cat(row, tierCols);
        row = cat(row, p99Cols);
        emit("mixed", a, Json.row(row));
        b.idx.close();
    }
}
