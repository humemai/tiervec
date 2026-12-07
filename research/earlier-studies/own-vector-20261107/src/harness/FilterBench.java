package com.humemai.vec.harness;

import com.humemai.vec.Hit;
import com.humemai.vec.Metric;
import com.humemai.vec.VecIndex;

import java.io.BufferedInputStream;
import java.io.DataInputStream;
import java.io.DataOutputStream;
import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.StandardCopyOption;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.Random;
import java.util.concurrent.ForkJoinPool;
import java.util.concurrent.atomic.AtomicLong;
import java.util.function.IntFunction;
import java.util.function.LongPredicate;
import java.util.stream.IntStream;

/**
 * FilterBench (fix9, README "Filter pushdown rules: T26 to T29"): the search with an allowed-id predicate, one build per process, every index through VecIndex.search(q, k, allow).
 * Run by src/harness/run-filter.sh (suite group filter); options as --key value, the Bench options for the build phase (dataset, n, nq, mmap, index, ctor) plus
 *   --skey efSearch|nprobe|none   the search-time setter swept (none: no sweep, one cell per allow set; flat)
 *   --efs a:b:c                   sweep values run for every cell (for none: 0)         --efLow x:y   sweep values run only for the baselines and the cells with selectivity <= --lowSel (default 0.011)
 *   --sels 0.5:0.1:0.01:0.001     selectivities (fraction of the n live ids that the predicate allows)      --patterns random:range:clustered
 *   --passes 3                    timed passes per cell (after one untimed warm pass); a cell whose warm pass took more than --warmBudgetS (default 8) seconds is timed over ONE pass (passes_used says which)
 *   --countQueries 200            queries of the untimed counting pass (the predicate counts its own calls per query: the path signal)
 *   --scanBelow x                 (T58 and T59, tiervec PR #57, off by default) filterScanBelow(x) on the graph, the sealed graph or the tier (graph and tier arms only), written through the index's own setter and read
 *                                 back; then walk_bound grows by min(256, rows) per graph or segment (FilterPlan's 256 sampled predicate calls come before the walk), and every filtered row gets scan_below (the value read
 *                                 back), scan_first_bound (calls of a query whose every segment took the scan-first plan: rows + min(256, rows) per segment plus the tail rows) and walk_then_scan_any_share (share of counted
 *                                 queries above it: a walk ran before a scan). Without --scanBelow (or 0) nothing changes: the same rows and columns as fix9.
 * Cells: pattern none (allow == null, the unfiltered baseline against the plain ground truth), pattern all (allow-all predicate: the cost of the predicate itself), then every pattern x selectivity.
 * Allow patterns (all seeded from Datasets.SEED, the same set in every process): random = the first m ids of a seeded permutation (nested over m); range = one contiguous id range of m ids at a seeded start
 * (a time window: ids are insertion order); clustered = the m ids nearest to one seeded centroid, a base row (the adversarial case for a graph walk: the query is mostly far from the allowed region).
 * Ground truth: the exact top 10 over the allowed set only (brute force, cached per dataset, n, nq, pattern and m under GT_DIR/filter, header checked against a hash of the allow bits).
 * A row (results/filter.jsonl) has recall10 against that truth, p50 and p99 of the timed passes, violations (returned ids outside the allowed set, in the first timed pass), duplicates, short_queries
 * (fewer than min(10, allowed) hits), exceptions, and the path signal: calls_p50_frac and calls_p90_frac (predicate calls per query over n, counting pass) and, for graph and tier, walk_bound and
 * fallback_any_share (the share of counted queries whose call count exceeds the bound of a walk that never fell back: sum over segments of max(50 ef, rows / 20) + 70, plus the tail rows; the source of the bound is the
 * visit budget in GraphIndex.search and SealedGraph.search; a share above 0 means at least one segment ran its exact scan, the count of segments is not recoverable from the call count).
 */
public final class FilterBench {
    static final int K = 10;
    static final long SEED = Datasets.SEED;
    static final String[] PATTERNS = {"random", "range", "clustered"};
    static final Path GT_DIR = GroundTruth.GT_DIR.resolve("filter");
    static final int GT_VERSION = 1;
    static final int MAGIC = 0x46543031; // FT01

