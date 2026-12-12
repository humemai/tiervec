package ai.humem.tiervec;

import static ai.humem.tiervec.SegmentTestSupport.vectors;
import static org.junit.jupiter.api.Assertions.assertArrayEquals;
import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertTrue;

import java.io.IOException;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.HashSet;
import java.util.List;
import java.util.Set;
import org.junit.jupiter.api.AfterEach;
import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.io.TempDir;
import org.junit.jupiter.params.ParameterizedTest;
import org.junit.jupiter.params.provider.EnumSource;
import org.junit.jupiter.params.provider.ValueSource;

/**
 * The tail holds each vector once (#365, gate 3 of #331): the flat index of the tail is the only copy, and a seal, a checkpoint, and a rebuild read
 * the rows back from its slots. The slots come in chunks that start at 8, so a tail of 20 rows owns 24 slots.
 */
class TailHeldOnceTest {
    static final int DIM = 16;

    @TempDir
    Path dir;

    private final List<TieredIndex> opened = new ArrayList<>();

    @AfterEach
    void closeAll() {
        for (TieredIndex t : opened) t.close();
    }

    private TieredIndex track(TieredIndex t) {
        opened.add(t);
        return t;
    }

    static TieredIndex.Config cfg(int smallLimit) {
        return new TieredIndex.Config(
                        1_000_000,
                        0L,
                        smallLimit,
                        8,
                        4,
                        0.3,
                        0,
                        4,
                        Quant.NONE,
                        GraphIndex.Params.defaults().withEfConstruction(64),
                        1)
                .withVectorStorage(TestReaders.storage);
    }

    // ---- the chunks of the slot store

    @Test
    void chunksStartAtEightSlotsAndCoverEverySlotOnce() {
        assertEquals(8, FlatIndex.capOf(0));
        assertEquals(16, FlatIndex.capOf(1));
        assertEquals(4096, FlatIndex.capOf(9));
        assertEquals(4096, FlatIndex.capOf(10));
        int next = 0;
        for (int ci = 0; ci < 40; ci++) {
            assertEquals(next, FlatIndex.startOf(ci), "start of chunk " + ci);
            for (int s : new int[] {next, next + FlatIndex.capOf(ci) / 2, next + FlatIndex.capOf(ci) - 1}) {
                assertEquals(ci, FlatIndex.chunkOf(s), "chunk of slot " + s);
            }
            next += FlatIndex.capOf(ci);
        }
    }

    @ParameterizedTest
    @EnumSource(Quant.class)
    void aSmallFlatIndexOwnsOnlyTheSlotsItNeeds(Quant q) {
        for (Sq8Kernel k : q == Quant.SQ8 ? Sq8Kernel.values() : new Sq8Kernel[] {Sq8Kernel.DEFAULT}) {
            FlatIndex f = new FlatIndex(DIM, Metric.L2, q, 0, k);
            long empty = f.bytesHeld();
            float[][] data = vectors(20, DIM, 7);
            for (int i = 0; i < 20; i++) f.add(i, data[i]);
            long twentyRows = f.bytesHeld() - empty;
            long perSlot = 8L
                    + 8
                    + 4L * DIM
                    + (q == Quant.SQ8 ? DIM + 8 : 0)
                    + (q == Quant.BINARY ? 8L * ((DIM + 63) / 64) : 0);
            // 8 + 16 slots, not the 64 of the old first chunk: the arrays of the slots, and a few small objects and map
            // entries
            assertTrue(twentyRows < 24 * perSlot + 4_000, q + " " + k + ": " + twentyRows + " bytes for 20 rows");
            Hit[] top = f.search(data[3], 1, null);
            assertEquals(3, top[0].id(), q + " " + k);
        }
    }

    // ---- gate 3, as the tier counts its bytes: 1.25 x raw + 64 KiB

    @ParameterizedTest
    @ValueSource(ints = {20, 200})
    void aTailOfTheGateSizesHoldsAtMostTheBarOfGate3(int rows) {
        for (int dim : new int[] {768, 1536}) {
            TieredIndex t = track(new TieredIndex(dim, Metric.COSINE, TieredIndex.Config.defaults()));
            float[][] data = vectors(rows, dim, 365);
            for (int i = 0; i < rows; i++) t.add(1000 + i, data[i]);
            assertEquals(rows, t.pendingTail());
            long raw = (long) rows * dim * 4;
            long bar = (long) (1.25 * raw) + 64 * 1024;
            assertTrue(
                    t.bytesHeld() <= bar,
                    rows + " rows, " + dim + " dims: bytesHeld " + t.bytesHeld() + " is above " + bar);
            assertTrue(t.bytesHeld() >= raw, "the rows are there");
        }
    }

    // ---- a seal reads the rows back from the slots

