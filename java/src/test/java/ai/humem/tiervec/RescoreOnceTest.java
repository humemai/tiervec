package ai.humem.tiervec;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertTrue;

import java.util.Arrays;
import java.util.HashSet;
import java.util.Random;
import java.util.Set;
import java.util.function.LongPredicate;
import org.junit.jupiter.api.Test;

/**
 * Segments that walk on SQ8 codes (issue #326): the tier rescores one shared list of {@code ef} candidates in fp32 instead of every segment rescoring its
 * own, and the exact scan of a filtered search ranks the passing rows on the codes and rescores the best 100. The counter {@code tiervec.fp32RowsRead}
 * (issue #329) says how many fp32 rows the searches read. No test here measures a time.
 */
class RescoreOnceTest {
    private static final int DIM = 16, N = 6000, SEGMENT = 2000, K = 10, EF = 100;

    private static TieredIndex build(float[][] v) {
        return build(v, true);
    }

    private static TieredIndex build(float[][] v, boolean sq8) {
        TieredIndex.Config cfg = TieredIndex.Config.defaults()
                .withTail(SEGMENT, 100)
                .withMaxSegments(100)
                .withMergeTriggerRatio(0.0)
                .withSplitBeam(false)
                .withGraph(new GraphIndex.Params(16, 100, EF, 1.0f, sq8, 42L, 0));
        TieredIndex t = new TieredIndex(DIM, Metric.L2, cfg);
        for (int i = 0; i < N; i++) {
            t.add(i, v[i]);
            if ((i + 1) % SEGMENT == 0) t.sealNow();
        }
        return t;
    }

    private static float[][] vectors() {
        Random r = new Random(7);
        float[][] v = new float[N][DIM];
        for (float[] x : v) for (int j = 0; j < DIM; j++) x[j] = (float) r.nextGaussian();
        return v;
    }

    private static Set<Long> exactTop(float[][] v, float[] q, LongPredicate allow) {
        long[] best = new long[K];
        double[] d = new double[N];
        Integer[] order = new Integer[N];
        for (int i = 0; i < N; i++) {
            order[i] = i;
            double s = 0;
            for (int j = 0; j < DIM; j++) s += (double) (v[i][j] - q[j]) * (v[i][j] - q[j]);
            d[i] = allow == null || allow.test(i) ? s : Double.MAX_VALUE;
        }
        Arrays.sort(order, (a, b) -> Double.compare(d[a], d[b]));
        Set<Long> out = new HashSet<>();
        for (int i = 0; i < K; i++) out.add((long) order[i]);
        return out;
    }

    private static double recall(TieredIndex t, float[][] v, LongPredicate allow, int queries) {
        Random r = new Random(11);
        double hit = 0;
        for (int i = 0; i < queries; i++) {
            float[] q = new float[DIM];
            for (int j = 0; j < DIM; j++) q[j] = (float) r.nextGaussian();
            Set<Long> want = exactTop(v, q, allow);
            for (Hit h : t.search(q, K, allow)) if (want.contains(h.id())) hit++;
        }
        return hit / (queries * (double) K);
    }

    private static long reads(TieredIndex t) {
        return t.metrics().get("tiervec.fp32RowsRead");
    }

    @Test
    void aSearchRescoresOneSharedListNotEachSegmentsOwn() {
        float[][] v = vectors();
        try (TieredIndex t = build(v)) {
            assertEquals(3, t.metrics().get("tiervec.segmentsSq8"));
            assertEquals(3, t.segmentLayouts().size());
            assertTrue(t.segmentLayouts().stream().allMatch(TieredIndex.SegmentLayout::sq8));
            long before = reads(t);
            int queries = 50;
            double recall = recall(t, v, null, queries);
            double perSearch = (reads(t) - before) / (double) queries;
            // one shared list of EF; the segments rescoring their own EF would read about 3 x EF
            assertTrue(perSearch <= EF, "fp32 rows per search " + perSearch);
            assertTrue(recall >= 0.9, "recall " + recall);
        }
    }

