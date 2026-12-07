package com.humemai.vec.harness;

import com.humemai.vec.Hit;
import com.humemai.vec.Metric;
import com.humemai.vec.VecIndex;

import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.Random;
import java.util.SplittableRandom;
import java.util.function.IntFunction;
import java.util.function.LongPredicate;

/**
 * FilterTest (queue line ownvec-filter-test, script harness/test-filter.sh; README, "Filter pushdown rules: T26 to T29"). Synthetic data (24 dimensions) except part E.
 *  A  the allow-set generators (FilterBench.allowBits): popcount = m, determinism, random nested over m, range contiguous, clustered = the m nearest to the seeded centroid (L2 and cosine), all, bad arguments rejected.
 *  B  the ground truth over the allowed set (FilterBench.truth) equals a naive sort of the allowed ids (L2 and DOT), and for m below k it is exactly the allowed set.
 *  C  all four index kinds (graph live, graph sealed, tier with 3 segments, tier cap 1, flat exact, IVF) at n = 3000, 3 patterns x m = 1500, 300, 30, 3: no returned id outside the allowed set, no duplicates, flat
 *     exact (size min(10, m), recall at least 0.999), IVF size min(10, m), graph kinds recall at least 0.85 at m >= 300. Floors are low on purpose: the run measures the real values, the test only guards the contract.
 *  D  the path signal at n = 20000, ef 10: a sparse allow set (12 ids) makes graph, sealed graph and a 2-segment tier run their exact scan (predicate calls above the walk bound, result equal to the exact top 10 over the
 *     allowed set), a dense one (half of the ids) does not (calls at or below the bound): the inference of FilterBench.walkBound holds in both directions.
 *  E  FilterBench.run end to end on sift128 n=3000, 50 queries (flat, graph, tier with 3 segments): the row count, the columns, violations 0, exceptions 0, flat recall at least 0.999 and one predicate call per row
 *     per query, walk_bound and fallback_any_share on graph and tier rows (the dataset files are needed: a missing file FAILS, never skips).
 * Prints PASS or FAIL per check and a last line with the counts; exit code 1 on any failure or on fewer checks than expected.
 */
public final class FilterTest {
    static final int MIN_CHECKS = 150;
    static final int DIM = 24;
    static final int K = 10;
    static int checks = 0, failures = 0;

    static void check(String name, boolean ok, String detail) {
        checks++;
        if (ok) System.out.println("PASS " + name);
        else { failures++; System.out.println("FAIL " + name + " " + detail); }
    }

    static float[] vec(long id) {
        final SplittableRandom r = new SplittableRandom(id * 0x9E3779B97F4A7C15L + 12345L);
        final float[] v = new float[DIM];
        for (int i = 0; i < DIM; i++) v[i] = (float) r.nextGaussian();
        return v;
    }

    static float[][] rows(int n, long off) {
        final float[][] r = new float[n][];
        for (int i = 0; i < n; i++) r[i] = vec(off + i);
        return r;
    }

    static boolean contiguous(long[] bits, int n, int m) {
        int first = -1, last = -1;
        for (int i = 0; i < n; i++) if (FilterBench.inSet(bits, n, i)) { if (first < 0) first = i; last = i; }
        return first >= 0 && last - first + 1 == m;
    }

    static boolean nearest(long[] bits, int n, float[][] rows, Metric metric) {
        final float[] cv = rows[new Random(FilterBench.SEED + 303).nextInt(n)];
        float minA = Float.POSITIVE_INFINITY, maxN = Float.NEGATIVE_INFINITY;
        for (int i = 0; i < n; i++) {
            final float s = Vec.score(metric, cv, rows[i]);
            if (FilterBench.inSet(bits, n, i)) minA = Math.min(minA, s); else maxN = Math.max(maxN, s);
        }
        return minA >= maxN;
    }

    static boolean subset(long[] small, long[] big) {
        for (int i = 0; i < small.length; i++) if ((small[i] & ~big[i]) != 0L) return false;
        return true;
    }

    static boolean rejects(String pattern, int n, int m, IntFunction<float[]> row) {
        try { FilterBench.allowBits(pattern, n, m, row, Metric.L2, FilterBench.SEED); return false; } catch (IllegalArgumentException e) { return true; }
    }

    // ---------------------------------------------------------------- A

