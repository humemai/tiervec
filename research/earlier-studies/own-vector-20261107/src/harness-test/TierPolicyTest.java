package com.humemai.vec.harness;

import com.humemai.vec.GraphIndex;
import com.humemai.vec.Hit;
import com.humemai.vec.Metric;
import com.humemai.vec.Quant;
import com.humemai.vec.TieredIndex;
import com.humemai.vec.TieredIndexV0;

import java.nio.file.Files;
import java.nio.file.Path;
import java.util.Arrays;
import java.util.HashMap;
import java.util.HashSet;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.SplittableRandom;
import java.util.function.IntSupplier;

/**
 * TierPolicyTest (queue line ownvec-tier-policy-test, script harness/test-tier-policy.sh; README, "Tier policy rules T9 to T12"). Synthetic data (24 dimensions, L2) except part H.
 *  A  Config knobs: defaults (maxSegments 8, mergeFan 4, splitBeam false, tailQuant NONE), the 11-component constructor keeps the old behaviour, every with* method carries splitBeam.
 *  B  the default path equals the old code BIT FOR BIT: TieredIndexV0 is the TieredIndex source of the commit before fix5 (the script extracts it with git show and renames the class), both are driven
 *     through the same adds, four forced seals with the merge policy (maxSegments 2, mergeFan 4, one build thread, so the layout is deterministic), a tail, deletes and replaces; the segment sizes, the
 *     counters and the hits (ids and score bits) of every query must be identical.
 *  C  maxSegments 2 (mergeFan 2) against maxSegments 8: top-10 sets equal for at least 98 percent of 200 queries at ef 200, exactly 2 and 8 segments, and the stats counters (adds, write
 *     amplification, longest seal and merge).
 *  D  splitBeam: one segment is unchanged, four segments differ from the full beam at ef 20 and agree at ef 4000, recall stays high, results sorted without duplicates.
 *  E  the tail kernel: tailKernel=fp32|sq8 maps to tailQuant, bad and conflicting values fail, the SQ8 tail finds its own vectors with recall at least 0.95.
 *  F  TierShims.loopFields and activityProbe: deltas, write amplification, tier_start_* and the flag.
 *  G  Bench.mixed end to end on sift128 n=3000: insertsPerTurn 20 and the default 1, the new columns (the dataset files are needed: a missing file FAILS, never skips).
 * Prints PASS or FAIL per check and a last line with the counts; exit code 1 on any failure or on fewer checks than expected.
 */
public final class TierPolicyTest {
    static final int MIN_CHECKS = 42;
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

    static boolean sameHits(Hit[] a, Hit[] b) {
        if (a.length != b.length) return false;
        for (int i = 0; i < a.length; i++) if (a[i].id() != b[i].id() || Float.floatToIntBits(a[i].score()) != Float.floatToIntBits(b[i].score())) return false;
        return true;
    }