    @ParameterizedTest
    @EnumSource(value = Metric.class)
    void aSealBuildsFromTheSlotsAndKeepsEveryRow(Metric metric) {
        int n = 60;
        float[][] data = vectors(n, DIM, 11);
        TieredIndex t = track(new TieredIndex(DIM, metric, cfg(10)));
        for (int i = 0; i < n; i++) t.add(100 + i, data[i]);
        Hit[][] before = new Hit[n][];
        for (int i = 0; i < n; i++) before[i] = t.search(data[i], 10, null);
        t.sealNow();
        assertEquals(0, t.pendingTail());
        assertEquals(1, t.segmentCount());
        assertEquals(n, t.size());
        for (int i = 0; i < n; i++) {
            Hit[] after = t.search(data[i], 10, null);
            assertEquals(100 + i, after[0].id(), "row " + i + " is its own nearest after the seal");
            assertEquals(before[i].length, after.length);
            for (int j = 0; j < after.length; j++) {
                assertEquals(before[i][j].id(), after[j].id(), "row " + i + " rank " + j);
                assertEquals(before[i][j].score(), after[j].score(), 1e-5f, "row " + i + " rank " + j);
            }
        }
    }

    @Test
    void aSealAfterDeletesAndReplacesHoldsTheLiveRowsUnderTheirNewestVector() {
        int n = 80;
        float[][] data = vectors(n, DIM, 12);
        float[][] other = vectors(n, DIM, 13);
        TieredIndex t = track(new TieredIndex(DIM, Metric.L2, cfg(10)));
        for (int i = 0; i < n; i++) t.add(100 + i, data[i]);
        Set<Long> gone = new HashSet<>();
        for (int i = 0; i < n; i += 3) {
            t.delete(100 + i);
            gone.add(100L + i);
        }
        for (int i = 1;
                i < n;
                i += 5) { // a replaced id: its first slot is dead, the second is live (the ones that were deleted
            // come back)
            t.add(100 + i, other[i]);
            gone.remove(100L + i);
        }
        t.add(100, other[0]); // a deleted id that is added again
        gone.remove(100L);
        long live = n - gone.size();
        assertEquals(live, t.size());

        t.sealNow();
        assertEquals(0, t.pendingTail());
        assertEquals(live, t.size());
        for (int i = 0; i < n; i++) {
            long id = 100 + i;
            float[] want = i == 0 || (i % 5 == 1) ? other[i] : data[i];
            Hit[] r = t.search(want, 1, x -> x == id);
            if (gone.contains(id)) {
                assertEquals(0, r.length, "id " + id + " was deleted and is back");
            } else {
                assertEquals(1, r.length, "id " + id);
                assertEquals(
                        TierT.score(Metric.L2, want, want), r[0].score(), 1e-4f, "id " + id + " holds another vector");
            }
        }
        Hit[] all = t.search(data[3], n, null);
        for (Hit h : all) assertFalse(gone.contains(h.id()), "id " + h.id() + " was deleted and is returned");
    }

    // ---- checkpoint and open: the tail is read back from the slots and written once

    @ParameterizedTest
    @EnumSource(value = Metric.class)
    void aCheckpointedTailComesBackWithTheSameAnswers(Metric metric) throws IOException {
        int n = 50;
        float[][] data = vectors(n, DIM, 14);
        float[][] queries = vectors(20, DIM, 15);
        TieredIndex t = track(new TieredIndex(DIM, metric, cfg(1_000)));
        for (int i = 0; i < n; i++) t.add(100 + i, data[i]);
        t.delete(105);
        t.add(110, data[0]); // a replaced id
        t.checkpoint(dir);
        assertEquals(n - 1, t.pendingTail());
        Hit[][] want = new Hit[queries.length][];
        for (int i = 0; i < queries.length; i++) want[i] = t.search(queries[i], 10, null);
        t.close();

        TieredIndex u = track(TieredIndex.open(dir, cfg(1_000)));
        assertEquals(n - 1, u.size());
        assertEquals(n - 1, u.pendingTail());
        for (int i = 0; i < queries.length; i++) {
            Hit[] got = u.search(queries[i], 10, null);
            assertEquals(want[i].length, got.length);
            for (int j = 0; j < got.length; j++) {
                assertEquals(want[i][j].id(), got[j].id(), "query " + i + " rank " + j);
                assertEquals(want[i][j].score(), got[j].score(), 1e-5f, "query " + i + " rank " + j);
            }
        }
        assertEquals(0, u.search(data[5], n, x -> x == 105).length, "the deleted id is back");
        // the reopened tail checkpoints again, to the same rows
        Path second = dir.resolve("again");
        u.checkpoint(second);
        TieredIndex v = track(TieredIndex.open(second, cfg(1_000)));
        assertEquals(n - 1, v.size());
        assertArrayEquals(u.search(queries[0], 10, null), v.search(queries[0], 10, null));
    }
}
