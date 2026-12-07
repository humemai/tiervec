package com.humemai.vec.harness;

import com.humemai.vec.GraphIndex;
import com.humemai.vec.Hit;
import com.humemai.vec.Metric;
import com.humemai.vec.Quant;
import com.humemai.vec.TieredIndex;
import com.humemai.vec.TieredIndexV0;

import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.HashMap;
import java.util.HashSet;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.SplittableRandom;

/**
 * TierLayoutTest (queue line ownvec-tier-layout-test, script harness/test-tier-layout.sh; README, "Tier layout rules T17 to T20"). Synthetic data (24 dimensions, L2) except part F.
 *  A  Config: default mergeTriggerRatio 0, the 12- and 11-component constructors, every with* method carries it, bad values rejected, the shim reads it from --ctor (cfg_mergeTriggerRatio).
 *  B  the default path equals the old code BIT FOR BIT: TieredIndexV0 is the TieredIndex source of the commit before fix7 (the script extracts it with git show and renames the class); both are driven through
 *     the same forced seals, a tail, deletes and replaces in two policies (maxSegments 2 / mergeFan 4 and maxSegments 3 / mergeFan 2); segment sizes, counters, write amplification and hits (ids and score bits).
 *  C  the size-ratio trigger merges at the expected sizes: a hand-computed sequence of nine seals of 300 rows on a segment of 4000 (ratio 0.25, maxSegments 2, mergeFan 2), the counters (merges, big merges and the
 *     vectors they rebuilt), the same sequence with ratio 0 (the big segment is never touched), and the live-rows rule (deleted rows lower the big segment's weight).
 *  D  top-10 sets are equal across layouts (one segment, (n - m, m) for four m) for at least 98 percent of 200 queries with the full beam; the split beam on an unbalanced layout stays close to the full beam.
 *  E  the layout builder (shim knob sealEvery = n - m, with and without noFinalSeal) yields the requested sizes and tail.
 *  F  Bench.mixed end to end on sift128 n=3000 in p99 mode with --insertRate, --settleMs and --loopStatsAfterSettle: the new columns, the loop takes at least its schedule, the loop starts on one segment, big merges
 *     are counted (the dataset files are needed: a missing file FAILS, never skips).
 *  G  how the trigger meets maxSegments and mergeFan: maxSegments 1 merges into the big segment at every seal, a large maxSegments leaves the small segments until the ratio fires, mergeFan 4 with maxSegments 3.
 * Prints PASS or FAIL per check and a last line with the counts; exit code 1 on any failure or on fewer checks than expected.
 */
public final class TierLayoutTest {
    static final int MIN_CHECKS = 36;
    static final int DIM = 24;
    static int checks = 0, failures = 0;

    static void check(String name, boolean ok, String detail) {
        checks++;
        if (ok) System.out.println("PASS " + name);
        else { failures++; System.out.println("FAIL " + name + " " + detail); }
    }