    private FilterBench() {}

    public static void main(String[] argv) throws Exception {
        final Map<String, String> a = new HashMap<>();
        for (int i = 0; i + 1 < argv.length; i += 2) a.put(argv[i].replaceFirst("^--", ""), argv[i + 1]);
        run(a);
    }

    // ------------------------------------------------------------------ helpers

    static int[] ints(String s) {
        if (s == null || s.isBlank()) return new int[0];
        final String[] p = s.split(":");
        final int[] r = new int[p.length];
        for (int i = 0; i < p.length; i++) r[i] = Integer.parseInt(p[i].trim());
        return r;
    }

    static double[] doubles(String s) {
        final String[] p = s.split(":");
        final double[] r = new double[p.length];
        for (int i = 0; i < p.length; i++) r[i] = Double.parseDouble(p[i].trim());
        return r;
    }

    static boolean has(int[] x, int v) {
        for (final int y : x) if (y == v) return true;
        return false;
    }

    static boolean inSet(long[] bits, int n, long id) {
        if (id < 0 || id >= n) return false;
        final int i = (int) id;
        return (bits[i >>> 6] >>> (i & 63) & 1L) != 0L;
    }

    static int count(long[] bits) {
        int c = 0;
        for (final long w : bits) c += Long.bitCount(w);
        return c;
    }

    static void setBit(long[] bits, int i) { bits[i >>> 6] |= 1L << (i & 63); }

    /** the allowed ids as a bit set over 0..n-1; pattern all, random, range or clustered; m ids (m == n for all); deterministic in (pattern, n, m, rows, metric, seed) */
    static long[] allowBits(String pattern, int n, int m, IntFunction<float[]> row, Metric metric, long seed) {
        if (m < 1 || m > n) throw new IllegalArgumentException("m " + m + " of n " + n);
        final long[] bits = new long[(n + 63) >>> 6];
        switch (pattern) {
            case "all":
                if (m != n) throw new IllegalArgumentException("pattern all needs m == n");
                for (int i = 0; i < n; i++) setBit(bits, i);
                break;
            case "random": {
                final int[] perm = new int[n];
                for (int i = 0; i < n; i++) perm[i] = i;
                final Random r = new Random(seed + 101);
                for (int i = 0; i < m; i++) {
                    final int j = i + r.nextInt(n - i);
                    final int t = perm[i];
                    perm[i] = perm[j];
                    perm[j] = t;
                    setBit(bits, perm[i]);
                }
                break;
            }
            case "range": {
                final int start = new Random(seed + 202 + m).nextInt(n - m + 1);
                for (int i = start; i < start + m; i++) setBit(bits, i);
                break;
            }
            case "clustered": {
                final int c = new Random(seed + 303).nextInt(n);
                final float[] cv = row.apply(c);
                final long[] keys = new long[n];
                for (int i = 0; i < n; i++) {
                    int fb = Float.floatToIntBits(Vec.score(metric, cv, row.apply(i)));
                    fb ^= (fb >> 31) & 0x7fffffff; // ascending as float
                    keys[i] = ((long) fb << 32) | (long) (0x7fffffff - i); // ties: the lower id sorts later, so it is taken first
                }
                Arrays.sort(keys);
                for (int j = n - m; j < n; j++) setBit(bits, 0x7fffffff - (int) (keys[j] & 0xffffffffL));
                break;
            }
            default:
                throw new IllegalArgumentException("unknown pattern " + pattern);
        }
        return bits;
    }