    @Test
    void segmentsOnCodesWalkWithTheWholeBeamWhateverSplitBeamSays() {
        float[][] v = vectors();
        // ef 30 over 3 segments of a third of the rows each: a split beam would give each segment 10, the whole beam is
        // 30. One index, the knob
        // changed between the two passes, so that the graphs are the same
        try (TieredIndex t = build(v)) {
            assertEquals(3, t.metrics().get("tiervec.segmentsSq8"));
            Random r = new Random(13);
            float[][] qs = new float[100][DIM];
            for (float[] q : qs) for (int j = 0; j < DIM; j++) q[j] = (float) r.nextGaussian();
            t.reconfigure(java.util.Map.of("splitBeam", "false"));
            String[] whole = new String[qs.length];
            for (int i = 0; i < qs.length; i++) whole[i] = Arrays.toString(t.search(qs[i], K, null, 30));
            t.reconfigure(java.util.Map.of("splitBeam", "true"));
            assertTrue(t.config().splitBeam());
            for (int i = 0; i < qs.length; i++)
                assertEquals(whole[i], Arrays.toString(t.search(qs[i], K, null, 30)), "query " + i);
        }
    }

    @Test
    void aSegmentOnCodesWalksAndRescoresWithCompactEfSearchAndAnExplicitEfWinsEverywhere() {
        float[][] v = vectors();
        try (TieredIndex t = build(v)) {
            assertEquals(
                    TieredIndex.Config.DEFAULT_COMPACT_EF_SEARCH, t.config().compactEfSearch());
            assertTrue(
                    TieredIndex.Config.DEFAULT_COMPACT_EF_SEARCH < EF,
                    "the default of the compact beam is below the default of the heap beam in this test");
            Random r = new Random(17);
            float[] q = new float[DIM];
            for (int j = 0; j < DIM; j++) q[j] = (float) r.nextGaussian();
            long before = reads(t);
            t.search(q, K, null);
            assertEquals(
                    TieredIndex.Config.DEFAULT_COMPACT_EF_SEARCH,
                    reads(t) - before,
                    "fp32 rows of a search that names no ef: the compact beam, not efSearch");
            t.reconfigure(java.util.Map.of("compactEfSearch", "25"));
            before = reads(t);
            t.search(q, K, null);
            assertEquals(25, reads(t) - before);
            before = reads(t);
            t.search(q, K, null, 40);
            assertEquals(40, reads(t) - before, "an explicit ef is the beam of every segment");
        }
    }

    @Test
    void aSegmentOnTheHeapIgnoresCompactEfSearch() {
        float[][] v = vectors();
        try (TieredIndex t = build(v, false)) {
            assertEquals(0, t.metrics().get("tiervec.segmentsSq8"));
            Random r = new Random(19);
            float[][] qs = new float[50][DIM];
            for (float[] q : qs) for (int j = 0; j < DIM; j++) q[j] = (float) r.nextGaussian();
            String[] same = new String[qs.length];
            for (int i = 0; i < qs.length; i++) same[i] = Arrays.toString(t.search(qs[i], K, null));
            t.reconfigure(java.util.Map.of("compactEfSearch", "1"));
            for (int i = 0; i < qs.length; i++)
                assertEquals(same[i], Arrays.toString(t.search(qs[i], K, null)), "query " + i);
        }
    }

    @Test
    void theScanOfAFilteredSearchReadsAShortListInFp32() {
        float[][] v = vectors();
        try (TieredIndex t = build(v)) {
            LongPredicate half = id -> id % 2 == 0; // 1,000 rows of each segment pass: the planner walks
            LongPredicate rare =
                    id -> id % 100 == 0; // 20 rows of each segment pass, a share below 0.02: the planner scans
            long before = reads(t);
            int queries = 30;
            double recall = recall(t, v, rare, queries);
            double perSearch = (reads(t) - before) / (double) queries;
            // 20 passing rows in each of the 3 segments: all of them are rescored (fewer than 100), 60 at most
            assertTrue(perSearch <= 60, "fp32 rows per filtered search " + perSearch);
            assertTrue(recall >= 0.99, "recall of the scan " + recall);
            before = reads(t);
            double walkRecall = recall(t, v, half, queries);
            assertTrue((reads(t) - before) / (double) queries <= EF, "fp32 rows per search at half share");
            assertTrue(walkRecall >= 0.9, "recall at half share " + walkRecall);
        }
    }
}
