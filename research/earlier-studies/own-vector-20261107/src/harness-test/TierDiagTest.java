package com.humemai.vec.harness;

import com.humemai.vec.Hit;
import com.humemai.vec.Metric;
import com.humemai.vec.TieredIndex;

import java.util.Arrays;
import java.util.HashMap;
import java.util.HashSet;
import java.util.LinkedHashMap;
import java.util.Map;
import java.util.Set;
import java.util.SplittableRandom;

/**
 * TierDiagTest (queue line ownvec-tier-diag-test, script harness/test-tier-diag.sh; README, "Tier diagnosis rules T6 to T8"): the statistics accessor and the diagnostic knobs of the
 * tier shim, on random data (24 dimensions, L2, 3000 vectors), no dataset files.
 *  A  TieredIndex directly: segment sizes and counters after three sealNow() calls, the top-10 sets before and after mergeNow() (at least 98 percent of 200 queries must have equal
 *     sets; ef 500 makes both sides near exact), the counters after the merge, the exact tail after 500 more adds.
 *  B  TierShims.tier with sealEvery (3 segments of 1000), noFinalSeal (one segment of 2500 and a tail of 500), mergeAll (one segment of 3000), the natural build (at most maxSegments
 *     segments, all rows sealed), statsFields as row columns through Bench.cat and Json, and no columns for a graph index.
 * Prints PASS or FAIL per check and a last line with the counts; exit code 1 on any failure or on fewer checks than expected.
 */
public final class TierDiagTest {
    static final int MIN_CHECKS = 23;
    static final int DIM = 24;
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

    static Set<Long> ids(Hit[] h) {
        final Set<Long> s = new HashSet<>();
        for (final Hit x : h) s.add(x.id());
        return s;
    }

    /** exact top-10 ids among ids 0 until n by squared L2 distance */
    static Set<Long> exact(float[] q, int n) {
        final long[] best = new long[10];
        final double[] bd = new double[10];
        Arrays.fill(bd, Double.MAX_VALUE);
        for (int id = 0; id < n; id++) {
            final float[] v = vec(id);
            double d = 0;
            for (int j = 0; j < DIM; j++) { final double x = q[j] - v[j]; d += x * x; }
            int w = -1;
            for (int j = 0; j < 10; j++) if (d < bd[j] && (w < 0 || bd[j] > bd[w])) w = j;
            if (w >= 0) { bd[w] = d; best[w] = id; }
        }
        final Set<Long> s = new HashSet<>();
        for (final long b : best) s.add(b);
        return s;
    }

    static double overlap(Set<Long> got, Set<Long> want) {
        int h = 0;
        for (final Long x : want) if (got.contains(x)) h++;
        return h / (double) want.size();
    }

    static Map<String, Object> cols(Object[] kv) {
        final Map<String, Object> m = new LinkedHashMap<>();
        for (int i = 0; i + 1 < kv.length; i += 2) m.put((String) kv[i], kv[i + 1]);
        return m;
    }

    static String col(Map<String, Object> m, String k) { return String.valueOf(m.get(k)); }

    static Map<String, String> params(String... kv) {
        final Map<String, String> p = new HashMap<>();
        for (int i = 0; i + 1 < kv.length; i += 2) p.put(kv[i], kv[i + 1]);
        return p;
    }

    static int sumOf(String sizes) {
        int s = 0;
        if (sizes.isEmpty()) return 0;
        for (final String x : sizes.split(";")) s += Integer.parseInt(x);
        return s;
    }

    // ------------------------------------------------------------------------------------------------------------------

