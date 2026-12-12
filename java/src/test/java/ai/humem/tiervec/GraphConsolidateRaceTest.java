package ai.humem.tiervec;

import static org.junit.jupiter.api.Assertions.assertArrayEquals;
import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertNotNull;
import static org.junit.jupiter.api.Assertions.assertTrue;

import java.lang.reflect.Field;
import java.lang.reflect.Method;
import java.util.Arrays;
import java.util.SplittableRandom;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicInteger;
import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.Timeout;

/**
 * Regression test for issue #3, without any timing. consolidate() and seal() take a snapshot {@code hi = nextOrd.get()} and size bitsets and arrays
 * from it, then read the entry point again. A concurrent add can allocate an ordinal at or above {@code hi} and publish that node as the entry point
 * in between, so the node index falls past the end of the bitset. These tests build exactly that view without threads: a single-threaded index of N
 * nodes, then {@code nextOrd} is lowered to HI (a multiple of 64 below N, so the bitset of a pass covers 0..HI-1 and nothing more) and the entry
 * point is set to node N-1, which is what a pass sees when the node was allocated after its snapshot. The fields are private, so the test reaches
 * them by reflection; it compiles against the code before the fix and fails there with the same ArrayIndexOutOfBoundsException as the threaded program.
 */
class GraphConsolidateRaceTest {

    static final int DIM = 16,
        N = 200,
        HI = 128;

    static float[] vec(long id) {
        SplittableRandom r = new SplittableRandom(id * 0x9E3779B97F4A7C15L + 17);
        float[] v = new float[DIM];
        for (int i = 0; i < DIM; i++) v[i] = (float) (r.nextDouble() - 0.5);
        return v;
    }

    static GraphIndex build() {
        GraphIndex g = new GraphIndex(DIM, Metric.COSINE);
        for (int i = 0; i < N; i++) g.add(i, vec(i));
        assertEquals(N, g.ordinalsAllocated(), "single-threaded adds allocate the ordinals 0..N-1 in order");
        return g;
    }

    /** The view of a pass whose snapshot predates node N-1. Close it to restore the index. */
    static AutoCloseable lateEntry(GraphIndex g) throws Exception {
        Field nextOrdField = GraphIndex.class.getDeclaredField("nextOrd");
        Field entryField = GraphIndex.class.getDeclaredField("entry");
        nextOrdField.setAccessible(true);
        entryField.setAccessible(true);
        AtomicInteger nextOrd = (AtomicInteger) nextOrdField.get(g);
        GraphIndex.Entry old = (GraphIndex.Entry) entryField.get(g);
        assertNotNull(old, "a built index has an entry point");
        entryField.set(g, new GraphIndex.Entry(N - 1, old.level()));
        nextOrd.set(HI);
        return () -> {
            nextOrd.set(N);
            entryField.set(g, old);
        };
    }

    @Test
    void bitPastTheEndIsNotSet() throws Exception {
        Method bit = GraphIndex.class.getDeclaredMethod("bit", long[].class, int.class);
        bit.setAccessible(true);
        long[] b = new long[2]; // covers the indexes 0..127
        b[1] = 1L << 63; // index 127
        assertTrue((boolean) bit.invoke(null, b, 127));
        assertFalse((boolean) bit.invoke(null, b, 126));
        assertFalse((boolean) bit.invoke(null, b, 128), "the first index past the end is not set");
        assertFalse((boolean) bit.invoke(null, b, 100_000), "an index far past the end is not set");
        assertFalse((boolean) bit.invoke(null, new long[0], 0), "an empty bitset has nothing set");
    }

    @Test
    void consolidateWithTombstonesAndAnEntryPointFromAfterTheSnapshot() throws Exception {
        GraphIndex g = build();
        for (int i = 0; i < 20; i++) assertTrue(g.delete(i));
        assertEquals(20, g.tombstoneCount());
        int recycled;
        try (AutoCloseable restore = lateEntry(g)) {
            recycled = g.consolidate();
        }
        assertEquals(20, recycled, "every tombstone below the snapshot is recycled");
        assertEquals(0, g.tombstoneCount());
        assertEquals(N - 20, g.size());
        Hit[] hits = g.search(vec(100), 10, null, 200);
        assertEquals(10, hits.length);
        for (Hit h : hits) assertTrue(h.id() >= 20, "a deleted id " + h.id() + " was returned");
    }

    @Test
    void consolidateWithNothingToRemoveAndAnEntryPointFromAfterTheSnapshot() throws Exception {
        GraphIndex g = build();
        int recycled;
        try (AutoCloseable restore = lateEntry(g)) {
            recycled = g.consolidate();
        }
        assertEquals(0, recycled);
        assertEquals(N, g.size());
    }

    /** an index whose only row is deleted, so its entry point is a tombstone and a pass finds no node to replace it with */
    static GraphIndex oneDeletedRow() {
        GraphIndex g = new GraphIndex(DIM, Metric.COSINE);
        g.add(1, vec(1));
        assertTrue(g.delete(1));
        return g;
    }

    /** a walk answers a search for one hit, so this also says that the lists lead to the row */
    static void assertFound(GraphIndex g, long id) {
        Hit[] hits = g.search(vec(id), 1, null);
        assertEquals(1, hits.length, "the search for row " + id + " returns a hit, with " + g.size() + " live rows");
        assertEquals(id, hits[0].id());
    }

