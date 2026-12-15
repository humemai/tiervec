package ai.humem.tiervec;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertInstanceOf;
import static org.junit.jupiter.api.Assertions.assertThrows;
import static org.junit.jupiter.api.Assertions.assertTrue;

import java.io.IOException;
import java.io.UncheckedIOException;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.List;
import java.util.concurrent.Executor;
import java.util.concurrent.atomic.AtomicBoolean;
import org.junit.jupiter.api.AfterEach;
import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.condition.DisabledOnOs;
import org.junit.jupiter.api.condition.OS;
import org.junit.jupiter.api.io.TempDir;
import org.junit.jupiter.params.ParameterizedTest;
import org.junit.jupiter.params.provider.EnumSource;

/**
 * {@code vectorStorage=AUTO}, the default: the tier picks fp32 on the heap or SQ8 codes with mapped fp32 from its rows and the memory budget,
 * changes the layout of its segments without a graph build or a reopen, and refuses a build that cannot fit (#325). The budgets are
 * computed from the arithmetic of {@link Layout}; the tests measure no memory.
 */
@DisabledOnOs(value = OS.WINDOWS, disabledReason = "these tests change the layout of files that can still be mapped, which Windows may keep")
class AutoLayoutTest {

    private static final int DIM = 256,
        ROWS = 1500,
        CAP = 500,
        M = 16;
    private static final long SEED = 325;

    @TempDir
    Path dir;

    @TempDir
    Path other;

    private final List<TieredIndex> opened = new ArrayList<>();

    @AfterEach
    void closeAll() {
        opened.forEach(TieredIndex::close);
    }

    /** a host with a budget that the test sets, that runs every task on the calling thread */
    private static final class Host implements HostEnv {

        long budget = Long.MAX_VALUE;
        final List<BuildKind> kinds = new ArrayList<>();
        final List<Long> asked = new ArrayList<>();

        @Override
        public Executor executor() {
            return Runnable::run;
        }

        @Override
        public Permit acquireBuild(BuildKind kind, long estimatedPeakBytes) {
            kinds.add(kind);
            asked.add(estimatedPeakBytes);
            return () -> {};
        }

        @Override
        public long memoryBudgetBytes() {
            return budget;
        }
    }

    /** a budget just below what {@code rows} rows need to stay in fp32 on the heap: AUTO goes compact above half of the room, so twice their bytes */
    private static long below(long rows) {
        return 2 * new Layout(false, false, false).tierBytes(rows, CAP, DIM, M) - 1;
    }

    /** seals by sealNow (or by a tail that a budget shrinks), no merge by the dead rule, one build thread so that two tiers build the same graphs */
    private static TieredIndex.Config config(TieredIndex.VectorStorage storage, boolean sq8, int maxSegments) {
        return new TieredIndex.Config(
            1 << 20,
            0L,
            10,
            maxSegments,
            4,
            1.01,
            0,
            4,
            Quant.NONE,
            new GraphIndex.Params(M, 80, 100, 1.0f, sq8, 7L, 0, false, false),
            1,
            false,
            0.0,
            TieredIndex.MergeMode.REBUILD,
            storage,
            CAP
        );
    }

    private static TieredIndex.Config auto() {
        return config(TieredIndex.VectorStorage.AUTO, false, 1000);
    }

    private TieredIndex track(TieredIndex t) {
        opened.add(t);
        return t;
    }

    private TieredIndex tier(TieredIndex.Config c, Host host) {
        return track(new TieredIndex(DIM, Metric.COSINE, c, host));
    }

    private static float[] vec(long id) {
        return TierT.vec(SEED, id, DIM);
    }

    private static void add(TieredIndex t, long from, long to) {
        for (long id = from; id < to; id++) t.add(id, vec(id));
    }

    private static List<TieredIndex.IdVector> records(long from, long to) {
        List<TieredIndex.IdVector> r = new ArrayList<>();
        for (long id = from; id < to; id++) r.add(new TieredIndex.IdVector(id, vec(id)));
        return r;
    }

    private static List<String> answers(TieredIndex t) {
        float[][] qs = new float[30][];
        for (int i = 0; i < qs.length; i++) qs[i] = TierT.vec(SEED + 1, i, DIM);
        return TierHaltTest.digest(t, qs);
    }