    static void partA() {
        final int n = 3000;
        final float[][] rows = rows(n, 0);
        final IntFunction<float[]> row = i -> rows[i];
        for (final int m : new int[] {1500, 300, 30, 3}) {
            final long[] r1 = FilterBench.allowBits("random", n, m, row, Metric.L2, FilterBench.SEED);
            final long[] r2 = FilterBench.allowBits("random", n, m, row, Metric.L2, FilterBench.SEED);
            check("A random m=" + m + " popcount", FilterBench.count(r1) == m, "count " + FilterBench.count(r1));
            check("A random m=" + m + " deterministic", Arrays.equals(r1, r2), "");
            final long[] rg = FilterBench.allowBits("range", n, m, row, Metric.L2, FilterBench.SEED);
            check("A range m=" + m + " popcount", FilterBench.count(rg) == m, "count " + FilterBench.count(rg));
            check("A range m=" + m + " contiguous", contiguous(rg, n, m), "");
            final long[] cl = FilterBench.allowBits("clustered", n, m, row, Metric.L2, FilterBench.SEED);
            check("A clustered m=" + m + " popcount", FilterBench.count(cl) == m, "count " + FilterBench.count(cl));
            check("A clustered m=" + m + " nearest to the centroid", nearest(cl, n, rows, Metric.L2), "");
        }
        final long[] big = FilterBench.allowBits("random", n, 1500, row, Metric.L2, FilterBench.SEED);
        final long[] small = FilterBench.allowBits("random", n, 300, row, Metric.L2, FilterBench.SEED);
        check("A random is nested over m", subset(small, big), "");
        final long[] other = FilterBench.allowBits("random", n, 300, row, Metric.L2, FilterBench.SEED + 1);
        check("A random differs for another seed", !Arrays.equals(small, other), "");
        final long[] all = FilterBench.allowBits("all", n, n, row, Metric.L2, FilterBench.SEED);
        check("A all popcount", FilterBench.count(all) == n, "count " + FilterBench.count(all));
        final long[] cos = FilterBench.allowBits("clustered", n, 300, row, Metric.COSINE, FilterBench.SEED);
        check("A clustered cosine nearest to the centroid", nearest(cos, n, rows, Metric.COSINE) && FilterBench.count(cos) == 300, "");
        check("A rejects m = 0", rejects("random", n, 0, row), "");
        check("A rejects an unknown pattern", rejects("nope", n, 10, row), "");
    }

    // ---------------------------------------------------------------- B

    static int[] naive(float[][] rows, Metric metric, float[] q, long[] bits, int n) {
        final List<Integer> ids = new ArrayList<>();
        for (int i = 0; i < n; i++) if (FilterBench.inSet(bits, n, i)) ids.add(i);
        final float[] sc = new float[n];
        for (final int i : ids) sc[i] = Vec.score(metric, q, rows[i]);
        ids.sort((x, y) -> { final int c = Float.compare(sc[y], sc[x]); return c != 0 ? c : Integer.compare(x, y); });
        final int w = Math.min(K, ids.size());
        final int[] r = new int[w];
        for (int i = 0; i < w; i++) r[i] = ids.get(i);
        return r;
    }

    static int sameAsNaive(float[][] rows, Metric metric, float[][] qs, long[] bits, int n, int[][] gt) {
        int same = 0;
        for (int q = 0; q < qs.length; q++) if (Arrays.equals(gt[q], naive(rows, metric, qs[q], bits, n))) same++;
        return same;
    }

    static void partB() {
        final int n = 3000;
        final float[][] rows = rows(n, 0), qs = rows(30, 1_000_000L);
        final IntFunction<float[]> row = i -> rows[i];
        final long[] rnd = FilterBench.allowBits("random", n, 300, row, Metric.L2, FilterBench.SEED);
        final int[][] g1 = FilterBench.truth(row, Metric.L2, qs, rnd, n, 2);
        check("B truth L2 equals a naive sort of the allowed ids (30 queries)", sameAsNaive(rows, Metric.L2, qs, rnd, n, g1) == 30, "same " + sameAsNaive(rows, Metric.L2, qs, rnd, n, g1));
        final int[][] g2 = FilterBench.truth(row, Metric.DOT, qs, rnd, n, 2);
        check("B truth DOT equals a naive sort of the allowed ids (30 queries)", sameAsNaive(rows, Metric.DOT, qs, rnd, n, g2) == 30, "same " + sameAsNaive(rows, Metric.DOT, qs, rnd, n, g2));
        final long[] tiny = FilterBench.allowBits("range", n, 3, row, Metric.L2, FilterBench.SEED);
        final int[][] g3 = FilterBench.truth(row, Metric.L2, qs, tiny, n, 2);
        boolean len3 = true, exactSet = true;
        for (final int[] r : g3) {
            len3 &= r.length == 3;
            for (final int id : r) exactSet &= FilterBench.inSet(tiny, n, id);
        }
        check("B truth with 3 allowed ids has length 3", len3, "");
        check("B truth with 3 allowed ids is the allowed set", exactSet && len3, "");
    }