    static float[] vec(long id) {
        final SplittableRandom r = new SplittableRandom(id * 0x9E3779B97F4A7C15L + 4242L);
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

    static boolean sortedNoDup(Hit[] h) {
        final Set<Long> seen = new HashSet<>();
        for (int i = 0; i < h.length; i++) {
            if (!seen.add(h[i].id())) return false;
            if (i > 0 && h[i].score() > h[i - 1].score()) return false;
        }
        return h.length <= 10;
    }

    /** segment sizes, largest first (the order of the merged segment in the view is not part of the rule) */
    static int[] desc(int[] a) {
        final int[] c = a.clone();
        Arrays.sort(c);
        for (int i = 0; i < c.length / 2; i++) { final int t = c[i]; c[i] = c[c.length - 1 - i]; c[c.length - 1 - i] = t; }
        return c;
    }

    /** no automatic seal (tailLimit huge, no age), unthrottled, one build thread (deterministic graphs); the policy is the one given */
    static TieredIndex.Config cfg(int maxSeg, int fan, double ratio, double deadFraction) {
        return new TieredIndex.Config(1_000_000_000, 0L, 100, maxSeg, fan, deadFraction, 0, 4, Quant.NONE, GraphIndex.Params.defaults(), 1, false, ratio);
    }

    static void addRange(TieredIndex ix, int from, int to) {
        for (int id = from; id < to; id++) ix.add(id, vec(id));
    }

    static Map<String, Object> cols(Object[] kv) {
        final Map<String, Object> m = new LinkedHashMap<>();
        for (int i = 0; i + 1 < kv.length; i += 2) m.put((String) kv[i], kv[i + 1]);
        return m;
    }

    static Map<String, String> params(String... kv) {
        final Map<String, String> p = new HashMap<>();
        for (int i = 0; i + 1 < kv.length; i += 2) p.put(kv[i], kv[i + 1]);
        return p;
    }

    /** base rows 0..n0 in one sealed segment, then k seals of `step` fresh rows each; the settled sizes (largest first) after every seal */
    static List<int[]> sealSequence(TieredIndex ix, int n0, int step, int k) {
        final List<int[]> seq = new ArrayList<>();
        addRange(ix, 0, n0);
        ix.sealNow();
        ix.awaitIdle(120_000);
        int next = n0;
        for (int i = 0; i < k; i++) {
            addRange(ix, next, next + step);
            next += step;
            ix.sealNow();
            if (!ix.awaitIdle(120_000)) throw new IllegalStateException("awaitIdle timed out at seal " + (i + 1));
            seq.add(desc(ix.segmentSizes()));
        }
        return seq;
    }

    static String show(List<int[]> seq) {
        final StringBuilder sb = new StringBuilder();
        for (final int[] a : seq) sb.append(Arrays.toString(a)).append(' ');
        return sb.toString();
    }

    // ------------------------------------------------------------------------------------------------------------------

    static void knobTests() throws Exception {
        final TieredIndex.Config d = TieredIndex.Config.defaults();
        check("A1 defaults: mergeTriggerRatio 0, maxSegments 8, mergeFan 4, splitBeam false", d.mergeTriggerRatio() == 0.0 && d.maxSegments() == 8 && d.mergeFan() == 4 && !d.splitBeam(), String.valueOf(d));
        final TieredIndex.Config c12 = new TieredIndex.Config(2000, 0L, 100, 3, 2, 0.3, 0, 4, Quant.NONE, GraphIndex.Params.defaults(), 1, true);
        final TieredIndex.Config c11 = new TieredIndex.Config(2000, 0L, 100, 3, 2, 0.3, 0, 4, Quant.NONE, GraphIndex.Params.defaults(), 1);
        check("A2 the 12- and 11-component constructors give ratio 0 and keep splitBeam", c12.mergeTriggerRatio() == 0.0 && c12.splitBeam() && c11.mergeTriggerRatio() == 0.0 && !c11.splitBeam(), c12 + " " + c11);
        final TieredIndex.Config r = d.withMergeTriggerRatio(0.1).withSplitBeam(true).withMaxSegments(3).withMergeFan(2).withTail(500, 100).withTailQuant(Quant.SQ8)
            .withGraph(GraphIndex.Params.defaults()).withBuildThreads(2).withMergeRate(7);
        check("A3 every with* method carries the ratio", r.mergeTriggerRatio() == 0.1 && r.splitBeam() && r.maxSegments() == 3 && r.mergeFan() == 2 && r.tailLimit() == 500 && r.smallLimit() == 100
            && r.tailQuant() == Quant.SQ8 && r.buildThreads() == 2 && r.mergeRatePerSec() == 7, String.valueOf(r));
        final TieredIndex.Config r2 = r.withMergeTriggerRatio(0.25);
        check("A4 withMergeTriggerRatio changes only the ratio", r2.mergeTriggerRatio() == 0.25 && r2.splitBeam() && r2.maxSegments() == 3 && r2.tailLimit() == 500 && r2.buildThreads() == 2, String.valueOf(r2));
        boolean badNeg = false, badNan = false, badInf = false;
        try { d.withMergeTriggerRatio(-0.1); } catch (IllegalArgumentException e) { badNeg = true; }
        try { d.withMergeTriggerRatio(Double.NaN); } catch (IllegalArgumentException e) { badNan = true; }
        try { d.withMergeTriggerRatio(Double.POSITIVE_INFINITY); } catch (IllegalArgumentException e) { badInf = true; }
        check("A5 a negative, NaN or infinite ratio is rejected", badNeg && badNan && badInf, badNeg + " " + badNan + " " + badInf);
        final com.humemai.vec.VecIndex w = TierShims.tier(DIM, Metric.L2, params("mergeTriggerRatio", "0.1", "maxSegments", "2", "mergeFan", "2", "buildThreads", "1"));
        try {
            final Map<String, Object> cf = cols(TierShims.configFields(w));
            check("A6 the shim passes mergeTriggerRatio from --ctor and the row proves it (cfg_mergeTriggerRatio 0.1, cfg_maxSegments 2)", Double.parseDouble(String.valueOf(cf.get("cfg_mergeTriggerRatio"))) == 0.1
                && "2".equals(String.valueOf(cf.get("cfg_maxSegments"))), String.valueOf(cf));
        } finally {
            w.close();
        }
    }

    static void bitScenario(String tag, int maxSeg, int fan) throws Exception {
        final TieredIndex nw = new TieredIndex(DIM, Metric.L2, new TieredIndex.Config(1_000_000_000, 0L, 100, maxSeg, fan, 0.3, 0, 4, Quant.NONE, GraphIndex.Params.defaults(), 1));
        final TieredIndexV0 old = new TieredIndexV0(DIM, Metric.L2, new TieredIndexV0.Config(1_000_000_000, 0L, 100, maxSeg, fan, 0.3, 0, 4, Quant.NONE, GraphIndex.Params.defaults(), 1));
        try {
            boolean idle = true;
            for (int round = 0; round < 4; round++) {
                for (int id = round * 1000; id < (round + 1) * 1000; id++) { nw.add(id, vec(id)); old.add(id, vec(id)); }
                nw.sealNow();
                old.sealNow();
                idle &= nw.awaitIdle(120_000);
                idle &= old.awaitIdle(120_000);
            }
            for (int id = 4000; id < 4300; id++) { nw.add(id, vec(id)); old.add(id, vec(id)); }
            for (int id = 10; id <= 500; id += 10) { nw.delete(id); old.delete(id); }
            for (int id = 1; id <= 20; id++) { nw.add(id, vec(id + 777_777L)); old.add(id, vec(id + 777_777L)); }
            final TieredIndex.Stats sn = nw.stats();
            final TieredIndexV0.Stats so = old.stats();
            check("B" + tag + "1 both went idle and the merge policy ran (at least one merge)", idle && sn.merges() >= 1, "idle " + idle + " merges " + sn.merges());
            check("B" + tag + "2 segment sizes, counters, write amplification and live size equal the old code", Arrays.equals(sn.segmentSizes(), old.segmentSizes()) && sn.seals() == so.seals() && sn.merges() == so.merges()
                && sn.sealedVectors() == so.sealedVectors() && sn.mergedVectors() == so.mergedVectors() && sn.floorEntries() == so.floorEntries() && sn.live() == so.live() && sn.tailSize() == so.tailSize()
                && sn.adds() == so.adds() && sn.mergeWriteAmp() == so.mergeWriteAmp() && sn.totalWriteAmp() == so.totalWriteAmp(),
                Arrays.toString(sn.segmentSizes()) + " vs " + Arrays.toString(old.segmentSizes()) + " merges " + sn.merges() + " vs " + so.merges());
            int equal = 0, total = 0;
            for (final int ef : new int[] {50, 500}) {
                for (int i = 0; i < 140; i++) {
                    final long qid = i < 100 ? 100_000L + i : i < 120 ? 4000L + (i - 100) : (i - 120) + 777_778L;
                    total++;
                    if (sameHits(nw.search(vec(qid), 10, null, ef), old.search(vec(qid), 10, null, ef))) equal++;
                }
            }
            check("B" + tag + "3 hits (ids and score bits) equal the old code for every query at ef 50 and 500", equal == total, equal + " of " + total + " equal");
            check("B" + tag + "4 the new counters are consistent (big merges are a part of the merges, and zero or more)", sn.bigMerges() >= 0 && sn.bigMerges() <= sn.merges() && sn.bigMergedVectors() <= sn.mergedVectors(),
                "big " + sn.bigMerges() + " of " + sn.merges() + ", vectors " + sn.bigMergedVectors() + " of " + sn.mergedVectors());
            nw.mergeNow();
            old.mergeNow();
            nw.awaitIdle(120_000);
            old.awaitIdle(120_000);
            equal = 0;
            for (int i = 0; i < 100; i++) if (sameHits(nw.search(vec(100_000L + i), 10, null, 100), old.search(vec(100_000L + i), 10, null, 100))) equal++;
            check("B" + tag + "5 after mergeNow the hits and the sizes still equal the old code", equal == 100 && Arrays.equals(nw.segmentSizes(), old.segmentSizes()), equal + " of 100 equal");
        } finally {
            nw.close();
            old.close();
        }
    }

    static void bitForBit() throws Exception {
        bitScenario("a", 2, 4);
        bitScenario("b", 3, 2);
    }

    static void triggerTests() throws Exception {
        final TieredIndex ix = new TieredIndex(DIM, Metric.L2, cfg(2, 2, 0.25, 0.9));
        try {
            final List<int[]> seq = sealSequence(ix, 4000, 300, 9);
            final int[][] want = {{4000, 300}, {4000, 600}, {4000, 900}, {5200}, {5200, 300}, {5200, 600}, {5200, 900}, {5200, 1200}, {6700}};
            boolean ok = seq.size() == want.length;
            for (int i = 0; ok && i < want.length; i++) ok = Arrays.equals(seq.get(i), want[i]);
            check("C1 ratio 0.25, maxSegments 2, mergeFan 2: the nine settled layouts are the hand-computed ones (small ones merge among themselves, everything merges when the small rows pass a quarter of the big)", ok, show(seq));
            final TieredIndex.Stats s = ix.stats();
            check("C2 counters: 7 merges, 2 of them into the big segment, 16100 rows rebuilt in all and 11900 of them by the big merges, 9 seals plus the base seal",
                s.merges() == 7 && s.bigMerges() == 2 && s.mergedVectors() == 16100 && s.bigMergedVectors() == 11900 && s.seals() == 10, "merges " + s.merges() + " big " + s.bigMerges() + " rebuilt " + s.mergedVectors() + " bigRebuilt " + s.bigMergedVectors() + " seals " + s.seals());
            check("C3 every vector is still there after the merges (live 6700) and the last id is found", ix.size() == 6700 && ix.search(vec(6699), 1, null, 100).length == 1 && ix.search(vec(6699), 1, null, 100)[0].id() == 6699L, "size " + ix.size());
        } finally {
            ix.close();
        }
        final TieredIndex off = new TieredIndex(DIM, Metric.L2, cfg(2, 2, 0.0, 0.9));
        try {
            final List<int[]> seq = sealSequence(off, 4000, 300, 9);
            final TieredIndex.Stats s = off.stats();
            check("C4 ratio 0 on the same sequence: the big segment is never rewritten (final sizes 4000 and 2700, 8 merges, none of them big)", Arrays.equals(seq.get(8), new int[] {4000, 2700}) && s.merges() == 8 && s.bigMerges() == 0, show(seq) + " merges " + s.merges() + " big " + s.bigMerges());
        } finally {
            off.close();
        }
        final TieredIndex del = new TieredIndex(DIM, Metric.L2, cfg(2, 2, 0.25, 0.9));
        try {
            addRange(del, 0, 4000);
            del.sealNow();
            addRange(del, 4000, 4600);
            del.sealNow();
            del.awaitIdle(120_000);
            final int[] before = desc(del.segmentSizes());
            for (int id = 0; id < 1500; id++) del.delete(id);
            del.awaitIdle(120_000);
            final int[] mid = desc(del.segmentSizes());
            addRange(del, 4600, 4900);
            del.sealNow();
            final boolean idle = del.awaitIdle(120_000);
            final int[] after = desc(del.segmentSizes());
            boolean hidden = true;
            for (int id = 0; id < 1500; id += 7) for (final Hit h : del.search(vec(id), 10, null, 100)) if (h.id() < 1500) hidden = false;
            check("C5 the trigger counts live rows: 600 small rows against a big segment of 4000 rows with 1500 deleted (live 2500, limit 625) do not merge, 900 do, and the merge drops the deleted copies",
                idle && Arrays.equals(before, new int[] {4000, 600}) && Arrays.equals(mid, new int[] {4000, 600}) && Arrays.equals(after, new int[] {3400}) && del.size() == 3400, Arrays.toString(before) + " " + Arrays.toString(mid) + " " + Arrays.toString(after) + " size " + del.size());
            check("C6 deleted ids are never returned, before or after that merge", hidden, "a deleted id came back");
        } finally {
            del.close();
        }
    }

    static void layoutTests() throws Exception {
        final int n = 6000;
        final TieredIndex ref = new TieredIndex(DIM, Metric.L2, cfg(1_000_000, 2, 0.0, 0.9));
        final int[] ms = {250, 500, 2000, 3000};
        final TieredIndex[] lay = new TieredIndex[ms.length], spl = new TieredIndex[1];
        try {
            addRange(ref, 0, n);
            ref.sealNow();
            for (int k = 0; k < ms.length; k++) {
                lay[k] = new TieredIndex(DIM, Metric.L2, cfg(1_000_000, 2, 0.0, 0.9));
                addRange(lay[k], 0, n - ms[k]);
                lay[k].sealNow();
                addRange(lay[k], n - ms[k], n);
                lay[k].sealNow();
            }
            spl[0] = new TieredIndex(DIM, Metric.L2, cfg(1_000_000, 2, 0.0, 0.9).withSplitBeam(true));
            addRange(spl[0], 0, n - 250);
            spl[0].sealNow();
            addRange(spl[0], n - 250, n);
            spl[0].sealNow();
            for (int k = 0; k < ms.length; k++) {
                int equal = 0;
                for (int i = 0; i < 200; i++) {
                    final float[] q = vec(100_000L + i);
                    if (ids(ref.search(q, 10, null, 500)).equals(ids(lay[k].search(q, 10, null, 500)))) equal++;
                }
                check("D" + (k + 1) + " layout (" + (n - ms[k]) + ", " + ms[k] + ") with the full beam: top-10 sets equal to one segment for at least 98 percent of 200 queries (ef 500)", equal >= 196 && lay[k].segmentCount() == 2, equal + " of 200 equal, segments " + lay[k].segmentCount());
            }
            int equal = 0;
            boolean sorted = true;
            for (int i = 0; i < 200; i++) {
                final float[] q = vec(100_000L + i);
                final Hit[] h = spl[0].search(q, 10, null, 500);
                if (!sortedNoDup(h)) sorted = false;
                if (ids(ref.search(q, 10, null, 500)).equals(ids(h))) equal++;
            }
            check("D5 the split beam on (5750, 250) at ef 500 agrees with one segment for at least 90 percent of 200 queries", equal >= 180, equal + " of 200 equal");
            check("D6 results of the split beam are sorted, without duplicates, at most 10", sorted, "unsorted or duplicate hit");
        } finally {
            ref.close();
            for (final TieredIndex x : lay) if (x != null) x.close();
            if (spl[0] != null) spl[0].close();
        }
    }

    static int[] shimSizes(int n, int m, boolean tail, int[] tailOut) throws Exception {
        final Map<String, String> p = params("tailLimit", "1000000000", "tailAgeMs", "0", "maxSegments", "1000000", "mergeRatePerSec", "0", "smallLimit", "100", "buildThreads", "1", "sealEvery", String.valueOf(n - m));
        if (tail) p.put("noFinalSeal", "true");
        final TierShims.Wrap w = (TierShims.Wrap) TierShims.tier(DIM, Metric.L2, p);
        try {
            for (int id = 0; id < n; id++) w.add(id, vec(id));
            w.build();
            final TieredIndex ix = (TieredIndex) w.inner();
            tailOut[0] = ix.stats().tailSize();
            return ix.segmentSizes();
        } finally {
            w.close();
        }
    }

    static void builderTests() throws Exception {
        final int n = 12000;
        boolean ok = true;
        final StringBuilder why = new StringBuilder();
        for (final int m : new int[] {250, 500, 2000, 6000}) {
            final int[] t = new int[1];
            final int[] sz = shimSizes(n, m, false, t);
            final int[] want = {n - m, m};
            if (!Arrays.equals(sz, want) || t[0] != 0) { ok = false; why.append("m=").append(m).append(' ').append(Arrays.toString(sz)).append(" tail ").append(t[0]).append("; "); }
        }
        check("E1 sealEvery = n - m builds the layout (n - m, m) with an empty tail for m = 250, 500, 2000 and n / 2 (n = 12000)", ok, why.toString());
        ok = true;
        why.setLength(0);
        for (final int m : new int[] {250, 500, 2000}) {
            final int[] t = new int[1];
            final int[] sz = shimSizes(n, m, true, t);
            if (!Arrays.equals(sz, new int[] {n - m}) || t[0] != m) { ok = false; why.append("m=").append(m).append(' ').append(Arrays.toString(sz)).append(" tail ").append(t[0]).append("; "); }
        }
        check("E2 with noFinalSeal=true the same knob builds one segment of n - m rows and leaves m rows in the exact tail", ok, why.toString());
    }

    static Map<String, String> lastMixedRow(Path f) throws Exception {
        final List<String> lines = Files.readAllLines(f);
        for (int i = lines.size() - 1; i >= 0; i--) if (lines.get(i).startsWith("{") && lines.get(i).contains("\"cmd\":\"mixed\"")) return Json.parse(lines.get(i));
        throw new IllegalStateException("no mixed row in " + f);
    }

    static void benchTests() throws Exception {
        final Path f = Files.createTempFile("tier-layout-test", ".jsonl");
        final Path trace = Files.createTempFile("tier-layout-test", ".trace.csv");
        try {
            Bench.main(new String[] {"mixed", "--dataset", "sift128", "--n", "3000", "--index", "tier", "--ctor",
                "tailLimit=200,smallLimit=100,buildThreads=1,maxSegments=2,mergeFan=2,mergeRatePerSec=0,mergeTriggerRatio=0.1,mergeAll=true",
                "--turns", "60", "--insertsPerTurn", "20", "--p99", "1", "--quietQueries", "200", "--insertRate", "4000", "--settleMs", "60000", "--loopStatsAfterSettle", "1",
                "--arm", "layout-test", "--rep", "1", "--traceOut", trace.toString(), "--results", f.toString()});
            final Map<String, String> row = lastMixedRow(f);
            check("F1 the row has the new columns (loop_bigMerges, loop_bigMergedVectors, cfg_mergeTriggerRatio, insert_rate, settle_ms_max, loop_stats_after_settle)", row.containsKey("loop_bigMerges") && row.containsKey("loop_bigMergedVectors")
                && row.containsKey("cfg_mergeTriggerRatio") && row.containsKey("insert_rate") && row.containsKey("settle_ms_max") && row.containsKey("loop_stats_after_settle"), String.valueOf(row.keySet()));
            check("F2 the knobs are in force: cfg_mergeTriggerRatio 0.1, insert_rate 4000, settle bound 60000, stats after settle 1", row.containsKey("cfg_mergeTriggerRatio") && Double.parseDouble(row.get("cfg_mergeTriggerRatio")) == 0.1
                && "4000".equals(row.get("insert_rate")) && "60000".equals(row.get("settle_ms_max")) && "1".equals(row.get("loop_stats_after_settle")), String.valueOf(row));
            check("F3 mergeAll=true: the loop starts on one segment of 3000 rows and an empty tail", "1".equals(row.get("tier_start_segments")) && "3000".equals(row.get("tier_start_segmentSizes")) && "0".equals(row.get("tier_start_tailSize")), String.valueOf(row));
            check("F4 the loop added 1200 rows, found every fresh vector, no failure, final size 4200", "1200".equals(row.get("loop_adds")) && "4200".equals(row.get("final_size")) && Double.parseDouble(row.get("fresh_hit_rate")) == 1.0 && "0".equals(row.get("tier_failures")), String.valueOf(row));
            check("F5 the paced loop takes at least its schedule (60 turns x 20 inserts at 4000 per second: 0.295 s)", Double.parseDouble(row.get("loop_s")) >= 0.29, "loop_s " + row.get("loop_s"));
            check("F6 merges into the largest segment happened and are counted after the settle (loop_bigMerges at least 1, rebuilt rows at least 3000)", Long.parseLong(row.get("loop_bigMerges")) >= 1 && Long.parseLong(row.get("loop_bigMergedVectors")) >= 3000, "big " + row.get("loop_bigMerges") + " rows " + row.get("loop_bigMergedVectors"));
            final List<String> tr = Files.readAllLines(trace);
            check("F7 the trace holds 200 pre, 240 loop and 200 post queries (and the header)", tr.size() == 641, "lines " + tr.size());
        } finally {
            Files.deleteIfExists(f);
            Files.deleteIfExists(trace);
        }
    }

    static void interplayTests() throws Exception {
        final TieredIndex cap1 = new TieredIndex(DIM, Metric.L2, cfg(1, 2, 0.25, 0.9));
        try {
            final List<int[]> seq = sealSequence(cap1, 4000, 300, 3);
            final TieredIndex.Stats s = cap1.stats();
            check("G1 maxSegments 1 with a ratio: one segment after every seal (4300, 4600, 4900), every merge is a merge into the big segment", Arrays.equals(seq.get(0), new int[] {4300}) && Arrays.equals(seq.get(1), new int[] {4600})
                && Arrays.equals(seq.get(2), new int[] {4900}) && s.merges() == 3 && s.bigMerges() == 3, show(seq) + " merges " + s.merges() + " big " + s.bigMerges());
        } finally {
            cap1.close();
        }
        final TieredIndex wide = new TieredIndex(DIM, Metric.L2, cfg(1_000_000, 2, 0.25, 0.9));
        try {
            addRange(wide, 0, 4000);
            wide.sealNow();
            wide.awaitIdle(120_000);
            final int[] counts = new int[4];
            int next = 4000;
            for (int i = 0; i < 4; i++) {
                addRange(wide, next, next + 300);
                next += 300;
                wide.sealNow();
                wide.awaitIdle(120_000);
                counts[i] = wide.segmentCount();
            }
            check("G2 a large maxSegments leaves the small segments until the ratio fires: 2, 3, 4 segments, then one (the fourth seal brings the small rows to 1200 over the limit 1000), one merge", Arrays.equals(counts, new int[] {2, 3, 4, 1}) && wide.stats().merges() == 1,
                Arrays.toString(counts) + " merges " + wide.stats().merges());
        } finally {
            wide.close();
        }
        final TieredIndex fan = new TieredIndex(DIM, Metric.L2, cfg(3, 4, 0.5, 0.9));
        try {
            final List<int[]> seq = sealSequence(fan, 4000, 100, 3);
            final TieredIndex.Stats s = fan.stats();
            check("G3 mergeFan 4, maxSegments 3, ratio 0.5: the third small seal exceeds the cap, the three small segments merge (min(fan, small count) = 3), the big one stays", Arrays.equals(seq.get(2), new int[] {4000, 300}) && s.merges() == 1 && s.bigMerges() == 0,
                show(seq) + " merges " + s.merges() + " big " + s.bigMerges());
        } finally {
            fan.close();
        }
    }

    interface Part { void run() throws Exception; }

    static void part(String name, Part p) {
        try { p.run(); } catch (Throwable t) { failures++; System.out.println("FAIL part " + name + " threw " + t); t.printStackTrace(System.out); }
    }

    public static void main(String[] args) {
        part("A", TierLayoutTest::knobTests);
        part("B", TierLayoutTest::bitForBit);
        part("C", TierLayoutTest::triggerTests);
        part("D", TierLayoutTest::layoutTests);
        part("E", TierLayoutTest::builderTests);
        part("F", TierLayoutTest::benchTests);
        part("G", TierLayoutTest::interplayTests);
        System.out.println("TierLayoutTest: " + checks + " checks, " + failures + " failures (expected at least " + MIN_CHECKS + " checks)");
        if (failures > 0 || checks < MIN_CHECKS) System.exit(1);
    }
}
