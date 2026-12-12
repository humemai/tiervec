package ai.humem.tiervec;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertTrue;

import org.junit.jupiter.api.Test;

/**
 * The task log of a tier (the arrays of {@link TieredIndex.Stats}) starts empty, grows with the tasks that finish, and stops at 4096 slots
 * (issue #227). {@code bytesHeld} counts what it holds.
 */
class TaskLogTest {
    private static final int DIM = 2, CAP = 4096, SLOT_BYTES = 4 + 4 + 8 + 8;

    @Test
    void theLogGrowsWithTheTasksUpToItsCapAndItsBytesAreCounted() {
        TieredIndex.Config cfg = TieredIndex.Config.defaults()
                .withTail(1_000_000, 0)
                .withMaxSegments(10_000)
                .withMergeTriggerRatio(0.0); // the ratio trigger of the default would merge the one-row segments
        try (TieredIndex t = new TieredIndex(DIM, Metric.L2, cfg)) {
            assertEquals(0, t.stats().taskKinds().length);
            long empty = t.bytesHeld();
            t.add(0, new float[] {0, 0});
            long oneRow = t.bytesHeld();
            t.sealNow();
            assertEquals(1, t.stats().taskKinds().length);
            assertTrue(oneRow > empty);
            for (int i = 1; i < CAP + 3; i++) {
                t.add(i, new float[] {i, 1});
                t.sealNow();
            }
            TieredIndex.Stats s = t.stats();
            assertEquals(CAP, s.taskKinds().length);
            assertEquals(CAP, s.taskStartNs().length);
            assertEquals(CAP, s.taskEndNs().length);
            assertEquals(CAP, s.taskRows().length);
            assertEquals(3, s.taskDropped());
            for (int i = 0; i < CAP; i++) { // every slot survived the growth of the arrays
                assertEquals(1, s.taskKinds()[i], "kind of slot " + i);
                assertEquals(1, s.taskRows()[i], "rows of slot " + i);
                assertTrue(s.taskEndNs()[i] - s.taskStartNs()[i] >= 0, "interval of slot " + i);
                if (i > 0) assertTrue(s.taskStartNs()[i] - s.taskEndNs()[i - 1] >= 0, "order of slot " + i);
            }
            long segments = t.bytesHeld();
            t.mergeNow(); // dropped from the full log; the segments become one
            assertEquals(4, t.stats().taskDropped());
            assertTrue(t.bytesHeld() < segments);
            assertTrue(t.bytesHeld() >= empty + (long) CAP * SLOT_BYTES, "a full log is counted: " + t.bytesHeld());
        }
    }
}