    // ---------------------------------------------------------------- C

    static final class Arm {
        final String name, index, ctor, kind;
        Arm(String name, String index, String ctor, String kind) { this.name = name; this.index = index; this.ctor = ctor; this.kind = kind; }
    }

    static final String TD3 = "tailLimit=1000000000,tailAgeMs=0,maxSegments=1000000,mergeRatePerSec=0,sealEvery=1000";
    static final Arm[] ARMS = {
        new Arm("graph", "graph", "", "graph"),
        new Arm("sealed", "graph", "sealed=true", "graph"),
        new Arm("tier3", "tier", TD3, "graph"),
        new Arm("cap1", "tier", "maxSegments=1,mergeFan=2,mergeRatePerSec=0", "graph"),
        new Arm("flat", "flat", "quant=NONE", "exact"),
        new Arm("ivf", "ivf", "", "ivf")};

    static VecIndex build(Arm a, float[][] rows) throws Exception {
        final VecIndex idx = Registry.create(a.index, DIM, Metric.L2, Bench.kvs(a.ctor));
        for (int i = 0; i < rows.length; i++) idx.add(i, rows[i]);
        Registry.build(idx);
        if (idx.size() != rows.length) throw new IllegalStateException(a.name + " size " + idx.size());
        return idx;
    }

    static void partC() throws Exception {
        final int n = 3000;
        final float[][] rows = rows(n, 0), qs = rows(60, 1_000_000L);
        final IntFunction<float[]> row = i -> rows[i];
        final VecIndex[] idx = new VecIndex[ARMS.length];
        for (int i = 0; i < ARMS.length; i++) idx[i] = build(ARMS[i], rows);
        try {
            for (final String pat : FilterBench.PATTERNS) {
                for (final int m : new int[] {1500, 300, 30, 3}) {
                    final long[] bits = FilterBench.allowBits(pat, n, m, row, Metric.L2, FilterBench.SEED);
                    final int[][] gt = FilterBench.truth(row, Metric.L2, qs, bits, n, 2);
                    final LongPredicate allow = id -> FilterBench.inSet(bits, n, id);
                    for (int ai = 0; ai < ARMS.length; ai++) {
                        final Arm arm = ARMS[ai];
                        final long[][] ret = new long[qs.length][];
                        long viol = 0, dup = 0, full = 0;
                        for (int q = 0; q < qs.length; q++) {
                            final Hit[] h = idx[ai].search(qs[q], K, allow);
                            ret[q] = new long[h.length];
                            for (int j = 0; j < h.length; j++) {
                                ret[q][j] = h[j].id();
                                if (!FilterBench.inSet(bits, n, ret[q][j])) viol++;
                                for (int p = 0; p < j; p++) if (ret[q][p] == ret[q][j]) { dup++; break; }
                            }
                            if (h.length == Math.min(K, m)) full++;
                        }
                        final String tag = "C " + arm.name + " " + pat + " m=" + m;
                        final double rec = FilterBench.recall(gt, ret);
                        check(tag + " no id outside the allowed set, no duplicates", viol == 0 && dup == 0, "violations " + viol + " duplicates " + dup);
                        if (arm.kind.equals("exact")) {
                            check(tag + " exact: size min(10, m) in every query", full == qs.length, "full " + full);
                            check(tag + " exact: recall at least 0.999", rec >= 0.999, "recall " + rec);
                        } else if (arm.kind.equals("ivf")) {
                            check(tag + " size min(10, m) in every query", full == qs.length, "full " + full);
                        } else if (m >= 300) {
                            check(tag + " recall at least 0.85", rec >= 0.85, "recall " + rec);
                        }
                        System.out.println("INFO " + tag + " recall " + rec + " full " + full + "/" + qs.length);
                    }
                }
            }
        } finally {
            for (final VecIndex x : idx) x.close();
        }
    }