    /** exact top K over the allowed ids only, per query, best first (the same scoring as GroundTruth.compute) */
    static int[][] truth(IntFunction<float[]> row, Metric metric, float[][] qs, long[] bits, int n, int threads) {
        final int m = count(bits);
        final int[] ids = new int[m];
        int w = 0;
        for (int i = 0; i < n; i++) if (inSet(bits, n, i)) ids[w++] = i;
        final float[] inv = new float[m];
        if (metric == Metric.COSINE) for (int j = 0; j < m; j++) { final float nr = Vec.norm(row.apply(ids[j])); inv[j] = nr == 0f ? 0f : 1f / nr; }
        final int nq = qs.length;
        final int[][] g = new int[nq][];
        final ForkJoinPool pool = new ForkJoinPool(Math.max(1, threads));
        try {
            pool.submit(() -> IntStream.range(0, nq).parallel().forEach(qi -> {
                final float[] q = qs[qi];
                final float qn = metric == Metric.COSINE ? Vec.norm(q) : 1f;
                final float qinv = qn == 0f ? 0f : 1f / qn;
                final TopK top = new TopK(K);
                for (int j = 0; j < m; j++) {
                    final float[] v = row.apply(ids[j]);
                    final float s;
                    switch (metric) {
                        case L2: s = -Vec.l2sq(q, v); break;
                        case DOT: s = Vec.dot(q, v); break;
                        default: s = Vec.dot(q, v) * inv[j] * qinv;
                    }
                    top.offer(ids[j], s);
                }
                final Hit[] h = top.drain();
                final int[] r = new int[h.length];
                for (int j = 0; j < h.length; j++) r[j] = (int) h[j].id();
                g[qi] = r;
            })).join();
        } finally { pool.shutdown(); }
        return g;
    }

    /** truth() through a cache file per (dataset, n, nq, metric, pattern, m): header FT01, nq, width, hash of the allow bits; a mismatch recomputes and rewrites */
    static int[][] truthCached(Datasets ds, int n, String pattern, int m, long[] bits, int threads) throws IOException {
        final int nq = ds.queries.length, width = Math.min(K, m), fp = Arrays.hashCode(bits);
        final Path f = GT_DIR.resolve(String.format("filter-v%d-%s-n%d-nq%d-%s-%s-m%d.gt", GT_VERSION, ds.name, n, nq, ds.metric.name().toLowerCase(), pattern, m));
        if (Files.exists(f)) {
            try (DataInputStream in = new DataInputStream(new BufferedInputStream(Files.newInputStream(f), 1 << 20))) {
                if (in.readInt() == MAGIC && in.readInt() == nq && in.readInt() == width && in.readInt() == fp) {
                    final int[][] g = new int[nq][width];
                    for (int q = 0; q < nq; q++) for (int j = 0; j < width; j++) g[q][j] = in.readInt();
                    return g;
                }
            } catch (IOException e) {
                System.err.println("WARN filter ground truth cache unreadable, recomputing: " + f + " " + e);
            }
        }
        final int[][] g = truth(ds::row, ds.metric, ds.queries, bits, n, threads);
        Files.createDirectories(GT_DIR);
        final Path tmp = GT_DIR.resolve(f.getFileName() + ".tmp" + ProcessHandle.current().pid());
        try (DataOutputStream out = new DataOutputStream(new java.io.BufferedOutputStream(Files.newOutputStream(tmp), 1 << 20))) {
            out.writeInt(MAGIC); out.writeInt(nq); out.writeInt(width); out.writeInt(fp);
            for (final int[] r : g) for (int j = 0; j < width; j++) out.writeInt(r[j]);
        }
        Files.move(tmp, f, StandardCopyOption.ATOMIC_MOVE);
        return g;
    }

    /** mean over queries of |returned ids intersect truth ids| / |truth ids| (truth has min(K, allowed) ids) */
    static double recall(int[][] gt, long[][] ret) {
        long hit = 0, tot = 0;
        for (int q = 0; q < gt.length; q++) {
            tot += gt[q].length;
            for (final long id : ret[q]) for (final int t : gt[q]) if (t == id) { hit++; break; }
        }
        return tot == 0 ? 1.0 : hit / (double) tot;
    }

    static Object stat(Object[] f, String key) {
        for (int i = 0; i + 1 < f.length; i += 2) if (key.equals(f[i])) return f[i + 1];
        return null;
    }

    /** the call count above which a walk that never fell back is impossible (see the class comment); -1 for an index that is not a graph or a tier */
    static long walkBound(Bench.Built b, int ef) { return walkBound(b, ef, false); }

