package ai.humem.tiervec;

import static org.junit.jupiter.api.Assertions.assertArrayEquals;
import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertNull;
import static org.junit.jupiter.api.Assertions.assertTrue;

import java.io.IOException;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.HashMap;
import java.util.Iterator;
import java.util.List;
import java.util.Map;
import java.util.concurrent.Executor;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicReference;
import org.junit.jupiter.api.AfterEach;
import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.io.TempDir;

/**
 * The size limit of a segment (#322). A segment holds at most about 2^31 floats; the tests set a limit of a few hundred rows with
 * {@code maxSegmentRows} and check that no seal, merge, or rebuild builds a larger segment, that nothing is lost or comes back on the way,
 * and that nothing changes while all rows fit in one segment.
 */
class SegmentCapTest {
    private static final int DIM = 16, CAP = 300;
    private static final long SEED = 322;

    @TempDir
    Path dir;

    private final List<TieredIndex> opened = new ArrayList<>();
    /** the live ids and the seed of the vector that each one holds */
    private final Map<Long, Long> model = new HashMap<>();

    @AfterEach
    void closeAll() {
        opened.forEach(TieredIndex::close);
    }

    /** seals only by sealNow, no merge by the count or the dead rule */
    private static TieredIndex.Config quiet(int cap) {
        return config(1 << 20, 10, 1000, 1.01, cap);
    }

    private static TieredIndex.Config config(int tail, int small, int maxSegments, double deadFraction, int cap) {
        return new TieredIndex.Config(
                        tail,
                        0L,
                        small,
                        maxSegments,
                        4,
                        deadFraction,
                        0,
                        4,
                        Quant.NONE,
                        new GraphIndex.Params(16, 80, 100, 1.0f, false, 7L, 0),
                        2)
                .withMaxSegmentRows(cap);
    }

    private TieredIndex track(TieredIndex t) {
        opened.add(t);
        return t;
    }

    private TieredIndex tier(TieredIndex.Config c) {
        return track(new TieredIndex(DIM, Metric.COSINE, c));
    }

    private static float[] vec(long seed, long id) {
        return TierT.vec(seed, id, DIM);
    }

    private void add(TieredIndex t, long from, long to) {
        for (long id = from; id < to; id++) {
            t.add(id, vec(SEED, id));
            model.put(id, SEED);
        }
    }

    private void delete(TieredIndex t, long id) {
        assertTrue(t.delete(id), "id " + id + " was live");
        model.remove(id);
    }

    private static List<TieredIndex.IdVector> records(long from, long to) {
        List<TieredIndex.IdVector> r = new ArrayList<>();
        for (long id = from; id < to; id++) r.add(new TieredIndex.IdVector(id, vec(SEED, id)));
        return r;
    }

    private static int[] sorted(TieredIndex t) {
        int[] s = t.segmentSizes();
        Arrays.sort(s);
        return s;
    }

    private static void assertWithin(TieredIndex t, int cap) {
        for (int n : t.segmentSizes())
            assertTrue(n <= cap, "a segment above the limit: " + Arrays.toString(t.segmentSizes()));
    }

    /**
     * Every live id is found with its current vector and no other id below {@code ids} is found. The filter allows one id, so each answer is
     * exact: a walk that does not reach the id ends in a scan.
     */
    private void assertHolds(TieredIndex t, long ids) {
        assertEquals(model.size(), t.size(), "live count");
        for (long id = 0; id < ids; id++) {
            final long wanted = id;
            Long seed = model.get(id);
            float[] q = vec(seed == null ? SEED : seed, id);
            Hit[] h = t.search(q, 1, x -> x == wanted);
            if (seed == null) {
                assertEquals(0, h.length, "id " + id + " is not live");
            } else {
                assertEquals(1, h.length, "id " + id + " is live");
                assertEquals(1.0f, h[0].score(), 1e-4f, "id " + id + " has its current vector");
            }
        }
    }