    private static void assertLayout(TieredIndex t, int segments, int mapped, int sq8) {
        assertEquals(segments, t.segmentCount(), "segments");
        assertEquals((long) mapped, t.metrics().get("tiervec.segmentsMapped"), "mapped segments");
        assertEquals((long) sq8, t.metrics().get("tiervec.segmentsSq8"), "segments with codes");
    }

    /** every id of {@code from} to {@code to} is found by its own vector with an exact score, except the deleted ones */
    private static void assertHolds(TieredIndex t, long to, List<Long> deleted) {
        assertEquals(to - deleted.size(), t.size());
        for (long id = 0; id < to; id++) {
            long wanted = id;
            Hit[] h = t.search(vec(id), 1, x -> x == wanted);
            if (deleted.contains(id)) {
                assertEquals(0, h.length, "id " + id + " was deleted");
            } else {
                assertEquals(1, h.length, "id " + id);
                assertEquals(1.0f, h[0].score(), 1e-4f, "id " + id);
            }
        }
    }

    /** AUTO never converts an fp16 segment to compact: the codes beside its heap copy would only grow the heap, and the copy is never mapped (#573) */
    @Test
    void anFp16SegmentIsNeverConvertedToCompact() throws IOException {
        Host host = new Host();
        TieredIndex.Config c = auto().withGraph(new GraphIndex.Params(M, 80, 100, 1.0f, false, 7L, 0, true, false));
        TieredIndex t = tier(c, host);
        t.checkpoint(dir);
        add(t, 0, ROWS);
        t.sealNow();
        assertLayout(t, 3, 0, 0);
        host.budget = 2 * new Layout(false, false, true).tierBytes(ROWS, CAP, DIM, M) - 1;
        host.kinds.clear();
        t.maintain();
        t.maintain();
        assertEquals(List.of(), host.kinds, "no conversion: it would retain more vector heap than the segments hold now");
        assertLayout(t, 3, 0, 0);
    }

    /** the rule comes from the precision that a segment records: an fp32 segment with codes from before is converted to mapped under an fp16 configuration (#568) */
    @Test
    void anFp32SegmentWithCodesIsConvertedOnceUnderAnFp16Configuration() throws IOException {
        TieredIndex before = tier(config(TieredIndex.VectorStorage.AUTO, true, 1000), new Host());
        before.checkpoint(dir);
        add(before, 0, ROWS);
        before.sealNow();
        before.checkpoint(dir);
        before.close();
        Host host = new Host();
        TieredIndex.Config c = config(TieredIndex.VectorStorage.AUTO, true, 1000).withGraph(new GraphIndex.Params(M, 80, 100, 1.0f, true, 7L, 0, true, false));
        TieredIndex t = track(TieredIndex.open(dir, c, host));
        assertLayout(t, 3, 0, 3);
        host.budget = 2 * new Layout(true, false, true).tierBytes(ROWS, CAP, DIM, M) - 1;
        host.kinds.clear();
        t.maintain();
        assertEquals(List.of(HostEnv.BuildKind.MERGE, HostEnv.BuildKind.MERGE, HostEnv.BuildKind.MERGE), host.kinds, "one permit per segment");
        assertLayout(t, 3, 3, 3);
        host.kinds.clear();
        t.maintain();
        t.maintain();
        assertEquals(List.of(), host.kinds, "the mapped fp32 segments are compact: nothing is changed again");
    }

    /** a mixed directory under graph.fp16=true without SQ8 restores into compact with codes on its fp32 segments only, and a relayout has nothing to change (#573) */
    @Test
    void aMixedDirectoryRestoresCompactWithoutCodesOnTheFp16Segments() throws IOException {
        TieredIndex before = tier(auto(), new Host());
        before.checkpoint(dir);
        add(before, 0, ROWS);
        before.sealNow();
        before.checkpoint(dir);
        before.close();
        TieredIndex.Config c = auto().withGraph(new GraphIndex.Params(M, 80, 100, 1.0f, false, 7L, 0, true, false));
        TieredIndex mid = track(TieredIndex.open(dir, c, new Host()));
        add(mid, ROWS, 2 * ROWS);
        mid.sealNow();
        mid.checkpoint(dir);
        mid.close();
        Host host = new Host();
        host.budget = 1_000_000;
        TieredIndex t = track(TieredIndex.open(dir, c, host));
        int segments = t.segmentCount();
        assertEquals(6, segments, "three fp32 segments and three fp16 ones");
        assertLayout(t, segments, 3, 3);
        host.kinds.clear();
        t.maintain();
        t.maintain();
        assertEquals(List.of(), host.kinds, "restore and relayout agree: nothing is changed");
        assertLayout(t, segments, 3, 3);
    }