    static void directTests() {
        final TieredIndex.Config cfg = TieredIndex.Config.defaults().withTail(1_000_000_000, 1000).withMaxSegments(1_000_000).withMergeRate(0).withBuildThreads(2);
        final TieredIndex ix = new TieredIndex(DIM, Metric.L2, cfg);
        try {
            for (int id = 0; id < 3000; id++) {
                ix.add(id, vec(id));
                if (id == 999 || id == 1999 || id == 2999) ix.sealNow();
            }
            TieredIndex.Stats s = ix.stats();
            check("A1 three segments", s.segments() == 3 && ix.segmentCount() == 3, "segments=" + s.segments());
            check("A2 sizes 1000 1000 1000 (stats and accessor agree)", Arrays.equals(s.segmentSizes(), new int[] {1000, 1000, 1000}) && Arrays.equals(ix.segmentSizes(), s.segmentSizes()), Arrays.toString(s.segmentSizes()));
            check("A3 seals 3, merges 0, tail 0", s.seals() == 3 && s.merges() == 0 && s.tailSize() == 0, "seals=" + s.seals() + " merges=" + s.merges() + " tail=" + s.tailSize());
            check("A4 size 3000, no worker failure", ix.size() == 3000 && s.failures() == 0, "size=" + ix.size() + " failures=" + s.failures());

            final int nq = 200;
            final Set<Long>[] before = newSets(nq);
            double recBefore = 0;
            for (int i = 0; i < nq; i++) {
                final float[] q = vec(100_000L + i);
                before[i] = ids(ix.search(q, 10, null, 500));
                recBefore += overlap(before[i], exact(q, 3000));
            }
            ix.mergeNow();
            ix.awaitIdle(120_000);
            int same = 0;
            double recAfter = 0;
            for (int i = 0; i < nq; i++) {
                final float[] q = vec(100_000L + i);
                final Set<Long> after = ids(ix.search(q, 10, null, 500));
                if (after.equals(before[i])) same++;
                recAfter += overlap(after, exact(q, 3000));
            }
            check("A5 top-10 sets equal before and after mergeNow for at least 98 percent of queries", same >= (int) Math.ceil(0.98 * nq), "equal=" + same + " of " + nq);
            check("A6 mean recall before the merge at least 0.95", recBefore / nq >= 0.95, "recall=" + recBefore / nq);
            check("A7 mean recall after the merge at least 0.95", recAfter / nq >= 0.95, "recall=" + recAfter / nq);
            s = ix.stats();
            check("A8 one segment of 3000 after mergeNow", s.segments() == 1 && Arrays.equals(s.segmentSizes(), new int[] {3000}), Arrays.toString(s.segmentSizes()));
            check("A9 merges 1, mergedVectors 3000, sealedVectors 3000", s.merges() == 1 && s.mergedVectors() == 3000 && s.sealedVectors() == 3000, "merges=" + s.merges() + " merged=" + s.mergedVectors() + " sealed=" + s.sealedVectors());
            check("A10 size 3000, floor empty, no failure", ix.size() == 3000 && s.floorEntries() == 0 && s.failures() == 0, "size=" + ix.size() + " floor=" + s.floorEntries() + " failures=" + s.failures());

            for (int id = 3000; id < 3500; id++) ix.add(id, vec(id));
            s = ix.stats();
            check("A11 500 more adds stay in the tail, one segment of 3000", s.tailSize() == 500 && s.segments() == 1 && Arrays.equals(s.segmentSizes(), new int[] {3000}), "tail=" + s.tailSize() + " sizes=" + Arrays.toString(s.segmentSizes()));
            final Hit[] h = ix.search(vec(3250), 1, null);
            check("A12 a tail vector is found as its own nearest neighbour", h.length == 1 && h[0].id() == 3250, h.length == 0 ? "no hit" : "id=" + h[0].id());
        } finally {
            ix.close();
        }
    }

    @SuppressWarnings("unchecked")
    static Set<Long>[] newSets(int n) { return (Set<Long>[]) new Set[n]; }

    static TierShims.Wrap mk(String... kv) throws Exception { return (TierShims.Wrap) TierShims.tier(DIM, Metric.L2, params(kv)); }

    static boolean findsSelf(TierShims.Wrap w, long... ids) {
        for (final long id : ids) {
            final Hit[] h = w.search(vec(id), 1, null);
            if (h.length != 1 || h[0].id() != id) return false;
        }
        return true;
    }