    // ---------------------------------------------------------------- D

    static long countCalls(VecIndex idx, float[] q, long[] bits, int n) {
        final long[] c = new long[1];
        idx.search(q, K, id -> { c[0]++; return FilterBench.inSet(bits, n, id); });
        return c[0];
    }

    static void partD() throws Exception {
        final int n = 20000;
        final float[][] rows = rows(n, 0), qs = rows(40, 1_000_000L);
        final IntFunction<float[]> row = i -> rows[i];
        final long[] sparse = FilterBench.allowBits("random", n, 12, row, Metric.L2, FilterBench.SEED);
        final long[] dense = FilterBench.allowBits("random", n, 10000, row, Metric.L2, FilterBench.SEED);
        final int[][] gtS = FilterBench.truth(row, Metric.L2, qs, sparse, n, 2);
        final Arm[] arms = {
            new Arm("graph", "graph", "", "graph"),
            new Arm("sealed", "graph", "sealed=true", "graph"),
            new Arm("tier2", "tier", "tailLimit=1000000000,tailAgeMs=0,maxSegments=1000000,mergeRatePerSec=0,sealEvery=10000", "graph")};
        final long[] bounds = {Math.max(500L, n / 20L) + 70L, Math.max(500L, n / 20L) + 70L, 2L * (Math.max(500L, 10000 / 20L) + 70L)};
        for (int ai = 0; ai < arms.length; ai++) {
            final Arm arm = arms[ai];
            final VecIndex idx = build(arm, rows);
            try {
                if (!Registry.setParam(idx, "efSearch", "10")) throw new IllegalStateException("no efSearch setter on " + arm.name);
                int fb = 0, dn = 0;
                final long[][] ret = new long[qs.length][];
                long viol = 0;
                for (int q = 0; q < qs.length; q++) {
                    if (countCalls(idx, qs[q], sparse, n) > bounds[ai]) fb++;
                    if (countCalls(idx, qs[q], dense, n) <= bounds[ai]) dn++;
                    final Hit[] h = idx.search(qs[q], K, id -> FilterBench.inSet(sparse, n, id));
                    ret[q] = new long[h.length];
                    for (int j = 0; j < h.length; j++) { ret[q][j] = h[j].id(); if (!FilterBench.inSet(sparse, n, ret[q][j])) viol++; }
                }
                final double rec = FilterBench.recall(gtS, ret);
                final String tag = "D " + arm.name;
                check(tag + " sparse allow set (12 of 20000): the exact scan ran in at least 95% of queries (calls above " + bounds[ai] + ")", fb >= (int) Math.ceil(0.95 * qs.length), "fallback queries " + fb + " of " + qs.length);
                check(tag + " sparse allow set: recall " + (arm.index.equals("tier") ? "at least 0.98" : "1.0") + " of the exact top 10", rec >= (arm.index.equals("tier") ? 0.98 : 0.999), "recall " + rec);
                check(tag + " sparse allow set: no id outside the allowed set", viol == 0, "violations " + viol);
                check(tag + " dense allow set (10000 of 20000): no exact scan in at least 95% of queries (calls at most " + bounds[ai] + ")", dn >= (int) Math.ceil(0.95 * qs.length), "walk-only queries " + dn + " of " + qs.length);
            } finally {
                idx.close();
            }
        }
    }

    // ---------------------------------------------------------------- E

    static List<Map<String, String>> rowsOf(Path f) throws Exception {
        final List<Map<String, String>> out = new ArrayList<>();
        for (final String line : Files.readAllLines(f)) {
            if (!line.startsWith("{")) continue;
            final Map<String, String> m = Json.parse(line);
            if ("filter".equals(m.get("cmd"))) out.add(m);
        }
        return out;
    }

    static double num(Map<String, String> r, String k) {
        final String v = r.get(k);
        return v == null || v.equals("null") ? Double.NaN : Double.parseDouble(v);
    }