    /**
     * Issue #223: an add that ends after the pass has looked for a new entry point, and before the pass replaces the old one, left the index without an
     * entry point, so a search returned nothing. The add runs here between the two steps, on the thread of the pass.
     */
    @Test
    void rowAddedBetweenTheLookForAnEntryPointAndItsReplacementIsFound() {
        GraphIndex g = oneDeletedRow();
        g.hookBeforeEntryReplace = () -> g.add(2, vec(2));
        assertEquals(1, g.consolidate());
        g.hookBeforeEntryReplace = null;
        assertEquals(1, g.size());
        assertFound(g, 2);
        g.add(3, vec(3));
        assertFound(g, 2);
        assertFound(g, 3);
    }

    /** the other order (issue #223): the add reads the deleted entry point, and publishes its node after the pass has replaced it */
    @Test
    @Timeout(60)
    void rowWhoseAddEndsAfterTheEntryPointWasReplacedIsFound() throws Exception {
        GraphIndex g = oneDeletedRow();
        CountDownLatch paused = new CountDownLatch(1),
            resume = new CountDownLatch(1);
        g.hookBeforeLive = () -> {
            paused.countDown();
            try {
                assertTrue(resume.await(30, TimeUnit.SECONDS));
            } catch (InterruptedException e) {
                throw new AssertionError(e);
            }
        };
        Thread adder = new Thread(() -> g.add(2, vec(2)));
        adder.start();
        assertTrue(paused.await(30, TimeUnit.SECONDS));
        g.hookBeforeLive = null;
        Thread pass = new Thread(g::consolidate);
        pass.start();
        // the only timed wait of a pass is its grace period: it has replaced the entry point and now waits for the add that started before it
        while (pass.getState() != Thread.State.TIMED_WAITING) {
            assertTrue(pass.isAlive(), "the pass waits for the add");
            Thread.onSpinWait();
        }
        resume.countDown();
        adder.join();
        pass.join();
        assertEquals(1, g.size());
        assertFound(g, 2);
        g.add(3, vec(3));
        assertFound(g, 2);
        assertFound(g, 3);
    }

    /**
     * Both orders again for an add whose walk does find a live row, which is deleted before the add publishes its node. Row 1 is the deleted
     * entry point, row 2 the row that the walk finds, row 3 the row of the paused add.
     */
    private void rowThatLosesTheRowItsWalkFound(boolean addEndsInsideThePass) throws Exception {
        GraphIndex g = new GraphIndex(4, Metric.COSINE);
        g.add(1, vec4(1));
        g.add(2, vec4(2));
        assertTrue(g.delete(1));
        CountDownLatch paused = new CountDownLatch(1),
            resume = new CountDownLatch(1);
        g.hookBeforeLive = () -> {
            paused.countDown();
            try {
                assertTrue(resume.await(30, TimeUnit.SECONDS));
            } catch (InterruptedException e) {
                throw new AssertionError(e);
            }
        };
        Thread adder = new Thread(() -> g.add(3, vec4(3)));
        adder.start();
        assertTrue(paused.await(30, TimeUnit.SECONDS));
        g.hookBeforeLive = null;
        assertTrue(g.delete(2));
        if (addEndsInsideThePass) {
            // the add ends between the look for a new entry point, which finds none, and the replacement
            g.hookBeforeEntryReplace = () -> {
                resume.countDown();
                try {
                    adder.join();
                } catch (InterruptedException e) {
                    throw new AssertionError(e);
                }
            };
            assertEquals(2, g.consolidate());
        } else {
            Thread pass = new Thread(g::consolidate);
            pass.start();
            while (pass.getState() != Thread.State.TIMED_WAITING) {
                assertTrue(pass.isAlive(), "the pass waits for the add");
                Thread.onSpinWait();
            }
            resume.countDown();
            adder.join();
            pass.join();
        }
        assertEquals(1, g.size());
        assertArrayEquals(
            new long[] { 3 },
            Arrays.stream(g.search(vec4(3), 1, null))
                .mapToLong(Hit::id)
                .toArray()
        );
    }

    static float[] vec4(int id) {
        float[] v = new float[4];
        v[id] = 1;
        return v;
    }

    @Test
    @Timeout(60)
    void rowThatLosesItsNeighborAndEndsInsideThePassIsFound() throws Exception {
        rowThatLosesTheRowItsWalkFound(true);
    }

    @Test
    @Timeout(60)
    void rowThatLosesItsNeighborAndEndsAfterThePassReplacedTheEntryIsFound() throws Exception {
        rowThatLosesTheRowItsWalkFound(false);
    }

    @Test
    void sealWithAnEntryPointFromAfterTheSnapshot() throws Exception {
        GraphIndex g = build();
        SealedGraph sg;
        try (AutoCloseable restore = lateEntry(g)) {
            sg = g.seal();
        }
        assertEquals(HI, sg.size(), "the sealed graph holds the nodes below the snapshot");
        Hit[] hits = sg.search(vec(10), 5, null);
        assertEquals(5, hits.length);
    }
}
