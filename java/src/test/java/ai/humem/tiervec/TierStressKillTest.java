package ai.humem.tiervec;

import static ai.humem.tiervec.TierStressModel.ID_STRIDE;
import static ai.humem.tiervec.TierStressModel.OPEN;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertNotNull;
import static org.junit.jupiter.api.Assertions.assertNull;
import static org.junit.jupiter.api.Assertions.assertTrue;

import ai.humem.tiervec.TierStressModel.Entry;
import ai.humem.tiervec.TierStressModel.Op;
import ai.humem.tiervec.TierStressModel.Version;
import java.nio.file.Path;
import java.util.List;
import java.util.Map;
import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.io.TempDir;
import org.junit.jupiter.params.ParameterizedTest;
import org.junit.jupiter.params.provider.EnumSource;

/**
 * The short run of the crash stress test ({@link TierStress}, issue #60): in each mode one directory lives through a few kills of a JVM that
 * writes, searches, checkpoints, seals, and merges from many threads. The long run, with many seeds, is {@link TierStressKillLongTest}.
 * The other two tests show that the checks refuse what they are there to refuse.
 */
class TierStressKillTest {
    static final int LIVES = 10;
    static final int DELAY_MS = 400;

    @TempDir
    Path dir;

    @ParameterizedTest(name = "{0}")
    @EnumSource(TierStressModel.Mode.class)
    void aLoadOfManyThreadsRecoversFromKills(TierStressModel.Mode mode) throws Exception {
        TierStress.Report report = TierStress.run(
                new TierStress.Options(mode, mode == TierStressModel.Mode.TIER ? 1 : 2, LIVES, DELAY_MS, 0),
                dir,
                new TierStress.Report());
        System.out.println("STRESS " + mode + " " + report);
        assertTrue(
                report.calls > 0 && report.searches > 0 && report.checkpoints > 0 && report.generations > 0,
                "the children did too little: " + report);
    }

    private static final long A = 0, B = ID_STRIDE, C = ID_STRIDE + 1;

    /** writer 0 adds A, replaces it, and deletes it; writer 1 adds B, then adds C and deletes B in one batch; the stamps interleave */
    private static final List<List<Entry>> WRITERS = List.of(
            List.of(new Entry(Op.add(A, 1), 1, 2), new Entry(Op.add(A, 2), 5, 6), new Entry(Op.delete(A), 9, 10)),
            List.of(
                    new Entry(Op.add(B, 3), 3, 4),
                    new Entry(new Op('b', new long[] {C}, new long[] {4}, new long[] {B}), 7, 8)));

    private static String cut(Map<Long, Long> found, Entry... checkpoints) {
        return TierStressModel.checkCut(Map.of(), WRITERS, found, List.of(checkpoints));
    }

    @Test
    void theCutCheckTakesOneMomentAndRefusesTheRest() {
        Entry after = new Entry(null, 11, 12);
        Entry running = new Entry(null, 0, OPEN);
        // the state after everything, with a checkpoint after everything
        assertNull(cut(Map.of(C, 4L), after));
        // moments inside a checkpoint that was running at the kill: before any call, after the second add of A and the
        // add of B, and so on
        assertNull(cut(Map.of(), running));
        assertNull(cut(Map.of(A, 2L, B, 3L), running));
        assertNull(cut(Map.of(A, 2L, C, 4L), running));
        // no checkpoint: the base and nothing else
        assertNull(cut(Map.of()));
        assertNotNull(cut(Map.of(A, 1L)));
        // an acknowledged and persisted write is missing
        assertNotNull(cut(Map.of(), after));
        // a deleted id has come back, with its last version and with an older one
        assertNotNull(cut(Map.of(A, 2L, C, 4L), after));
        assertNotNull(cut(Map.of(B, 3L, C, 4L), after));
        // a version that nobody wrote, and an id of no writer
        assertNotNull(cut(Map.of(C, 5L), after));
        assertNotNull(cut(Map.of(C, 4L, 7 * ID_STRIDE, 1L), after));
        // half a batch
        assertNotNull(cut(Map.of(B, 3L, C, 4L), running));
        // each writer fits some moment, but not the same one: the batch (started at 7) without the replace that had
        // returned at 6
        assertNotNull(cut(Map.of(A, 1L, C, 4L), running));
        // more than the last checkpoint can hold: it returned at 4, before the replace of A started
        assertNotNull(cut(Map.of(A, 2L, B, 3L), new Entry(null, 0, 4)));
        assertNull(cut(Map.of(A, 1L, B, 3L), new Entry(null, 0, 5)));
        // less than a checkpoint that returned holds, although a later one was running at the kill
        assertNotNull(cut(Map.of(), new Entry(null, 5, 6), new Entry(null, 7, OPEN)));
    }

    @Test
    void aReaderMayNotSeeARemovedVersion() {
        Metric m = Metric.L2;
        float[] q = TierT.vec(1, 1, 8);
        java.util.function.LongFunction<float[]> vectors = ver -> TierT.vec(2, ver, 8);
        float one = TierT.score(m, q, vectors.apply(1)), two = TierT.score(m, q, vectors.apply(2));
        Version first = new Version(1, 10, null);
        first.writeEnd = 11;
        first.goneStart = 20; // replaced by a call that ran from 20 to 21
        first.goneEnd = 21;
        Version second = new Version(2, 20, first);
        second.writeEnd = 21;
        // a search that ran beside the replace may return either
        assertTrue(Version.explains(second, m, q, vectors, one, 15, 25));
        assertTrue(Version.explains(second, m, q, vectors, two, 15, 25));
        // a search that started after it returned may not return the old one
        assertFalse(Version.explains(second, m, q, vectors, one, 22, 25));
        // a search that ended before it started may not return the new one
        assertFalse(Version.explains(second, m, q, vectors, two, 12, 19));
        assertFalse(Version.explains(second, m, q, vectors, one + 1, 15, 25));
        assertTrue(Version.thereThroughout(second, 12, 19));
        assertTrue(Version.thereThroughout(second, 22, 25));
        assertFalse(Version.thereThroughout(second, 15, 25));
        second.goneStart = 30;
        second.goneEnd = 31;
        assertFalse(Version.explains(second, m, q, vectors, two, 32, 35), "deleted before the search started");
        assertFalse(Version.explains(second, m, q, vectors, one, 32, 35), "deleted before the search started");
        assertFalse(Version.thereThroughout(second, 32, 35));
    }
}