    static void shimTests() throws Exception {
        final String[] diag = {"smallLimit", "100", "buildThreads", "2", "mergeRatePerSec", "0", "tailLimit", "1000000000", "tailAgeMs", "0", "maxSegments", "1000000"};
        // B1: sealEvery
        TierShims.Wrap w = mk(cat(diag, "sealEvery", "1000"));
        for (int id = 0; id < 3000; id++) w.add(id, vec(id));
        w.build();
        Map<String, Object> m = cols(TierShims.statsFields(w));
        check("B1a sealEvery=1000: three segments of 1000", col(m, "tier_segments").equals("3") && col(m, "tier_segmentSizes").equals("1000;1000;1000"), col(m, "tier_segments") + " " + col(m, "tier_segmentSizes"));
        check("B1b sealEvery=1000: seals 3, tail 0, no failure", col(m, "tier_seals").equals("3") && col(m, "tier_tailSize").equals("0") && col(m, "tier_failures").equals("0"), col(m, "tier_seals") + " " + col(m, "tier_tailSize") + " " + col(m, "tier_failures"));
        check("B1c sealEvery=1000: five vectors are their own nearest neighbour", findsSelf(w, 0, 999, 1234, 2500, 2999), "a self search missed");
        final Map<String, String> row = Json.parse(Json.row(Bench.cat(new Object[] {"cmd", "t", "n", 3000}, TierShims.statsFields(w))));
        check("B1d the columns reach a jsonl row through Bench.cat and Json", "3".equals(row.get("tier_segments")) && "1000;1000;1000".equals(row.get("tier_segmentSizes")) && "t".equals(row.get("cmd")), String.valueOf(row));
        w.close();
        // B2: noFinalSeal
        w = mk(cat(diag, "sealEvery", "2500", "noFinalSeal", "true"));
        for (int id = 0; id < 3000; id++) w.add(id, vec(id));
        w.build();
        m = cols(TierShims.statsFields(w));
        check("B2a noFinalSeal: one segment of 2500 and a tail of 500", col(m, "tier_segments").equals("1") && col(m, "tier_segmentSizes").equals("2500") && col(m, "tier_tailSize").equals("500"), col(m, "tier_segments") + " " + col(m, "tier_segmentSizes") + " " + col(m, "tier_tailSize"));
        check("B2b noFinalSeal: a tail vector and a sealed vector are found", findsSelf(w, 2999, 2750, 100), "a self search missed");
        w.close();
        // B3: mergeAll
        w = mk(cat(diag, "sealEvery", "1000", "mergeAll", "true"));
        for (int id = 0; id < 3000; id++) w.add(id, vec(id));
        w.build();
        m = cols(TierShims.statsFields(w));
        check("B3a mergeAll: one segment of 3000, one merge", col(m, "tier_segments").equals("1") && col(m, "tier_segmentSizes").equals("3000") && col(m, "tier_merges").equals("1"), col(m, "tier_segments") + " " + col(m, "tier_segmentSizes") + " " + col(m, "tier_merges"));
        check("B3b mergeAll: vectors are found", findsSelf(w, 0, 1500, 2999), "a self search missed");
        w.close();
        // B4: the natural build (no diagnostic knob): all rows sealed, at most maxSegments (default 8) segments
        w = mk("smallLimit", "100", "buildThreads", "2", "mergeRatePerSec", "0", "tailLimit", "500");
        for (int id = 0; id < 3000; id++) w.add(id, vec(id));
        w.build();
        m = cols(TierShims.statsFields(w));
        final int segs = Integer.parseInt(col(m, "tier_segments"));
        check("B4a natural build: 1 to 8 segments holding 3000 rows, tail 0", segs >= 1 && segs <= 8 && sumOf(col(m, "tier_segmentSizes")) == 3000 && col(m, "tier_tailSize").equals("0"), segs + " " + col(m, "tier_segmentSizes") + " " + col(m, "tier_tailSize"));
        check("B4b natural build: no worker failure", col(m, "tier_failures").equals("0"), col(m, "tier_failures"));
        w.close();
        // B5: no columns for a graph index
        final VecIndexHolder g = new VecIndexHolder();
        check("B5 a graph index has no tier columns", TierShims.statsFields(g.graph()).length == 0, "columns present");
    }

    /** builds a small graph index through the shim (its Wrap has no TieredIndex inside) */
    static final class VecIndexHolder {
        Object graph() throws Exception {
            final Object w = TierShims.graph(DIM, Metric.L2, new HashMap<>());
            ((TierShims.Wrap) w).add(1, vec(1));
            return w;
        }
    }

    static String[] cat(String[] a, String... b) {
        final String[] r = Arrays.copyOf(a, a.length + b.length);
        System.arraycopy(b, 0, r, a.length, b.length);
        return r;
    }

    public static void main(String[] args) {
        try { directTests(); } catch (Throwable t) { failures++; System.out.println("FAIL directTests threw " + t); t.printStackTrace(System.out); }
        try { shimTests(); } catch (Throwable t) { failures++; System.out.println("FAIL shimTests threw " + t); t.printStackTrace(System.out); }
        System.out.println("TierDiagTest: " + checks + " checks, " + failures + " failures (expected at least " + MIN_CHECKS + " checks)");
        if (failures > 0 || checks < MIN_CHECKS) System.exit(1);
    }
}