    /** exact top-10 ids among base[0..n) by squared L2 distance */
    static Set<Long> exact(float[][] base, int n, float[] q) {
        final long[] best = new long[10];
        final double[] bd = new double[10];
        Arrays.fill(bd, Double.MAX_VALUE);
        for (int id = 0; id < n; id++) {
            final float[] v = base[id];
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

    static float[][] baseVectors(int n) {
        final float[][] b = new float[n][];
        for (int i = 0; i < n; i++) b[i] = vec(i);
        return b;
    }

    static boolean sortedNoDup(Hit[] h) {
        final Set<Long> seen = new HashSet<>();
        for (int i = 0; i < h.length; i++) {
            if (!seen.add(h[i].id())) return false;
            if (i > 0 && h[i].score() > h[i - 1].score()) return false;
        }
        return h.length <= 10;
    }

    /** no automatic seal (tailLimit huge, no age), unthrottled merges, one build thread (deterministic graphs); the merge policy is the one given */
    static TieredIndex.Config cfgNew(int maxSeg, int fan, boolean split) {
        return new TieredIndex.Config(1_000_000_000, 0L, 100, maxSeg, fan, 0.3, 0, 4, Quant.NONE, GraphIndex.Params.defaults(), 1).withSplitBeam(split);
    }

    static TieredIndexV0.Config cfgOld(int maxSeg) {
        return new TieredIndexV0.Config(1_000_000_000, 0L, 100, maxSeg, 4, 0.3, 0, 4, Quant.NONE, GraphIndex.Params.defaults(), 1);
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

    static int sum(int[] a) {
        int s = 0;
        for (final int x : a) s += x;
        return s;
    }

    // ------------------------------------------------------------------------------------------------------------------

    static void knobTests() {
        final TieredIndex.Config d = TieredIndex.Config.defaults();
        check("A1 defaults: maxSegments 8, mergeFan 4, splitBeam false, tailQuant NONE", d.maxSegments() == 8 && d.mergeFan() == 4 && !d.splitBeam() && d.tailQuant() == Quant.NONE,
            d.maxSegments() + " " + d.mergeFan() + " " + d.splitBeam() + " " + d.tailQuant());
        final TieredIndex.Config old = new TieredIndex.Config(2000, 60_000L, 1000, 8, 4, 0.3, 50_000, 4, Quant.NONE, GraphIndex.Params.defaults(), 2);
        check("A2 the 11-component constructor means splitBeam false", !old.splitBeam() && old.buildThreads() == 2 && old.maxSegments() == 8, String.valueOf(old));
        final TieredIndex.Config s = d.withSplitBeam(true);
        final boolean kept = s.withTail(500, 100).splitBeam() && s.withMaxSegments(2).splitBeam() && s.withTailQuant(Quant.SQ8).splitBeam() && s.withGraph(GraphIndex.Params.defaults()).splitBeam()
            && s.withBuildThreads(3).splitBeam() && s.withMergeRate(0).splitBeam() && s.withMergeFan(2).splitBeam();
        check("A3 every with* method carries splitBeam", kept, "a with* method dropped splitBeam");
        check("A4 withMergeFan and withSplitBeam change only their own component", d.withMergeFan(2).mergeFan() == 2 && d.withMergeFan(2).maxSegments() == 8 && !d.splitBeam() && d.withSplitBeam(true).mergeFan() == 4,
            "withMergeFan or withSplitBeam changed another component");
    }

    static void bitForBit() throws Exception {
        final TieredIndex nw = new TieredIndex(DIM, Metric.L2, cfgNew(2, 4, false));
        final TieredIndexV0 old = new TieredIndexV0(DIM, Metric.L2, cfgOld(2));
        try {
            boolean idle = true;
            for (int round = 0; round < 4; round++) {
                for (int id = round * 1000; id < (round + 1) * 1000; id++) { nw.add(id, vec(id)); old.add(id, vec(id)); }
                nw.sealNow();
                old.sealNow();
                idle &= nw.awaitIdle(120_000);
                idle &= old.awaitIdle(120_000);
            }
            check("B1 both indexes went idle after every forced seal (merges done)", idle, "awaitIdle timed out");
            for (int id = 4000; id < 4300; id++) { nw.add(id, vec(id)); old.add(id, vec(id)); }
            for (int id = 10; id <= 500; id += 10) { nw.delete(id); old.delete(id); }
            for (int id = 1; id <= 20; id++) { nw.add(id, vec(id + 777_777L)); old.add(id, vec(id + 777_777L)); }
            final TieredIndex.Stats sn = nw.stats();
            final TieredIndexV0.Stats so = old.stats();
            check("B2 segment sizes, counters and live size equal the old code", Arrays.equals(sn.segmentSizes(), old.segmentSizes()) && sn.seals() == so.seals() && sn.merges() == so.merges()
                && sn.sealedVectors() == so.sealedVectors() && sn.mergedVectors() == so.mergedVectors() && sn.floorEntries() == so.floorEntries() && sn.live() == so.live() && sn.tailSize() == so.tailSize(),
                Arrays.toString(sn.segmentSizes()) + " vs " + Arrays.toString(old.segmentSizes()) + " merges " + sn.merges() + " vs " + so.merges());
            check("B3 the merge policy ran (at least one merge, at most 2 segments)", sn.merges() >= 1 && sn.segments() <= 2, "merges=" + sn.merges() + " segments=" + sn.segments());
            int equal = 0, total = 0;
            final int[] efs = {50, 500};
            for (final int ef : efs) {
                for (int i = 0; i < 140; i++) {
                    final long qid = i < 100 ? 100_000L + i : i < 120 ? 4000L + (i - 100) : (i - 120) + 777_778L; // random queries, tail vectors, replaced vectors
                    final float[] q = vec(qid);
                    total++;
                    if (sameHits(nw.search(q, 10, null, ef), old.search(q, 10, null, ef))) equal++;
                }
            }
            check("B4 hits (ids and score bits) equal the old code for every query at ef 50 and 500", equal == total, equal + " of " + total + " equal");
            boolean hidden = true;
            for (int id = 30; id <= 500; id += 10) for (final Hit h : nw.search(vec(id), 10, null, 100)) if (h.id() == id) hidden = false;
            check("B5 deleted ids are never returned by the new code", hidden, "a deleted id came back");
            nw.mergeNow();
            old.mergeNow();
            nw.awaitIdle(120_000);
            old.awaitIdle(120_000);
            equal = 0;
            for (int i = 0; i < 100; i++) if (sameHits(nw.search(vec(100_000L + i), 10, null, 100), old.search(vec(100_000L + i), 10, null, 100))) equal++;
            check("B6 after mergeNow the hits still equal the old code", equal == 100 && Arrays.equals(nw.segmentSizes(), old.segmentSizes()), equal + " of 100 equal");
        } finally {
            nw.close();
            old.close();
        }
    }

    static void capTests() {
        final float[][] base = baseVectors(4000);
        final TieredIndex c8 = new TieredIndex(DIM, Metric.L2, cfgNew(8, 4, false));
        final TieredIndex c2 = new TieredIndex(DIM, Metric.L2, cfgNew(2, 2, false));
        try {
            boolean idle = true;
            for (int r = 0; r < 8; r++) {
                for (int id = r * 500; id < (r + 1) * 500; id++) { c8.add(id, base[id]); c2.add(id, base[id]); }
                c8.sealNow();
                c2.sealNow();
                idle &= c8.awaitIdle(120_000);
                idle &= c2.awaitIdle(120_000);
            }
            check("C1 both indexes idle after eight forced seals", idle, "awaitIdle timed out");
            final TieredIndex.Stats s8 = c8.stats(), s2 = c2.stats();
            check("C2 cap 8 keeps 8 segments, no merge; cap 2 (mergeFan 2) ends with exactly 2 segments holding 4000 rows", s8.segments() == 8 && s8.merges() == 0 && s2.segments() == 2 && sum(s2.segmentSizes()) == 4000 && s2.merges() >= 1,
                s8.segments() + " " + s8.merges() + " | " + s2.segments() + " " + Arrays.toString(s2.segmentSizes()) + " merges " + s2.merges());
            check("C3 adds 4000 on both, no failure", s8.adds() == 4000 && s2.adds() == 4000 && s8.failures() == 0 && s2.failures() == 0, s8.adds() + " " + s2.adds() + " " + s8.failures() + " " + s2.failures());
            check("C4 cap 8: mergeWriteAmp 0, totalWriteAmp 1 (each vector sealed once)", s8.mergeWriteAmp() == 0.0 && s8.totalWriteAmp() == 1.0 && s8.sealedVectors() == 4000, s8.mergeWriteAmp() + " " + s8.totalWriteAmp());
            check("C5 cap 2: write amplification equals merged and sealed vectors over adds", Math.abs(s2.mergeWriteAmp() - s2.mergedVectors() / 4000.0) < 1e-12 && Math.abs(s2.totalWriteAmp() - (s2.sealedVectors() + s2.mergedVectors()) / 4000.0) < 1e-12
                && s2.mergedVectors() >= 1000 && s2.totalWriteAmp() > 1.0, s2.mergeWriteAmp() + " " + s2.totalWriteAmp() + " merged " + s2.mergedVectors());
            check("C6 longest seal and merge are within their sums", s2.maxSealMillis() >= 0 && s2.maxSealMillis() <= s2.sealMillis() && s2.maxMergeMillis() >= 0 && s2.maxMergeMillis() <= s2.mergeMillis() && s2.mergeMillis() >= s2.maxMergeMillis(),
                s2.maxSealMillis() + "/" + s2.sealMillis() + " " + s2.maxMergeMillis() + "/" + s2.mergeMillis());
            int same = 0;
            double r2 = 0, r8 = 0;
            final int nq = 200;
            for (int i = 0; i < nq; i++) {
                final float[] q = vec(100_000L + i);
                final Set<Long> x = ids(c2.search(q, 10, null, 200)), y = ids(c8.search(q, 10, null, 200));
                if (x.equals(y)) same++;
                final Set<Long> ex = exact(base, 4000, q);
                r2 += overlap(x, ex);
                r8 += overlap(y, ex);
            }
            check("C7 top-10 sets of cap 2 and cap 8 equal for at least 98 percent of 200 queries", same >= (int) Math.ceil(0.98 * nq), same + " of " + nq + " equal");
            check("C8 mean recall of both at least 0.97 at ef 200", r2 / nq >= 0.97 && r8 / nq >= 0.97, "cap2 " + r2 / nq + " cap8 " + r8 / nq);
        } finally {
            c8.close();
            c2.close();
        }
    }

    static void splitTests() {
        final float[][] base = baseVectors(4000);
        final TieredIndex one = new TieredIndex(DIM, Metric.L2, cfgNew(1_000_000, 4, false));
        final TieredIndex oneSplit = new TieredIndex(DIM, Metric.L2, cfgNew(1_000_000, 4, true));
        final TieredIndex full = new TieredIndex(DIM, Metric.L2, cfgNew(1_000_000, 4, false));
        final TieredIndex split = new TieredIndex(DIM, Metric.L2, cfgNew(1_000_000, 4, true));
        try {
            for (int id = 0; id < 1000; id++) { one.add(id, base[id]); oneSplit.add(id, base[id]); }
            one.sealNow();
            oneSplit.sealNow();
            int eq1 = 0;
            for (int i = 0; i < 100; i++) if (sameHits(one.search(vec(100_000L + i), 10, null, 30), oneSplit.search(vec(100_000L + i), 10, null, 30))) eq1++;
            check("D1 one segment: splitBeam true equals false for every query", eq1 == 100, eq1 + " of 100 equal");
            for (int r = 0; r < 4; r++) {
                for (int id = r * 1000; id < (r + 1) * 1000; id++) { full.add(id, base[id]); split.add(id, base[id]); }
                full.sealNow();
                split.sealNow();
            }
            check("D2 both have 4 segments of 1000 rows", full.segmentCount() == 4 && split.segmentCount() == 4 && Arrays.equals(full.segmentSizes(), new int[] {1000, 1000, 1000, 1000}), Arrays.toString(full.segmentSizes()));
            int differ = 0, equalBig = 0;
            double recSplit = 0, recFull = 0;
            boolean tidy = true;
            for (int i = 0; i < 200; i++) {
                final float[] q = vec(100_000L + i);
                if (!sameHits(full.search(q, 10, null, 20), split.search(q, 10, null, 20))) differ++;
                if (ids(full.search(q, 10, null, 4000)).equals(ids(split.search(q, 10, null, 4000)))) equalBig++;
                if (i < 100) {
                    final Hit[] h = split.search(q, 10, null, 200);
                    tidy &= sortedNoDup(h);
                    final Set<Long> ex = exact(base, 4000, q);
                    recSplit += overlap(ids(h), ex);
                    recFull += overlap(ids(full.search(q, 10, null, 200)), ex);
                }
            }
            check("D3 at ef 20 and 4 segments splitBeam changes the hits of at least one query (the knob does something)", differ >= 1, "differ=" + differ);
            check("D4 at ef 4000 (every segment beam covers its rows) the top-10 sets agree for at least 98 percent of queries", equalBig >= 196, "equal=" + equalBig + " of 200");
            check("D5 split results are sorted, without duplicates, at most k", tidy, "unsorted, duplicate or too many hits");
            check("D6 recall of the split beam at ef 200 at least 0.9 (full beam " + String.format("%.3f", recFull / 100) + ")", recSplit / 100 >= 0.9, "recall=" + recSplit / 100);
        } finally {
            one.close();
            oneSplit.close();
            full.close();
            split.close();
        }
    }

    static void tailTests() throws Exception {
        TierShims.Wrap w = (TierShims.Wrap) TierShims.tier(DIM, Metric.L2, params("smallLimit", "100", "buildThreads", "1", "tailKernel", "sq8"));
        final float[][] base = baseVectors(600);
        try {
            check("E1 tailKernel=sq8 sets tailQuant SQ8", ((TieredIndex) w.inner()).config().tailQuant() == Quant.SQ8, String.valueOf(((TieredIndex) w.inner()).config().tailQuant()));
            for (int id = 0; id < 600; id++) w.add(id, base[id]);
            boolean self = true;
            for (final int id : new int[] {0, 77, 300, 599}) {
                final Hit[] h = w.search(vec(id), 1, null);
                self &= h.length == 1 && h[0].id() == id;
            }
            check("E2 the SQ8 tail finds four of its own vectors as their nearest neighbour (600 rows, rerank pool 50)", self, "a self search missed");
            double rec = 0;
            for (int i = 0; i < 50; i++) rec += overlap(ids(w.search(vec(100_000L + i), 10, null)), exact(base, 600, vec(100_000L + i)));
            check("E3 recall of the SQ8 tail at least 0.95", rec / 50 >= 0.95, "recall=" + rec / 50);
        } finally {
            w.close();
        }
        w = (TierShims.Wrap) TierShims.tier(DIM, Metric.L2, params("tailKernel", "fp32"));
        try {
            check("E4 tailKernel=fp32 sets tailQuant NONE", ((TieredIndex) w.inner()).config().tailQuant() == Quant.NONE, "not NONE");
        } finally {
            w.close();
        }
        boolean badRefused = false, conflictRefused = false;
        try { TierShims.tier(DIM, Metric.L2, params("tailKernel", "int4")); } catch (IllegalStateException e) { badRefused = true; }
        try { TierShims.tier(DIM, Metric.L2, params("tailKernel", "sq8", "tailQuant", "NONE")); } catch (IllegalStateException e) { conflictRefused = true; }
        check("E5 an unknown tailKernel and a conflicting tailQuant are refused", badRefused && conflictRefused, "bad=" + badRefused + " conflict=" + conflictRefused);
        final TierShims.Wrap sp = (TierShims.Wrap) TierShims.tier(DIM, Metric.L2, params("splitBeam", "true", "maxSegments", "3", "mergeFan", "2"));
        try {
            final TieredIndex.Config c = ((TieredIndex) sp.inner()).config();
            check("E6 --ctor keys splitBeam, maxSegments and mergeFan reach the Config", c.splitBeam() && c.maxSegments() == 3 && c.mergeFan() == 2, String.valueOf(c));
        } finally {
            sp.close();
        }
    }

    static void loopTests() throws Exception {
        final TierShims.Wrap w = (TierShims.Wrap) TierShims.tier(DIM, Metric.L2, params("smallLimit", "100", "buildThreads", "1", "mergeRatePerSec", "0", "tailLimit", "200", "tailAgeMs", "0", "maxSegments", "2", "mergeFan", "2"));
        try {
            for (int id = 0; id < 1000; id++) w.add(id, vec(id));
            w.build();
            final Object[] before = TierShims.statsFields(w);
            for (int id = 1000; id < 1600; id++) w.add(id, vec(id));
            check("F1 the tier went idle after the loop adds", ((TieredIndex) w.inner()).awaitIdle(120_000), "awaitIdle timed out");
            final Object[] after = TierShims.statsFields(w);
            final Map<String, Object> lf = cols(TierShims.loopFields(before, after));
            final long merged = ((Number) lf.get("loop_mergedVectors")).longValue(), sealed = ((Number) lf.get("loop_sealedVectors")).longValue();
            check("F2 loop_adds is 600, sealed between 401 and 600, at least one seal and one merge", col(lf, "loop_adds").equals("600") && sealed >= 401 && sealed <= 600 && ((Number) lf.get("loop_seals")).longValue() >= 1 && ((Number) lf.get("loop_merges")).longValue() >= 1,
                lf.toString());
            check("F3 loop write amplification equals the deltas over the adds", Math.abs(((Number) lf.get("loop_mergeWriteAmp")).doubleValue() - merged / 600.0) < 1e-9 && Math.abs(((Number) lf.get("loop_totalWriteAmp")).doubleValue() - (sealed + merged) / 600.0) < 1e-9, lf.toString());
            check("F4 tier_start_segments and tier_start_tailSize come from the first reading", col(lf, "tier_start_segments").equals(col(cols(before), "tier_segments")) && col(lf, "tier_start_tailSize").equals(col(cols(before), "tier_tailSize")), lf.toString());
            check("F5 the tier columns carry the new stats fields", cols(after).containsKey("tier_adds") && cols(after).containsKey("tier_mergeWriteAmp") && cols(after).containsKey("tier_totalWriteAmp") && cols(after).containsKey("tier_maxMergeMillis") && cols(after).containsKey("tier_maxSealMillis"),
                cols(after).keySet().toString());
            check("F6 loopFields of an empty reading is empty", TierShims.loopFields(new Object[0], after).length == 0, "columns present");
            final IntSupplier pr = TierShims.activityProbe(w);
            check("F7 activityProbe of a tier is 0 when idle, null for a graph index", pr != null && pr.getAsInt() == 0 && TierShims.activityProbe(TierShims.graph(DIM, Metric.L2, new HashMap<>())) == null, "probe wrong");
        } finally {
            w.close();
        }
    }

    static Map<String, String> lastMixedRow(Path f) throws Exception {
        final List<String> lines = Files.readAllLines(f);
        for (int i = lines.size() - 1; i >= 0; i--) if (lines.get(i).startsWith("{") && lines.get(i).contains("\"cmd\":\"mixed\"")) return Json.parse(lines.get(i));
        throw new IllegalStateException("no mixed row in " + f);
    }

    static void benchTests() throws Exception {
        final Path f = Files.createTempFile("tier-policy-test", ".jsonl");
        try {
            Bench.main(new String[] {"mixed", "--dataset", "sift128", "--n", "3000", "--index", "tier", "--ctor", "tailLimit=300,smallLimit=100,buildThreads=1,maxSegments=2,mergeFan=2,mergeRatePerSec=0",
                "--turns", "40", "--insertsPerTurn", "20", "--results", f.toString()});
            Map<String, String> row = lastMixedRow(f);
            check("G1 heavier phase: inserts_per_turn 20, inserts 800, loop_adds 800, final_size 3800", "20".equals(row.get("inserts_per_turn")) && "800".equals(row.get("inserts")) && "800".equals(row.get("loop_adds")) && "3800".equals(row.get("final_size")), String.valueOf(row));
            check("G2 fresh_hit_rate 1.0, no failure, the loop started on 2 segments", Double.parseDouble(row.get("fresh_hit_rate")) == 1.0 && "0".equals(row.get("tier_failures")) && "2".equals(row.get("tier_start_segments")), String.valueOf(row));
            final int nq = Integer.parseInt(row.get("q_n_quiet")) + Integer.parseInt(row.get("q_n_seal")) + Integer.parseInt(row.get("q_n_merge"));
            final int ni = Integer.parseInt(row.get("ins_n_quiet")) + Integer.parseInt(row.get("ins_n_seal")) + Integer.parseInt(row.get("ins_n_merge"));
            check("G3 the phase counts add up to 160 queries and 800 inserts", nq == 160 && ni == 800, "queries " + nq + " inserts " + ni);
            check("G4 the row has the loop and phase columns", row.containsKey("loop_mergeWriteAmp") && row.containsKey("loop_totalWriteAmp") && row.containsKey("loop_backpressureWaits") && row.containsKey("q_p99_quiet_us") && row.containsKey("ins_p99_quiet_us") && row.containsKey("tier_mergeWriteAmp"),
                String.valueOf(row.keySet()));
            Files.delete(f);
            Bench.main(new String[] {"mixed", "--dataset", "sift128", "--n", "3000", "--index", "tier", "--ctor", "tailLimit=300,smallLimit=100,buildThreads=1,maxSegments=2,mergeFan=2,mergeRatePerSec=0",
                "--turns", "30", "--results", f.toString()});
            row = lastMixedRow(f);
            check("G5 default workload: inserts_per_turn 1, inserts 30, loop_adds 30, final_size 3030, fresh 1.0", "1".equals(row.get("inserts_per_turn")) && "30".equals(row.get("inserts")) && "30".equals(row.get("loop_adds")) && "3030".equals(row.get("final_size"))
                && Double.parseDouble(row.get("fresh_hit_rate")) == 1.0, String.valueOf(row));
        } finally {
            Files.deleteIfExists(f);
        }
    }

    interface Part { void run() throws Exception; }

    static void part(String name, Part p) {
        try { p.run(); } catch (Throwable t) { failures++; System.out.println("FAIL part " + name + " threw " + t); t.printStackTrace(System.out); }
    }

    public static void main(String[] args) {
        part("A", TierPolicyTest::knobTests);
        part("B", TierPolicyTest::bitForBit);
        part("C", TierPolicyTest::capTests);
        part("D", TierPolicyTest::splitTests);
        part("E", TierPolicyTest::tailTests);
        part("F", TierPolicyTest::loopTests);
        part("G", TierPolicyTest::benchTests);
        System.out.println("TierPolicyTest: " + checks + " checks, " + failures + " failures (expected at least " + MIN_CHECKS + " checks)");
        if (failures > 0 || checks < MIN_CHECKS) System.exit(1);
    }
}