    /** sample true (--scanBelow above 0): plus min(256, rows) per graph or segment for the predicate calls of the estimate, which run before the walk */
    static long walkBound(Bench.Built b, int ef, boolean sample) {
        if (!b.index.equals("graph") && !b.index.equals("tier")) return -1L;
        final int e = Math.max(ef > 0 ? ef : 100, K); // ef 0 = the index default (graph efSearch 100)
        long sum = 0L;
        if (b.index.equals("graph")) {
            sum += Math.max(50L * e, b.n / 20L) + 70L + (sample ? Math.min(256L, b.n) : 0L);
        } else {
            final Object[] st = TierShims.statsFields(b.idx);
            final Object sizes = stat(st, "tier_segmentSizes"), tail = stat(st, "tier_tailSize");
            if (sizes == null) return -1L;
            for (final String p : String.valueOf(sizes).split(";")) {
                if (p.isBlank()) continue;
                final long rows = Long.parseLong(p.trim());
                sum += Math.max(50L * e, rows / 20L) + 70L + (sample ? Math.min(256L, rows) : 0L);
            }
            if (tail instanceof Number) sum += ((Number) tail).longValue();
        }
        return sum;
    }

    /** calls of a query whose every segment (or the graph) took the scan-first plan: rows + min(256, rows) each, plus the tail rows; -1 for an index that is not a graph or a tier */
    static long scanFirstBound(Bench.Built b) {
        if (b.index.equals("graph")) return b.n + Math.min(256L, b.n);
        if (!b.index.equals("tier")) return -1L;
        final Object[] st = TierShims.statsFields(b.idx);
        final Object sizes = stat(st, "tier_segmentSizes"), tail = stat(st, "tier_tailSize");
        if (sizes == null) return -1L;
        long sum = 0L;
        for (final String p : String.valueOf(sizes).split(";")) {
            if (p.isBlank()) continue;
            final long rows = Long.parseLong(p.trim());
            sum += rows + Math.min(256L, rows);
        }
        if (tail instanceof Number) sum += ((Number) tail).longValue();
        return sum;
    }

    /** --scanBelow x: filterScanBelow(x) on the index inside the Wrap (the live graph, the sealed graph or the tier), read back; 0 calls nothing (the index's own default, off) */
    static double applyScanBelow(Bench.Built b, double x) throws Exception {
        if (!(x >= 0 && x <= 1)) throw new IllegalArgumentException("--scanBelow must be in [0, 1], got " + x);
        if (x == 0) return 0.0;
        if (!b.index.equals("graph") && !b.index.equals("tier")) throw new IllegalArgumentException("--scanBelow applies to the graph and tier arms only, not " + b.index);
        final Object inner = b.idx instanceof TierShims.Wrap ? ((TierShims.Wrap) b.idx).inner() : b.idx;
        if (!Registry.setParam(inner, "filterScanBelow", Double.toString(x))) throw new IllegalStateException("no filterScanBelow setter on " + inner.getClass().getName() + " (a build without tiervec PR #57?)");
        final double got = ((Number) inner.getClass().getMethod("filterScanBelow").invoke(inner)).doubleValue();
        if (got != x) throw new IllegalStateException("filterScanBelow read back " + got + ", written " + x);
        System.err.println("INFO filterScanBelow " + got + " in force on " + inner.getClass().getName());
        return got;
    }

    // ------------------------------------------------------------------ one cell

    static final class Spec {
        final String pattern; final double sel; final int m; final long[] bits; final int[][] gt;
        Spec(String pattern, double sel, int m, long[] bits, int[][] gt) { this.pattern = pattern; this.sel = sel; this.m = m; this.bits = bits; this.gt = gt; }
    }

    static final class Cell {
        double recall, p50, p99, mean, warmS;
        double callsP50 = Double.NaN, callsP90 = Double.NaN, fallbackShare = Double.NaN, beyondScanFirst = Double.NaN;
        int passesUsed;
        long viol, dup, shortQ, exc;
        String firstExc = "";
    }

    /** bits == null: unfiltered (allow == null). One untimed warm pass, then 1 to passes timed passes (recall and the checks from the first), then the untimed counting pass on the first countQ queries */
    static Cell measure(VecIndex idx, float[][] qs, int[][] gt, long[] bits, int n, int m, int passes, double warmBudgetS, int countQ, long walkBound) {
        return measure(idx, qs, gt, bits, n, m, passes, warmBudgetS, countQ, walkBound, -1L);
    }