    @Test
    void theLimitFollowsTheDimension() {
        assertEquals(2_796_202, GraphIndex.maxSealedRows(768, 16, false));
        assertEquals(2_097_151, GraphIndex.maxSealedRows(1024, 16, false));
        assertEquals(1_398_101, GraphIndex.maxSealedRows(1536, 16, false));
        assertEquals(
                (Integer.MAX_VALUE - 8) / 32,
                GraphIndex.maxSealedRows(4, 16, false),
                "below 2 * M dimensions the edges set the limit");
        assertEquals(
                (Integer.MAX_VALUE - 8) / 33,
                GraphIndex.maxSealedRows(4, 16, true),
                "the outside slot is one more link per row");
        assertEquals(
                GraphIndex.maxSealedRows(768, 16, false),
                GraphIndex.maxSealedRows(768, 16, true),
                "above 2 * M + 1 dimensions the vectors set it");
        TieredIndex.Config d = TieredIndex.Config.defaults();
        assertEquals(
                (Integer.MAX_VALUE - 8) / 33,
                track(new TieredIndex(
                                4,
                                Metric.COSINE,
                                d.withGraph(new GraphIndex.Params(16, 200, 100, 1.0f, false, 42L, 1))
                                        .withMaxSegmentRows(Integer.MAX_VALUE)))
                        .segmentRowCap());
        assertEquals(0, d.maxSegmentRows());
        TieredIndex automatic = track(new TieredIndex(768, Metric.COSINE, d));
        assertEquals(
                automatic.automaticRowCap(automatic.memoryRoom(), 0),
                automatic.segmentRowCap(),
                "no setting: the heap decides");
        assertEquals(
                2_796_202,
                track(new TieredIndex(768, Metric.COSINE, d.withMaxSegmentRows(Integer.MAX_VALUE)))
                        .segmentRowCap());
        assertEquals(
                1_000_000,
                track(new TieredIndex(768, Metric.COSINE, d.withMaxSegmentRows(1_000_000)))
                        .segmentRowCap());
    }

    /** #542: a real seal with the outside slot on, a dimension below 2 * M, and a small limit splits into several segments */
    @Test
    void aSealWithTheOutsideSlotSplitsAtTheLimit() {
        TieredIndex.Config c = quiet(100).withGraph(new GraphIndex.Params(16, 80, 100, 1.0f, false, 7L, 1));
        TieredIndex t = tier(c);
        add(t, 0, 350);
        t.sealNow();
        assertEquals(4, t.segmentSizes().length, "350 rows at 100 a segment: " + Arrays.toString(t.segmentSizes()));
        assertWithin(t, 100);
        assertHolds(t, 350);
    }

    @Test
    void theAutomaticLimitFollowsTheDimensionTheBudgetAndWhatIsHeld() {
        long budget = 48L << 30;
        GraphIndex.Params plain = GraphIndex.Params.defaults(),
                sq8 = new GraphIndex.Params(16, 200, 100, 1.0f, true, 42L, 0);
        for (int dim : new int[] {384, 768, 1536}) {
            for (GraphIndex.Params p : List.of(plain, sq8)) {
                TieredIndex t = track(new TieredIndex(
                        dim, Metric.COSINE, TieredIndex.Config.defaults().withGraph(p)));
                int most = GraphIndex.maxSealedRows(dim, p.M(), p.outsideDraws() > 0);
                long held = budget / 2;
                int half = t.automaticRowCap(budget, held);
                assertTrue(
                        t.estimatedBuildBytes(half) <= (budget - held) / 7 * 4,
                        "dim " + dim + ": the build fits in the free memory");
                assertTrue(
                        half == most || t.estimatedBuildBytes(half + 1L) > (budget - held) / 7 * 4,
                        "dim " + dim + ": and is the largest that does");
                int full = t.automaticRowCap(budget, budget);
                assertTrue(
                        t.estimatedBuildBytes(full) <= budget / 8,
                        "dim " + dim + ": with nothing free the build takes an eighth at most");
                assertTrue(
                        t.estimatedBuildBytes(full + 1L) > budget / 8, "dim " + dim + ": and is the largest that does");
                assertEquals(
                        full, t.automaticRowCap(budget, 2 * budget), "more than the budget counts as nothing free");
                assertTrue(
                        t.automaticRowCap(budget, 0) >= half && half >= full,
                        "dim " + dim + ": less held, no smaller limit");
                assertEquals(100_000, t.automaticRowCap(1, 0), "a small budget ends at the floor");
                assertEquals(most, t.automaticRowCap(Long.MAX_VALUE, 0), "a segment holds no more");
            }
        }
        TieredIndex t = track(new TieredIndex(768, Metric.COSINE, TieredIndex.Config.defaults()));
        assertEquals(2_796_202, t.automaticRowCap(budget, 0), "with memory free, the most a segment can hold");
        assertEquals(1_642_098, t.automaticRowCap(budget, 32_200_000_000L));
        assertEquals(957_087, t.automaticRowCap(budget, budget));
    }

