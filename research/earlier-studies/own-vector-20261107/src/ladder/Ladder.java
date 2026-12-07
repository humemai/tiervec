package com.humemai.vec;

import com.humemai.vec.harness.Datasets;
import com.humemai.vec.harness.GroundTruth;
import com.humemai.vec.harness.Json;

import java.io.IOException;
import java.lang.foreign.Arena;
import java.lang.foreign.MemorySegment;
import java.lang.foreign.ValueLayout;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.Paths;
import java.nio.file.StandardOpenOption;
import java.util.Arrays;
import java.util.HashMap;
import java.util.Map;
import java.util.Random;

/**
 * The ladder runner (README, 2026-11-07 section). Sub-commands, options as --key value:
 *   pack --dataset D --n N --out FILE
 *        build the graph tier natively (GraphIndex.Params.defaults), seal it, pack it (LadGraph) into FILE; prints the fingerprint.
 *   run  --dataset D --n N --arm A --flavor vec|scalar --pack FILE --rep R [--efs 50:100] [--warm 5] [--passes 5] [--nq 1000] [--results FILE]
 *        one arm in this JVM. Arms: L0 (builds natively here, then also measures L0b), L1, L2, L2w, L3p, L3pn, L3b, L3bn, L4. Native arms need
 *        -Dladder.lib=...; the "n" arms are started with -Dladder.critical=false by ladder.sh. One jsonl row per ef.
 *   ffm  --dim D [--iters 20000000] [--rep R] [--results FILE]
 *        cost of an empty downcall (three shapes), of the real kernels (native and Java) at this dimension; needs -Dladder.lib=...
 * Protocol per ef: warm passes over the queries, then measured passes; per query System.nanoTime; recall@10 of the first measured pass against the
 * existing exact ground truth (GroundTruth, top 100).
 */
public final class Ladder {
    static final Path RESULTS = Paths.get(System.getenv().getOrDefault("OWNVEC_RESULTS", "~/build-scratch/own-vector-20261107/results"));
    static volatile float SINK;

    public static void main(String[] argv) throws Throwable {
        if (argv.length == 0) { System.err.println("usage: Ladder pack|run|ffm --key value ... (see Ladder.java header)"); System.exit(2); }
        final Map<String, String> a = new HashMap<>();
        for (int i = 1; i + 1 < argv.length; i += 2) a.put(argv[i].replaceFirst("^--", ""), argv[i + 1]);
        switch (argv[0]) {
            case "pack": pack(a); break;
            case "run": run(a); break;
            case "ffm": ffm(a); break;
            default: System.err.println("unknown command " + argv[0]); System.exit(2);
        }
    }

    // ------------------------------------------------------------------ helpers
    static int geti(Map<String, String> a, String k, int d) { return a.containsKey(k) ? Integer.parseInt(a.get(k)) : d; }

    static String need(Map<String, String> a, String k) {
        final String v = a.get(k);
        if (v == null) throw new IllegalArgumentException("missing --" + k);
        return v;
    }

    static void emit(Map<String, String> a, String file, String row) throws IOException {
        System.out.println(row);
        final Path f = a.containsKey("results") ? Paths.get(a.get("results")) : RESULTS.resolve(file);
        Files.createDirectories(f.toAbsolutePath().getParent());
        Files.writeString(f, row + "\n", StandardOpenOption.CREATE, StandardOpenOption.APPEND);
    }

    static String cpuModel() {
        try {
            for (final String l : Files.readAllLines(Paths.get("/proc/cpuinfo"))) if (l.startsWith("model name")) return l.substring(l.indexOf(':') + 1).trim();
        } catch (IOException e) { /* unknown */ }
        return "unknown";
    }

    static String isaFlags() {
        final StringBuilder sb = new StringBuilder();
        try {
            for (final String l : Files.readAllLines(Paths.get("/proc/cpuinfo"))) {
                if (!l.startsWith("flags")) continue;
                for (final String f : l.substring(l.indexOf(':') + 1).trim().split(" ")) if (f.equals("avx2") || f.equals("fma") || f.startsWith("avx512")) sb.append(f).append(' ');
                break;
            }
        } catch (IOException e) { /* unknown */ }
        return sb.length() == 0 ? "no avx2/fma/avx512" : sb.toString().trim();
    }

    static GraphIndex buildGraph(Datasets ds, int n) {
        final GraphIndex g = new GraphIndex(ds.dim, ds.metric, GraphIndex.Params.defaults());
        for (int i = 0; i < n; i++) g.add(i, ds.base[i]);
        return g;
    }

    static int[] parseEfs(String s, int rep) {
        final String[] p = s.split(":");
        final int[] efs = new int[p.length];
        for (int i = 0; i < p.length; i++) efs[i] = Integer.parseInt(p[rep % 2 == 0 ? p.length - 1 - i : i].trim());
        return efs;
    }