    /** scanFirstBound above 0 (--scanBelow runs): also the share of counted queries whose call count exceeds it */
    static Cell measure(VecIndex idx, float[][] qs, int[][] gt, long[] bits, int n, int m, int passes, double warmBudgetS, int countQ, long walkBound, long scanFirstBound) {
        final int nq = qs.length;
        final boolean filtered = bits != null;
        final LongPredicate pure = filtered ? id -> inSet(bits, n, id) : null;
        final Cell c = new Cell();
        final long w0 = System.nanoTime();
        for (int q = 0; q < nq; q++) {
            try { idx.search(qs[q], K, pure); } catch (RuntimeException e) { /* counted in the timed pass */ }
        }
        c.warmS = (System.nanoTime() - w0) / 1e9;
        final int use = c.warmS > warmBudgetS ? 1 : Math.max(1, passes);
        c.passesUsed = use;
        final long[] lat = new long[use * nq];
        final long[][] ret = new long[nq][];
        for (int p = 0; p < use; p++) {
            for (int q = 0; q < nq; q++) {
                Hit[] h;
                final long t = System.nanoTime();
                try {
                    h = idx.search(qs[q], K, pure);
                } catch (RuntimeException e) {
                    h = new Hit[0];
                    c.exc++;
                    if (c.firstExc.isEmpty()) c.firstExc = e.toString().replace('\n', ' ').replace('\r', ' ');
                }
                lat[p * nq + q] = System.nanoTime() - t;
                if (p == 0) {
                    ret[q] = new long[h.length];
                    for (int j = 0; j < h.length; j++) ret[q][j] = h[j].id();
                }
            }
        }
        final int want = Math.min(K, m);
        for (int q = 0; q < nq; q++) {
            final long[] r = ret[q];
            if (r.length < want) c.shortQ++;
            for (int i = 0; i < r.length; i++) {
                if (filtered ? !inSet(bits, n, r[i]) : (r[i] < 0 || r[i] >= n)) c.viol++;
                for (int j = 0; j < i; j++) if (r[j] == r[i]) { c.dup++; break; }
            }
        }
        Arrays.sort(lat);
        c.p50 = Bench.pct(lat, 0.5);
        c.p99 = Bench.pct(lat, 0.99);
        c.mean = Arrays.stream(lat).average().orElse(0) / 1e3;
        c.recall = recall(gt, ret);
        if (filtered) {
            final int cq = Math.max(1, Math.min(countQ, nq));
            final long[] calls = new long[cq];
            for (int q = 0; q < cq; q++) {
                final AtomicLong cnt = new AtomicLong();
                final LongPredicate counting = id -> { cnt.incrementAndGet(); return inSet(bits, n, id); };
                try { idx.search(qs[q], K, counting); } catch (RuntimeException e) { cnt.set(-1L); }
                calls[q] = cnt.get();
            }
            if (walkBound > 0) {
                int f = 0;
                for (final long x : calls) if (x > walkBound) f++;
                c.fallbackShare = f / (double) cq;
            }
            if (scanFirstBound > 0) {
                int g = 0;
                for (final long x : calls) if (x > scanFirstBound) g++;
                c.beyondScanFirst = g / (double) cq;
            }
            Arrays.sort(calls);
            c.callsP50 = calls[(cq - 1) / 2] / (double) n;
            c.callsP90 = calls[Math.min(cq - 1, (int) Math.ceil(0.9 * cq) - 1)] / (double) n;
        }
        return c;
    }

    // ------------------------------------------------------------------ the run