    @Test
    void theBudgetOfAHostSetsTheLimitUnlessItIsOverridden() {
        long budget = 1L << 20; // far below the heap of the test JVM
        HostEnv host = new HostEnv() {
            @Override
            public Executor executor() {
                return Runnable::run;
            }

            @Override
            public Permit acquireBuild(BuildKind kind, long estimatedPeakBytes) {
                return () -> {};
            }

            @Override
            public long memoryBudgetBytes() {
                return budget;
            }
        };
        TieredIndex automatic = track(new TieredIndex(768, Metric.COSINE, TieredIndex.Config.defaults(), host));
        assertEquals(100_000, automatic.segmentRowCap());
        TieredIndex set = track(new TieredIndex(
                768, Metric.COSINE, TieredIndex.Config.defaults().withMaxSegmentRows(250_000), host));
        assertEquals(250_000, set.segmentRowCap(), "the setting replaces the automatic limit, above it too");
    }

    @Test
    void nothingChangesWhileAllRowsFitInOneSegment() {
        TieredIndex t = tier(quiet(1000));
        for (int b = 0; b < 6; b++) {
            add(t, b * 100, (b + 1) * 100);
            t.sealNow();
        }
        t.mergeNow();
        assertArrayEquals(new int[] {600}, t.segmentSizes());
        t.rebuildFrom(records(0, 600));
        assertArrayEquals(new int[] {600}, t.segmentSizes());
        t.mergeNow();
        assertEquals(1, t.stats().merges(), "one clean segment is not merged again");
        assertHolds(t, 600);
    }

    @Test
    void aSealOfALargeTailPublishesSeveralSegmentsAtOnce() throws Exception {
        TieredIndex t = tier(quiet(CAP));
        add(t, 0, 1000);
        AtomicReference<String> before = new AtomicReference<>(), after = new AtomicReference<>();
        t.setSealHooks(
                () -> {
                    before.set(t.segmentCount() + " segments, tail " + t.pendingTail());
                    delete(t, 5); // in the first segment to be, and in the last one
                    delete(t, 950);
                    t.add(400, vec(SEED + 1, 400)); // replaced while its old copy is being built
                    model.put(400L, SEED + 1);
                },
                () -> after.set(t.segmentCount() + " segments"));
        t.sealNow();
        assertEquals("0 segments, tail 1000", before.get());
        assertEquals("4 segments", after.get());
        assertArrayEquals(new int[] {300, 300, 300, 100}, t.segmentSizes());
        assertEquals(3, t.stats().floorEntries(), "the rows that were hidden during the build are marked");
        assertEquals(1, t.stats().seals());
        assertHolds(t, 1000);
        t.checkpoint(dir);
        t.close();
        TieredIndex back = track(TieredIndex.open(dir, quiet(CAP)));
        assertArrayEquals(new int[] {300, 300, 300, 100}, back.segmentSizes());
        assertHolds(back, 1000);
    }

    @Test
    void mergeNowMakesAsFewSegmentsAsTheLimitAllows() throws IOException {
        TieredIndex t = tier(quiet(CAP));
        for (int b = 0; b < 10; b++) {
            add(t, b * 100, (b + 1) * 100);
            t.sealNow();
        }
        for (long id = 0; id < 1000; id += 7) delete(t, id);
        int live = model.size();
        t.mergeNow();
        assertArrayEquals(new int[] {300, 300, live - 600}, t.segmentSizes());
        assertEquals(0, t.stats().floorEntries());
        assertEquals(1, t.stats().merges());
        assertHolds(t, 1000);
        t.mergeNow();
        assertEquals(1, t.stats().merges(), "full segments and one rest without hidden rows are left as they are");

        delete(t, 1); // a row of the first full segment: that one and the rest are merged, the other full one stays
        t.mergeNow();
        assertArrayEquals(new int[] {live - 601, 300, 300}, sorted(t));
        assertWithin(t, CAP);
        assertEquals(0, t.stats().floorEntries());
        assertHolds(t, 1000);
        t.checkpoint(dir);
        t.close();
        assertHolds(track(TieredIndex.open(dir, quiet(CAP))), 1000);
    }