    @Test
    void theDefaultLeavesTheChoiceToTheLibrary() {
        assertEquals(TieredIndex.VectorStorage.AUTO, TieredIndex.Config.defaults().vectorStorage());
        assertEquals(0, TieredIndex.Config.defaults().maxSegmentRows());
    }

    @Test
    void aBudgetThatShrinksAndGrowsChangesTheLayoutWithoutABuildOrAReopen() throws IOException {
        Host host = new Host();
        TieredIndex t = tier(auto(), host);
        t.checkpoint(dir);
        add(t, 0, ROWS);
        t.sealNow();
        t.delete(7);
        assertLayout(t, 3, 0, 0);
        assertEquals(0, MappedBuildTest.segmentFiles(dir).size(), "fp32 on the heap writes only at a checkpoint");
        long heapBytes = t.bytesHeld(),
            seals = t.stats().seals();

        // a twin that was built compact from the start
        TieredIndex twin = track(new TieredIndex(DIM, Metric.COSINE, config(TieredIndex.VectorStorage.MAPPED, true, 1000)));
        twin.checkpoint(other);
        add(twin, 0, ROWS);
        twin.sealNow();
        twin.delete(7);

        // a delete that arrives while a segment is being changed is carried over to the new one
        AtomicBoolean once = new AtomicBoolean();
        t.setSpillHook((step, file) -> {
            if (step == TieredIndex.SpillStep.MAPPED && once.compareAndSet(false, true)) {
                for (long id : new long[] { 100, 700, 1200 }) t.delete(id);
            }
        });
        host.kinds.clear();
        host.budget = below(ROWS);
        t.maintain();
        assertTrue(once.get(), "the segments were changed");
        for (long id : new long[] { 100, 700, 1200 }) twin.delete(id);
        assertLayout(t, 3, 3, 3);
        assertEquals(seals, t.stats().seals(), "no graph was built");
        assertEquals(0, t.stats().merges(), "no graph was built");
        assertEquals(List.of(HostEnv.BuildKind.MERGE, HostEnv.BuildKind.MERGE, HostEnv.BuildKind.MERGE), host.kinds, "one permit per segment");
        // 4 * dim bytes of fp32 per row go, dim + 12 bytes of codes come; the marks of the hidden rows take a little
        assertTrue(heapBytes - t.bytesHeld() >= ROWS * (3L * DIM - 12) - (64L << 10), "heap " + heapBytes + ", compact " + t.bytesHeld());
        assertEquals(answers(twin), answers(t), "the same graphs and codes as a compact build");
        List<Long> deleted = List.of(7L, 100L, 700L, 1200L);
        assertHolds(t, ROWS, deleted);

        // the directory opens in the layout of the budget of the open
        t.checkpoint(dir);
        List<String> compactAnswers = answers(t);
        t.close();
        TieredIndex small = track(TieredIndex.open(dir, auto(), host));
        assertLayout(small, 3, 3, 3);
        assertEquals(compactAnswers, answers(small));
        small.close();
        Host rich = new Host();
        TieredIndex large = track(TieredIndex.open(dir, auto(), rich));
        assertLayout(large, 3, 0, 0);
        assertHolds(large, ROWS, deleted);
        List<String> heapAnswers = answers(large);
        large.close();

        // and back while it runs, only with a quarter of the budget free
        TieredIndex again = track(TieredIndex.open(dir, auto(), host));
        long need = below(ROWS) + 1;
        host.budget = need + need / 10;
        again.maintain();
        assertLayout(again, 3, 3, 3);
        host.budget = (need / 3) * 4 + 64;
        again.maintain();
        assertLayout(again, 3, 0, 0);
        assertEquals(heapAnswers, answers(again), "back on the heap: the same answers as a directory read into the heap");
        assertHolds(again, ROWS, deleted);
        for (long id : deleted) again.add(id, vec(id));
        for (long id : deleted) again.delete(id);
        again.checkpoint(dir);
        again.close();
        TieredIndex last = track(TieredIndex.open(dir, auto(), rich));
        assertHolds(last, ROWS, deleted);
        // graph.sq8 is false: the heap segments that came back from the compact layout wrote their own files, so no codes are read on the reopen (#461)
        assertLayout(last, 3, 0, 0);
    }