    static LadSearcher make(String arm, boolean scalar, LadGraph lg, int maxEf) {
        switch (arm) {
            case "L1": return new LadSearch1(lg, scalar);
            case "L2": return new LadSearch2(lg, scalar, 1);
            case "L2w": return new LadSearch2(lg, scalar, 4);
            case "L3p": case "L3pn": return new LadSearch3(lg, false);
            case "L3b": case "L3bn": return new LadSearch3(lg, true);
            case "L4": return new LadSearch4(lg, maxEf);
            default: throw new IllegalArgumentException("unknown arm " + arm + " (L0, L1, L2, L2w, L3p, L3pn, L3b, L3bn, L4)");
        }
    }

    static final class Res { int ef; double recall, p50, p99, mean, callsPerQuery; }

    static Res measure(LadSearcher s, float[][] queries, int[][] gt, int ef, int warm, int passes) {
        final int nq = queries.length;
        for (int w = 0; w < warm; w++) for (int qi = 0; qi < nq; qi++) s.search(queries[qi], 10, ef);
        final long[] lat = new long[passes * nq];
        final long[][] ret = new long[nq][];
        final long c0 = s.downcalls();
        for (int p = 0; p < passes; p++) {
            for (int qi = 0; qi < nq; qi++) {
                final long t = System.nanoTime();
                final Hit[] h = s.search(queries[qi], 10, ef);
                lat[p * nq + qi] = System.nanoTime() - t;
                if (p == 0) { ret[qi] = new long[h.length]; for (int j = 0; j < h.length; j++) ret[qi][j] = h[j].id(); }
            }
        }
        final long calls = s.downcalls() - c0;
        Arrays.sort(lat);
        final Res r = new Res();
        r.ef = ef;
        r.recall = GroundTruth.recall(gt, ret, 10);
        r.p50 = lat[Math.max(0, (int) Math.ceil(0.5 * lat.length) - 1)] / 1e3;
        r.p99 = lat[Math.max(0, (int) Math.ceil(0.99 * lat.length) - 1)] / 1e3;
        long sum = 0;
        for (final long x : lat) sum += x;
        r.mean = sum / (double) lat.length / 1e3;
        r.callsPerQuery = calls / (double) lat.length;
        return r;
    }

    static String row(Datasets ds, int n, String arm, String label, String flavor, int rep, String fp, Res r, int nq, int warm, int passes, double buildS, String note) {
        final boolean nat = arm.startsWith("L3") || arm.equals("L4");
        return Json.row("cmd", "ladder", "dataset", ds.name, "n", n, "dim", ds.dim, "metric", ds.metric.name(), "arm", arm, "label", label, "flavor", flavor,
            "native_flavor", nat ? (LadNative.FLAVOR_CODE == 1 ? "avx2" : "scalar") : "none", "critical", nat ? LadNative.CRITICAL_USED : false,
            "rep", rep, "ef", r.ef, "recall10", r.recall, "p50_us", r.p50, "p99_us", r.p99, "mean_us", r.mean, "qps", 1e6 / r.mean, "nq", nq, "warm", warm, "passes", passes,
            "ffm_calls_per_query", r.callsPerQuery, "fp", fp, "build_s", buildS, "note", note, "jdk", System.getProperty("java.version"), "cpu", cpuModel(), "isa", isaFlags(),
            "cpus", Runtime.getRuntime().availableProcessors(), "ts", java.time.OffsetDateTime.now().toString());
    }

    // ------------------------------------------------------------------ pack
    static void pack(Map<String, String> a) throws Exception {
        final int n = geti(a, "n", 100000);
        final Datasets ds = Datasets.load(a.getOrDefault("dataset", "sift128"), n, geti(a, "nq", 1000));
        final long t0 = System.nanoTime();
        final GraphIndex g = buildGraph(ds, n);
        final double buildS = (System.nanoTime() - t0) / 1e9;
        final SealedGraph sg = g.seal();
        final LadGraph lg = LadGraph.from(sg);
        final Path out = Paths.get(need(a, "out"));
        lg.write(out);
        final LadGraph back = LadGraph.read(out);
        if (!back.sameAs(lg)) throw new IllegalStateException("pack file does not read back equal: " + out);
        emit(a, "ladder-pack.jsonl", Json.row("cmd", "ladder-pack", "dataset", ds.name, "n", n, "dim", ds.dim, "metric", ds.metric.name(), "deg0", lg.deg0, "entry", lg.entry,
            "max_level", lg.maxLevel, "build_s", buildS, "fp", Long.toHexString(lg.fingerprint()), "file", out.toString(), "jdk", System.getProperty("java.version"),
            "ts", java.time.OffsetDateTime.now().toString()));
    }