    @Test
    void aRebuildBuildsSeveralSegmentsAndAnOpenReadsThem() throws IOException {
        TieredIndex t = tier(quiet(CAP));
        t.rebuildFrom(records(0, 1000));
        for (long id = 0; id < 1000; id++) model.put(id, SEED);
        assertArrayEquals(new int[] {300, 300, 300, 100}, t.segmentSizes());
        assertEquals(0, t.pendingTail());
        assertHolds(t, 1000);
        delete(t, 10);
        delete(t, 999);
        t.checkpoint(dir);
        t.close();
        TieredIndex back = track(TieredIndex.open(dir, quiet(CAP)));
        assertNull(back.openFallbackCause());
        assertArrayEquals(new int[] {300, 300, 300, 100}, back.segmentSizes());
        assertHolds(back, 1000);
    }

    @Test
    void writesDuringARebuildSurviveTheSplitAndACheckpoint() throws IOException {
        TieredIndex t = tier(quiet(CAP));
        add(t, 0, 100);
        List<TieredIndex.IdVector> snapshot = records(0, 1000);
        for (long id = 0; id < 1000; id++) model.put(id, SEED);
        AtomicBoolean written = new AtomicBoolean();
        Iterable<TieredIndex.IdVector> src = () -> {
            Iterator<TieredIndex.IdVector> it = snapshot.iterator();
            return new Iterator<>() {
                @Override
                public boolean hasNext() {
                    return it.hasNext();
                }

                @Override
                public TieredIndex.IdVector next() {
                    TieredIndex.IdVector r = it.next();
                    if (r.id() == 500 && written.compareAndSet(false, true)) {
                        add(t, 1000, 1700); // more rows than one segment holds
                        model.put(
                                10L,
                                SEED); // ids of the snapshot that are deleted during the build, in two segments to be
                        model.put(650L, SEED);
                        t.delete(10);
                        t.delete(650);
                        model.remove(10L);
                        model.remove(650L);
                        t.apply(new TieredIndex.Batch(records(1700, 1710), List.of(950L)));
                        for (long id = 1700; id < 1710; id++) model.put(id, SEED);
                        model.remove(950L);
                    }
                    return r;
                }
            };
        };
        t.rebuildFrom(() -> new TieredIndex.Snapshot(999, src), 7L);
        assertTrue(written.get());
        assertArrayEquals(new int[] {300, 300, 300, 100}, t.segmentSizes());
        assertEquals(710, t.pendingTail(), "the recorded adds are in the tail");
        assertHolds(t, 1710);
        t.sealNow(); // the tail holds more than one segment may
        assertArrayEquals(new int[] {300, 300, 300, 100, 300, 300, 110}, t.segmentSizes());
        assertHolds(t, 1710);
        t.checkpoint(dir);
        t.close();
        TieredIndex back = track(TieredIndex.open(dir, quiet(CAP)));
        assertArrayEquals(new int[] {300, 300, 300, 100, 300, 300, 110}, back.segmentSizes());
        assertHolds(back, 1710);
    }