    @ParameterizedTest
    @EnumSource(TieredIndex.MergeMode.class)
    void sealsAndMergesOfASmallBudgetBuildTheCompactLayout(TieredIndex.MergeMode mode) throws IOException {
        Host host = new Host();
        TieredIndex t = tier(auto().withMergeMode(mode), host);
        t.checkpoint(dir);
        TieredIndex twin = track(new TieredIndex(DIM, Metric.COSINE, config(TieredIndex.VectorStorage.MAPPED, true, 1000).withMergeMode(mode)));
        twin.checkpoint(other);
        for (int round = 0; round < 2; round++) {
            host.budget = Long.MAX_VALUE;
            add(t, round * 400L, (round + 1) * 400L); // the tail takes the rows while the budget is large
            add(twin, round * 400L, (round + 1) * 400L);
            host.budget = below(300);
            t.sealNow();
            twin.sealNow();
        }
        t.maintain(); // the first segment went back to the heap while the budget was large
        assertLayout(t, 2, 2, 2);
        for (long id = 0; id < 800; id += 2) {
            t.delete(id);
            twin.delete(id);
        }
        t.mergeNow();
        twin.mergeNow();
        assertLayout(t, 1, 1, 1);
        assertEquals(answers(twin), answers(t));
    }

    @Test
    void codesThatTheHostAsksForStayInBothLayouts() throws IOException {
        Host host = new Host();
        TieredIndex t = tier(config(TieredIndex.VectorStorage.AUTO, true, 1000), host);
        t.checkpoint(dir);
        add(t, 0, 800);
        t.sealNow();
        assertLayout(t, 2, 0, 2);
        host.budget = 2 * new Layout(true, false, false).tierBytes(800, CAP, DIM, M) - 1;
        t.maintain();
        assertLayout(t, 2, 2, 2);
        assertHolds(t, 800, List.of());
    }

    @Test
    void aTierWithoutADirectoryStaysOnTheHeapUntilItsFirstCheckpoint() throws IOException {
        Host host = new Host();
        host.budget = below(ROWS);
        TieredIndex t = tier(auto(), host);
        add(t, 0, ROWS);
        t.sealNow();
        assertEquals(0L, t.metrics().get("tiervec.segmentsMapped"));
        int segments = t.segmentCount();
        t.checkpoint(dir);
        assertLayout(t, segments, segments, segments);
        assertHolds(t, ROWS, List.of());
    }

    @Test
    void aRebuildTurnsCompactOnTheWayAndAsksAgainForEachPart() throws IOException {
        Host host = new Host();
        TieredIndex t = tier(auto(), host);
        t.checkpoint(dir);
        host.budget = below(2 * CAP); // the first part fits in fp32 on the heap, the second does not
        t.rebuildFrom(records(0, ROWS));
        assertLayout(t, 3, 3, 3);
        assertEquals(3, host.asked.size(), host.asked.toString());
        assertTrue(host.asked.get(2) > host.asked.get(1), "the permit counts the finished parts: " + host.asked);
        assertEquals(3, MappedBuildTest.segmentFiles(dir).size());
        assertHolds(t, ROWS, List.of());
    }