    static List<Map<String, String>> runBench(String index, String ctor, String skey, String efs, String efLow) throws Exception {
        final Path tmp = Files.createTempFile("filter-test-", ".jsonl");
        Files.delete(tmp);
        final Map<String, String> a = new HashMap<>();
        a.put("dataset", "sift128"); a.put("n", "3000"); a.put("nq", "50"); a.put("mmap", "0"); a.put("index", index); a.put("ctor", ctor);
        a.put("skey", skey); a.put("efs", efs); a.put("passes", "1"); a.put("countQueries", "50"); a.put("results", tmp.toString());
        if (efLow != null) a.put("efLow", efLow);
        try {
            FilterBench.run(a);
            return rowsOf(tmp);
        } finally {
            Files.deleteIfExists(tmp);
        }
    }

    static boolean allZero(List<Map<String, String>> rs, String col) {
        for (final Map<String, String> r : rs) if (!(num(r, col) == 0.0)) return false;
        return true;
    }

    static void partE() throws Exception {
        final List<Map<String, String>> flat = runBench("flat", "quant=NONE", "none", "0", null);
        check("E flat: 14 rows (none, all, 3 patterns x 4 selectivities)", flat.size() == 14, "rows " + flat.size());
        check("E flat: violations 0 and exceptions 0 in every row", allZero(flat, "violations") && allZero(flat, "exceptions"), "");
        boolean rec = true, calls = true;
        for (final Map<String, String> r : flat) {
            rec &= num(r, "recall10") >= 0.999;
            if (!r.get("pattern").equals("none")) calls &= Math.abs(num(r, "calls_p50_frac") - 1.0) < 0.01;
        }
        check("E flat: recall at least 0.999 in every row (exact scan)", rec, "");
        check("E flat: one predicate call per row per query (calls_p50_frac 1.0)", calls, "");
        boolean small = false;
        for (final Map<String, String> r : flat) small |= r.get("pattern").equals("random") && num(r, "sel") == 0.001 && num(r, "allowed") == 3.0;
        check("E flat: the random 0.001 cell has 3 allowed ids at n = 3000", small, "");
        final String[][] arms = {{"graph", ""}, {"tier", TD3}};
        for (final String[] arm : arms) {
            final List<Map<String, String>> rs = runBench(arm[0], arm[1], "efSearch", "50:100", "200");
            final String t = "E " + arm[0];
            check(t + ": 36 rows (ef 50 and 100: 14 cells each, ef 200: 2 baselines and 6 cells at selectivity <= 0.01)", rs.size() == 36, "rows " + rs.size());
            check(t + ": violations 0 and exceptions 0 in every row", allZero(rs, "violations") && allZero(rs, "exceptions"), "");
            boolean base = false, wb = true, fa = true;
            for (final Map<String, String> r : rs) {
                if (r.get("pattern").equals("none") && num(r, "sweep_val") == 100.0) base |= num(r, "recall10") >= 0.9;
                if (!r.get("pattern").equals("none")) {
                    wb &= num(r, "walk_bound") > 0;
                    fa &= !Double.isNaN(num(r, "fallback_any_share"));
                }
            }
            check(t + ": the unfiltered baseline at ef 100 has recall at least 0.9", base, "");
            check(t + ": walk_bound is positive in every filtered row", wb, "");
            check(t + ": fallback_any_share is a number in every filtered row", fa, "");
            if (arm[0].equals("tier")) check(t + ": the rows record 3 segments", num(rs.get(0), "tier_segments") == 3.0, "tier_segments " + rs.get(0).get("tier_segments"));
        }
    }

    // ---------------------------------------------------------------- main

    interface Part { void run() throws Exception; }

    static void part(String name, Part p) {
        System.out.println("=== part " + name + " ===");
        try { p.run(); } catch (Throwable e) { e.printStackTrace(System.out); check("part " + name + " completed without an exception", false, e.toString()); }
    }

    public static void main(String[] argv) {
        part("A", FilterTest::partA);
        part("B", FilterTest::partB);
        part("C", FilterTest::partC);
        part("D", FilterTest::partD);
        part("E", FilterTest::partE);
        System.out.println("FilterTest: checks=" + checks + " failures=" + failures + " (at least " + MIN_CHECKS + " checks expected)");
        if (failures > 0 || checks < MIN_CHECKS) System.exit(1);
    }
}