    @Test
    void aSegmentAboveALoweredLimitIsSplitWhenAMergeTakesIt() throws Exception {
        TieredIndex t = tier(quiet(0));
        t.rebuildFrom(records(0, 1000));
        for (long id = 0; id < 1000; id++) model.put(id, SEED);
        t.checkpoint(dir);
        t.close();

        TieredIndex.Config lowered = config(1 << 20, 10, 8, 0.3, CAP);
        TieredIndex forced = track(TieredIndex.open(dir, lowered));
        assertTrue(forced.awaitIdle(60_000));
        assertArrayEquals(new int[] {1000}, forced.segmentSizes(), "no rule takes it by itself");
        forced.mergeNow();
        assertArrayEquals(new int[] {1000}, forced.segmentSizes(), "mergeNow leaves it too while it has no hidden row");
        delete(forced, 0);
        forced.mergeNow();
        assertArrayEquals(new int[] {300, 300, 300, 99}, forced.segmentSizes());
        assertHolds(forced, 1000);
        forced.close(); // no checkpoint: the directory still holds the one segment
        model.put(0L, SEED);

        TieredIndex background = track(TieredIndex.open(dir, lowered));
        AtomicBoolean once = new AtomicBoolean();
        background.setMergeHook(
                () -> { // deletes while the dead rule's merge builds: both of its results get a mark
                    if (once.compareAndSet(false, true)) {
                        background.delete(500);
                        background.delete(900);
                    }
                });
        List<Long> deletes = new ArrayList<>();
        for (long id = 0; id < 400; id++) deletes.add(id);
        background.apply(new TieredIndex.Batch(List.of(), deletes));
        assertTrue(background.awaitIdle(60_000));
        deletes.forEach(model::remove);
        model.remove(500L);
        model.remove(900L);
        assertTrue(once.get(), "a background merge ran");
        assertArrayEquals(new int[] {300, 300}, background.segmentSizes());
        assertEquals(2, background.stats().floorEntries());
        assertHolds(background, 1000);
    }

    @Test
    void fullSegmentsDoNotCountTowardMaxSegments() throws Exception {
        TieredIndex t = tier(config(1 << 20, 10, 2, 0.3, CAP));
        t.rebuildFrom(records(0, 1500));
        for (long id = 0; id < 1500; id++) model.put(id, SEED);
        assertTrue(t.awaitIdle(60_000));
        assertEquals(5, t.segmentCount(), "more segments than maxSegments, and no merge is possible");
        assertEquals(0, t.stats().merges());
        for (int b = 0; b < 3; b++) {
            add(t, 1500 + b * 50, 1550 + b * 50);
            t.sealNow();
            assertTrue(t.awaitIdle(60_000));
        }
        assertArrayEquals(new int[] {150, 300, 300, 300, 300, 300}, sorted(t));
        assertEquals(150, t.stats().mergedVectors(), "the full segments were not rewritten");
        assertHolds(t, 1650);
    }

    @Test
    void backgroundMergesStayWithinTheLimitAndSettle() throws Exception {
        for (double ratio : new double[] {0.0, 0.5}) {
            model.clear();
            TieredIndex t = tier(config(50, 50, 3, 0.3, 400).withMergeTriggerRatio(ratio));
            add(t, 0, 2000);
            assertTrue(t.awaitIdle(60_000), "ratio " + ratio);
            assertWithin(t, 400);
            // maxSegments, plus the segments that are more than half full
            assertTrue(
                    t.segmentCount() <= 3 + 2 * 2000 / 400,
                    "ratio " + ratio + ": " + Arrays.toString(t.segmentSizes()));
            assertTrue(t.stats().merges() > 0);
            for (long id = 0; id < 2000; id += 2) delete(t, id);
            assertTrue(t.awaitIdle(60_000), "ratio " + ratio);
            assertWithin(t, 400);
            assertEquals(0, t.stats().failures());
            assertHolds(t, 2000);
        }
    }

    @Test
    void anOpenThatDropsIdsRebuildsWithinTheLimit() throws IOException {
        TieredIndex t = tier(quiet(CAP));
        t.rebuildFrom(records(0, 1000), 7L, 999);
        t.checkpoint(dir);
        t.close();
        RecordSource host = new RecordSource() { // a host that recovered the ids up to 849 only
                    @Override
                    public long epoch() {
                        return 7L;
                    }

                    @Override
                    public long recoveredMax() {
                        return 849;
                    }

                    @Override
                    public boolean isLive(long id) {
                        return id <= 849;
                    }

                    @Override
                    public Iterable<TieredIndex.IdVector> liveAbove(long id) {
                        return List.of();
                    }

                    @Override
                    public Iterable<TieredIndex.IdVector> allLive() {
                        return records(0, 850);
                    }
                };
        TieredIndex back = track(TieredIndex.open(dir, DIM, Metric.COSINE, quiet(CAP), host));
        assertNull(back.openFallbackCause());
        for (long id = 0; id < 850; id++) model.put(id, SEED);
        assertArrayEquals(new int[] {300, 300, 250}, back.segmentSizes());
        assertHolds(back, 1000);
    }
}