    @Test
    void aBudgetThatIsTooSmallRefusesARebuildAndAMergeAndLosesNothing() throws Exception {
        for (boolean directory : new boolean[] { false, true }) {
            Host host = new Host();
            TieredIndex t = tier(config(TieredIndex.VectorStorage.AUTO, false, 1), host);
            if (directory) t.checkpoint(dir);
            add(t, 0, 100);
            host.budget = 100_000;
            BuildRefusedException rebuild = assertThrows(BuildRefusedException.class, () -> t.rebuildFrom(records(0, ROWS)));
            assertTrue(rebuild.getMessage().matches("(?s).*it needs about \\d+ bytes, and 100000 are available.*"), rebuild.getMessage());
            assertEquals(!directory, rebuild.getMessage().contains("checkpoint into a directory"), rebuild.getMessage());
            assertHolds(t, 100, List.of());

            // writes and seals are never refused
            t.sealNow();
            add(t, 100, 200);
            t.sealNow();
            assertHolds(t, 200, List.of());
            BuildRefusedException merge = assertThrows(BuildRefusedException.class, t::mergeNow);
            assertTrue(merge.getMessage().contains("a merge of"), merge.getMessage());
            assertEquals(0, t.stats().merges());
            assertInstanceOf(BuildRefusedException.class, t.lastError(), "the background merge says why it waits");
            host.budget = Long.MAX_VALUE;
            t.mergeNow();
            assertEquals(1, t.segmentCount());
            assertHolds(t, 200, List.of());
        }
    }

    /** the codes-only mode has one layout, but it holds the same rows and the same fp32 input: AUTO still refuses what does not fit (#562) */
    @Test
    void aBudgetThatIsTooSmallRefusesACodesOnlyRebuildAndMergeToo() throws Exception {
        TieredIndex.Config only = config(TieredIndex.VectorStorage.AUTO, true, 1).withGraph(new GraphIndex.Params(M, 80, 100, 1.0f, true, 7L, 0, false, true));
        for (boolean directory : new boolean[] { false, true }) {
            Host host = new Host();
            TieredIndex t = tier(only, host);
            if (directory) t.checkpoint(dir);
            add(t, 0, 100);
            host.budget = 100_000;
            BuildRefusedException rebuild = assertThrows(BuildRefusedException.class, () -> t.rebuildFrom(records(0, ROWS)));
            assertTrue(rebuild.getMessage().matches("(?s).*it needs about \\d+ bytes, and 100000 are available.*"), rebuild.getMessage());
            assertHolds(t, 100, List.of());
            t.sealNow();
            add(t, 100, 200);
            t.sealNow();
            BuildRefusedException merge = assertThrows(BuildRefusedException.class, t::mergeNow);
            assertTrue(merge.getMessage().contains("a merge of"), merge.getMessage());
            host.budget = Long.MAX_VALUE;
            t.mergeNow();
            assertEquals(1, t.segmentCount());
        }
    }

    @Test
    void aSegmentWhoseFileCannotBeWrittenStaysOnTheHeapAndIsChangedLater() throws Exception {
        Host host = new Host();
        TieredIndex t = tier(auto(), host);
        t.checkpoint(dir);
        add(t, 0, CAP);
        host.budget = below(CAP); // compact is chosen, and fp32 on the heap still fits
        AtomicBoolean full = new AtomicBoolean(true);
        t.setSpillHook((step, file) -> {
            if (full.get() && step == TieredIndex.SpillStep.WRITTEN) throw new IOException("no space left, says the test");
        });
        t.sealNow();
        assertLayout(t, 1, 0, 0);
        assertInstanceOf(UncheckedIOException.class, t.lastError());
        assertTrue(t.stats().failures() >= 1);
        assertEquals(0, MappedBuildTest.segmentFiles(dir).size(), "the file of the failed write is gone");
        assertHolds(t, CAP, List.of());
        full.set(false);
        long end = System.nanoTime() + 60_000_000_000L;
        while (t.metrics().get("tiervec.segmentsMapped") == 0) {
            assertTrue(System.nanoTime() < end, "the change of layout is tried again");
            Thread.sleep(20);
            t.maintain();
        }
        assertLayout(t, 1, 1, 1);
        assertHolds(t, CAP, List.of());
    }

    @Test
    void theOtherTiersOfTheProcessLeaveLessRoom() {
        TieredIndex a = track(new TieredIndex(DIM, Metric.COSINE, auto()));
        TieredIndex b = track(new TieredIndex(DIM, Metric.COSINE, auto()));
        long before = b.memoryRoom();
        add(a, 0, 4000);
        long with = b.memoryRoom();
        assertTrue(with <= before - 4000L * 4 * DIM, "room " + before + " before, " + with + " beside 4,000 rows");
        a.close();
        assertTrue(b.memoryRoom() >= with + 4000L * 4 * DIM, "a closed tier holds nothing");
    }
}