    static void run(Map<String, String> a) throws Exception {
        final Bench.Built b = Bench.buildPhase(a);
        final int n = b.n, nq = b.ds.queries.length;
        final String skey = a.getOrDefault("skey", "none");
        final int[] efAll = ints(a.getOrDefault("efs", "0")), efLow = ints(a.get("efLow"));
        final double[] sels = doubles(a.getOrDefault("sels", "0.5:0.1:0.01:0.001"));
        final String[] pats = a.containsKey("patterns") ? a.get("patterns").split(":") : PATTERNS;
        final int passes = Bench.geti(a, "passes", 3), countQ = Bench.geti(a, "countQueries", 200);
        final double warmBudgetS = Double.parseDouble(a.getOrDefault("warmBudgetS", "8"));
        final double lowSel = Double.parseDouble(a.getOrDefault("lowSel", "0.011"));
        final int threads = Bench.threads(a);
        final double scanBelow = Double.parseDouble(a.getOrDefault("scanBelow", "0"));
        if (efAll.length == 0) throw new IllegalArgumentException("--efs needs at least one value (0 for no sweep)");
        final int[][] gtAll = GroundTruth.get(b.ds, n, threads);
        final int[][] gtFull = new int[nq][];
        for (int q = 0; q < nq; q++) gtFull[q] = Arrays.copyOf(gtAll[q], K);
        final List<Spec> specs = new ArrayList<>();
        specs.add(new Spec("none", 1.0, n, null, gtFull));
        specs.add(new Spec("all", 1.0, n, allowBits("all", n, n, b.ds::row, b.ds.metric, SEED), gtFull));
        for (final String pat : pats) {
            for (final double s : sels) {
                final int m = (int) Math.max(1L, Math.round(s * n));
                final long[] bits = allowBits(pat, n, m, b.ds::row, b.ds.metric, SEED);
                if (count(bits) != m) throw new IllegalStateException("allow set " + pat + " m " + m + " has " + count(bits) + " ids");
                final long t0 = System.nanoTime();
                final int[][] g = truthCached(b.ds, n, pat, m, bits, threads);
                System.err.println("INFO truth " + pat + " s=" + s + " m=" + m + " " + (System.nanoTime() - t0) / 1e9 + " s");
                specs.add(new Spec(pat, s, m, bits, g));
            }
        }
        final List<Integer> efs = new ArrayList<>();
        for (final int e : efAll) efs.add(e);
        for (final int e : efLow) if (!efs.contains(e)) efs.add(e);
        if (!skey.equals("none") && !Registry.setParam(b.idx, skey, Integer.toString(efAll[0]))) throw new IllegalStateException("no setter for --skey " + skey + " on " + b.index);
        final double scanInForce = applyScanBelow(b, scanBelow); // before the warm-up: every search of the run sees the same plan
        final long sfb = scanBelow > 0 ? scanFirstBound(b) : -1L;
        for (int p = 0; p < 2; p++) for (int q = 0; q < nq; q++) b.idx.search(b.ds.queries[q], K, null); // JIT warm-up before the first cell
        for (final int ef : efs) {
            if (!skey.equals("none") && ef > 0 && !Registry.setParam(b.idx, skey, Integer.toString(ef))) throw new IllegalStateException("no setter for --skey " + skey + " on " + b.index);
            final long wb = walkBound(b, ef, scanBelow > 0);
            for (final Spec sp : specs) {
                final boolean baseline = sp.pattern.equals("none") || sp.pattern.equals("all");
                if (!(has(efAll, ef) || baseline || sp.sel <= lowSel)) continue;
                final Cell c = measure(b.idx, b.ds.queries, sp.gt, sp.bits, n, sp.m, passes, warmBudgetS, countQ, wb, sfb);
                Object[] fields = Bench.cat(Bench.common("filter", b), "pattern", sp.pattern, "sel", sp.sel, "allowed", sp.m, "sweep_key", skey, "sweep_val", ef,
                    "recall10", c.recall, "p50_us", c.p50, "p99_us", c.p99, "mean_us", c.mean, "nq", nq, "passes", c.passesUsed, "warm_s", c.warmS,
                    "calls_p50_frac", c.callsP50, "calls_p90_frac", c.callsP90, "walk_bound", wb, "fallback_any_share", c.fallbackShare,
                    "violations", c.viol, "duplicates", c.dup, "short_queries", c.shortQ, "exceptions", c.exc, "first_exception", c.firstExc,
                    "count_queries", Math.min(countQ, nq), "build_s", b.addS + b.buildS);
                if (scanBelow > 0) fields = Bench.cat(fields, "scan_below", scanInForce, "scan_first_bound", sfb, "walk_then_scan_any_share", c.beyondScanFirst);
                Bench.emit("filter", a, Json.row(fields));
            }
        }
        b.idx.close();
    }
}