    // ------------------------------------------------------------------ run
    static void run(Map<String, String> a) throws Throwable {
        final String arm = need(a, "arm"), flavor = a.getOrDefault("flavor", "vec");
        final int rep = geti(a, "rep", 1), n = geti(a, "n", 100000), nq = geti(a, "nq", 1000), warm = geti(a, "warm", 5), passes = geti(a, "passes", 5);
        final int[] efs = parseEfs(a.getOrDefault("efs", "50:100"), rep);
        int maxEf = 0;
        for (final int e : efs) maxEf = Math.max(maxEf, e);
        final Datasets ds = Datasets.load(a.getOrDefault("dataset", "sift128"), n, nq);
        final int[][] gt = GroundTruth.get(ds, n, 4);
        final boolean scalar = flavor.equals("scalar");
        if (arm.startsWith("L3") || arm.equals("L4")) {
            if (LadNative.FLAVOR_CODE != (scalar ? 0 : 1))
                throw new IllegalStateException("flavor " + flavor + " requested but the loaded library reports flavor code " + LadNative.FLAVOR_CODE + " (" + LadNative.LIB + ")");
            if (arm.endsWith("n") && LadNative.CRITICAL_USED) throw new IllegalStateException("arm " + arm + " must run with -Dladder.critical=false");
            if (!arm.endsWith("n") && !arm.equals("L4") && LadNative.CRITICAL_REQUESTED && !LadNative.CRITICAL_USED)
                System.err.println("WARN critical downcalls were requested but Linker.Option.critical could not be applied: this arm ran with ordinary downcalls");
        }
        if (arm.equals("L0")) { runL0(a, ds, n, nq, warm, passes, rep, efs, gt); return; }
        final LadGraph lg = LadGraph.read(Paths.get(need(a, "pack")));
        if (lg.n != n || lg.dim != ds.dim) throw new IllegalStateException("pack file " + a.get("pack") + " holds n=" + lg.n + " dim=" + lg.dim + ", asked n=" + n + " dim=" + ds.dim);
        final String fp = Long.toHexString(lg.fingerprint());
        final LadSearcher s = make(arm, scalar, lg, maxEf);
        System.err.println("INFO arm " + arm + " label " + s.label() + " fp " + fp + " efs " + Arrays.toString(efs));
        for (final int ef : efs) {
            final Res r = measure(s, ds.queries, gt, ef, warm, passes);
            emit(a, "ladder.jsonl", row(ds, n, arm, s.label(), flavor, rep, fp, r, nq, warm, passes, 0.0, ""));
        }
        s.close();
    }

    static void runL0(Map<String, String> a, Datasets ds, int n, int nq, int warm, int passes, int rep, int[] efs, int[][] gt) throws Exception {
        final long t0 = System.nanoTime();
        final GraphIndex gi = buildGraph(ds, n);
        final double buildS = (System.nanoTime() - t0) / 1e9;
        System.err.println("INFO L0 built in " + buildS + " s");
        final LadSearcher l0 = new LadL0(gi);
        final Res[] r0 = new Res[efs.length];
        for (int i = 0; i < efs.length; i++) r0[i] = measure(l0, ds.queries, gt, efs[i], warm, passes);
        final SealedGraph sg = gi.seal();
        final String fp = Long.toHexString(LadGraph.from(sg).fingerprint());
        for (final Res r : r0) emit(a, "ladder.jsonl", row(ds, n, "L0", l0.label(), "vec", rep, fp, r, nq, warm, passes, buildS, "GraphIndex.search as built"));
        final LadSearcher l0b = new LadL0(sg);
        for (final int ef : efs) {
            final Res r = measure(l0b, ds.queries, gt, ef, warm, passes);
            emit(a, "ladder.jsonl", row(ds, n, "L0b", l0b.label(), "vec", rep, fp, r, nq, warm, passes, buildS, "descriptive: SealedGraph, measured after L0 in the same JVM"));
        }
    }

    // ------------------------------------------------------------------ ffm overhead
    static long loopNoop0(long it) throws Throwable {
        final long t0 = System.nanoTime();
        for (long i = 0; i < it; i++) LadNative.NOOP0.invokeExact();
        return System.nanoTime() - t0;
    }

    static long loopEmptyPair(long it, MemorySegment q, MemorySegment v, int vecs, int dim) throws Throwable {
        float acc = 0f; int row = 0;
        final long t0 = System.nanoTime();
        for (long i = 0; i < it; i++) { acc += (float) LadNative.EPAIR.invokeExact(q, v, (long) row, dim); if (++row == vecs) row = 0; }
        final long t = System.nanoTime() - t0;
        SINK += acc;
        return t;
    }

    static long loopEmptyBatch(long it, MemorySegment q, MemorySegment v, MemorySegment ids, int cnt, int dim, MemorySegment out) throws Throwable {
        final long t0 = System.nanoTime();
        for (long i = 0; i < it; i++) LadNative.EBATCH.invokeExact(q, v, ids, cnt, dim, out);
        return System.nanoTime() - t0;
    }

    static long loopL2Pair(long it, MemorySegment q, MemorySegment v, int vecs, int dim) throws Throwable {
        float acc = 0f; int row = 0;
        final long t0 = System.nanoTime();
        for (long i = 0; i < it; i++) { acc += (float) LadNative.L2P.invokeExact(q, v, (long) row, dim); if (++row == vecs) row = 0; }
        final long t = System.nanoTime() - t0;
        SINK += acc;
        return t;
    }

    static long loopL2Batch(long it, MemorySegment q, MemorySegment v, MemorySegment ids, int cnt, int dim, MemorySegment out) throws Throwable {
        final long t0 = System.nanoTime();
        for (long i = 0; i < it; i++) LadNative.L2B.invokeExact(q, v, ids, cnt, dim, out);
        return System.nanoTime() - t0;
    }

    static long loopJavaL2(long it, float[] jq, float[] jv, int vecs, int dim) {
        float acc = 0f; int row = 0;
        final long t0 = System.nanoTime();
        for (long i = 0; i < it; i++) { acc += Kern.l2(jq, 0, jv, row * dim, dim); if (++row == vecs) row = 0; }
        final long t = System.nanoTime() - t0;
        SINK += acc;
        return t;
    }

    interface Loop { long run(long it) throws Throwable; }

    static void ffmShape(Map<String, String> a, String shape, long it, int perCall, int dim, int rep, Loop l) throws Throwable {
        l.run(Math.max(1000L, it / 5)); // warm: compile the loop
        final int blocks = 5;
        final double[] ns = new double[blocks];
        for (int b = 0; b < blocks; b++) ns[b] = l.run(it) / (double) it / perCall;
        Arrays.sort(ns);
        emit(a, "ladder-ffm.jsonl", Json.row("cmd", "ladder-ffm", "shape", shape, "dim", dim, "calls_per_block", it, "distances_per_call", perCall, "blocks", blocks, "rep", rep,
            "ns_per_unit_min", ns[0], "ns_per_unit_median", ns[blocks / 2], "ns_per_unit_max", ns[blocks - 1],
            "native_flavor", LadNative.FLAVOR_CODE == 1 ? "avx2" : "scalar", "critical", LadNative.CRITICAL_USED, "lib", String.valueOf(LadNative.LIB),
            "jdk", System.getProperty("java.version"), "cpu", cpuModel(), "ts", java.time.OffsetDateTime.now().toString()));
    }

    static void ffm(Map<String, String> a) throws Throwable {
        final int dim = geti(a, "dim", 128), rep = geti(a, "rep", 1), vecs = 1000, cnt = 16;
        final long it = Long.parseLong(a.getOrDefault("iters", "20000000"));
        System.err.println("INFO ffm flavor code " + LadNative.FLAVOR_CODE + " critical used " + LadNative.CRITICAL_USED + " lib " + LadNative.LIB);
        final Random rnd = new Random(7);
        final float[] jq = new float[dim], jv = new float[dim * vecs];
        for (int i = 0; i < dim; i++) jq[i] = rnd.nextFloat() - 0.5f;
        for (int i = 0; i < jv.length; i++) jv[i] = rnd.nextFloat() - 0.5f;
        try (Arena ar = Arena.ofShared()) {
            final MemorySegment q = ar.allocate(4L * dim, 64L), v = ar.allocate(4L * dim * vecs, 64L), ids = ar.allocate(4L * cnt, 64L), out = ar.allocate(4L * cnt, 64L);
            MemorySegment.copy(jq, 0, q, ValueLayout.JAVA_FLOAT, 0L, dim);
            MemorySegment.copy(jv, 0, v, ValueLayout.JAVA_FLOAT, 0L, jv.length);
            for (int j = 0; j < cnt; j++) ids.setAtIndex(ValueLayout.JAVA_INT, (long) j, (j * 61) % vecs);
            ffmShape(a, "noop0", it, 1, dim, rep, x -> loopNoop0(x));
            ffmShape(a, "empty_pair", it, 1, dim, rep, x -> loopEmptyPair(x, q, v, vecs, dim));
            ffmShape(a, "empty_batch16", it / cnt, 1, dim, rep, x -> loopEmptyBatch(x, q, v, ids, cnt, dim, out));
            ffmShape(a, "native_l2_pair", it, 1, dim, rep, x -> loopL2Pair(x, q, v, vecs, dim));
            ffmShape(a, "native_l2_batch16", it / cnt, cnt, dim, rep, x -> loopL2Batch(x, q, v, ids, cnt, dim, out));
            ffmShape(a, "java_l2_pair", it, 1, dim, rep, x -> loopJavaL2(x, jq, jv, vecs, dim));
        }
    }
}
