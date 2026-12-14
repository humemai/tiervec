package ai.humem.tiervec;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertNull;
import static org.junit.jupiter.api.Assertions.assertTrue;

import java.nio.file.Path;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.Random;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.Semaphore;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicInteger;
import java.util.concurrent.atomic.AtomicReference;
import java.util.concurrent.locks.LockSupport;
import org.junit.jupiter.api.AfterEach;
import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.Timeout;
import org.junit.jupiter.api.io.TempDir;

/**
 * The tail is sealed while a large merge runs, by a thread of that merge (issue #216), so that an add does not wait for the end of the merge.
 * Most tests hold the merge at the places where it looks at the tail (the merge hook), write, and then let it look once. With one build
 * thread and no merge rate that is a fixed sequence: look, perhaps a seal, 64 inserts, look. No test here measures a time.
 *
 * <p>The later tests are about the fold: the merge that takes the segments sealed beside a merge, when no other rule picks one.
 */
@Timeout(value = 3, unit = TimeUnit.MINUTES, threadMode = Timeout.ThreadMode.SEPARATE_THREAD)
class TierSealBesideMergeTest {

    private static final int DIM = 16;
    private static final int TAIL = 100;
    private static final int HARD = 4 * TAIL; // hardTailFactor x tailLimit
    private static final int HALF = HARD / 2; // a merge seals the tail from here on
    private static final int BASE = 3000; // the rows of the large segment

    @TempDir
    Path dir;

    private final List<TieredIndex> opened = new ArrayList<>();
    private final List<Gate> gates = new ArrayList<>();
    /** what the tier must hold: the vector of every live id, and null for an id that was deleted */
    private final Map<Long, float[]> model = new HashMap<>();
    private long nextVector;

    @AfterEach
    void closeAll() {
        for (Gate g : gates) g.openForGood(); // a failed test must not leave a merge held, or close would wait for it
        for (TieredIndex t : opened) t.close();
    }

    /** holds a thread of the merge at its next look at the tail, and lets it go on one look at a time */
    private final class Gate implements Runnable {

        private final Semaphore arrived = new Semaphore(0),
            go = new Semaphore(0);
        private volatile boolean open;

        Gate() {
            gates.add(this);
        }

        @Override
        public void run() {
            if (open) return;
            arrived.release();
            go.acquireUninterruptibly();
        }

        void await() throws InterruptedException {
            assertTrue(arrived.tryAcquire(60, TimeUnit.SECONDS), "the merge did not come to a look at the tail");
        }

        /** lets the held thread do its look (and the seal, when one is due) and its inserts, until it is held at the next look */
        void step() throws InterruptedException {
            go.release();
            await();
        }

        void openForGood() {
            open = true;
            go.release(1_000_000);
        }
    }

    private static TieredIndex.Config cfg(int maxSegments, int buildThreads) {
        return new TieredIndex.Config(TAIL, 0L, 50, maxSegments, 4, 0.9, 0, 4, Quant.NONE, GraphIndex.Params.defaults().withEfConstruction(64), buildThreads);
    }

    private TieredIndex tier(TieredIndex.Config c, HostEnv env) {
        TieredIndex t = new TieredIndex(DIM, Metric.L2, c, env);
        opened.add(t);
        return t;
    }

    private float[] fresh() {
        return TierT.vec(216, nextVector++, DIM);
    }

    private void add(TieredIndex t, long id) {
        float[] v = fresh();
        t.add(id, v);
        model.put(id, v);
    }

    private void delete(TieredIndex t, long id) {
        t.delete(id);
        model.put(id, null);
    }

    /** adds the ids from..to-1, each only when the tail has room at once: an add that would have to wait fails the test */
    private void addWithoutWaiting(TieredIndex t, long from, long to) {
        for (long id = from; id < to; id++) {
            assertTrue(t.awaitCapacity(System.nanoTime()), "the tail is full before the add of id " + id);
            add(t, id);
        }
    }

    private void largeSegment(TieredIndex t) {
        List<TieredIndex.IdVector> records = new ArrayList<>();
        for (long id = 0; id < BASE; id++) {
            float[] v = fresh();
            records.add(new TieredIndex.IdVector(id, v));
            model.put(id, v);
        }
        t.rebuildFrom(records);
    }

    /** a large segment and a small one with maxSegments 1: the worker starts a merge of both, which the gate holds at its first look */
    private Gate heldLargeMerge(TieredIndex t) throws InterruptedException {
        largeSegment(t);
        Gate gate = new Gate();
        t.setMergeHook(gate);
        for (long id = BASE; id < BASE + TAIL; id++) add(t, id);
        gate.await();
        assertEquals(2, t.segmentCount());
        assertEquals(0, t.pendingTail());
        return gate;
    }

    /** whether the tier shows exactly what the model holds: a search for one id is exact, and the vector of the id scores as itself */
    private void checkModel(TieredIndex t, String when) {
        float[] probe = fresh();
        int live = 0;
        for (Map.Entry<Long, float[]> e : model.entrySet()) {
            long id = e.getKey();
            float[] v = e.getValue();
            Hit[] h = t.search(v != null ? v : probe, 2, x -> x == id);
            if (v == null) {
                assertEquals(0, h.length, when + ": the deleted id " + id + " is found");
            } else {
                live++;
                assertEquals(1, h.length, when + ": id " + id);
                assertEquals(self(v), h[0].score(), 1e-6f, when + ": id " + id + " answers with another vector");
            }
        }
        assertEquals(live, t.size(), when + ": the number of live ids");
    }

    /** the score of a vector against itself */
    private static float self(float[] v) {
        FlatIndex f = new FlatIndex(DIM, Metric.L2, Quant.NONE);
        f.add(1, v);
        return f.search(v, 1, null)[0].score();
    }

    @Test
    void writersDoNotWaitWhileALargeMergeIsHeld() throws Exception {
        TieredIndex t = tier(cfg(1, 1), HostEnv.standalone());
        Gate gate = heldLargeMerge(t);
        long id = BASE + TAIL;
        long seals = t.stats().seals();

        addWithoutWaiting(t, id, (id += HALF - 1));
        gate.step();
        assertEquals(seals, t.stats().seals(), "a tail below half of the hard limit is left alone");
        addWithoutWaiting(t, id, (id += 1));
        gate.step();
        assertEquals(++seals, t.stats().seals(), "a tail at half of the hard limit is sealed beside the merge");
        assertEquals(0, t.pendingTail());

        for (int round = 0; round < 10; round++) {
            addWithoutWaiting(t, id, (id += HALF + 20));
            gate.step();
            assertEquals(++seals, t.stats().seals(), "round " + round);
        }
        assertTrue(id - BASE - TAIL > 5 * HARD, "far more rows than the tail may hold were added during one merge");
        assertEquals(2, t.activity(), "the merge is still what runs");
        assertEquals(0, t.stats().backpressureWaits());
        assertTrue(t.stats().merges() > 0, "the small segments were merged beside the held merge (#560)");
        assertTrue(t.segmentCount() < 2 + 11, "fewer segments than seals: " + t.segmentCount());
        checkModel(t, "beside the held merge");

        gate.openForGood();
        assertTrue(t.awaitIdle(60_000));
        assertEquals(1, t.segmentCount(), "the next merge takes the segments that were sealed beside the first");
        assertEquals(0, t.stats().failures());
        checkModel(t, "after the merges");
    }

    /** #560: during a long merge the segments sealed beside it do not pile up; on the old code this ends with 11 of them */
    @Test
    void theSmallSegmentsSealedBesideAMergeStayWithinMaxSegments() throws Exception {
        TieredIndex t = tier(cfg(1, 1), HostEnv.standalone());
        Gate gate = heldLargeMerge(t);
        long id = BASE + TAIL;
        int most = 0;
        for (int round = 0; round < 12; round++) {
            addWithoutWaiting(t, id, (id += HALF + 20));
            gate.step();
            int small = 0;
            for (int rows : t.sealedBesideSizes()) if (rows <= 2 * HARD) small++;
            most = Math.max(most, small);
            assertTrue(small <= 1, "round " + round + ": " + small + " small segments sealed beside the merge, maxSegments is 1");
        }
        assertTrue(most >= 1, "seals did run beside the merge");
        assertEquals(2, t.activity(), "the merge is still what runs");
        assertEquals(0, t.stats().backpressureWaits());
        checkModel(t, "beside the held merge, merged small");
    }

    @Test
    void deletesAndReusedIdsSurviveASealBesideAMergeAndItsSwap() throws Exception {
        TieredIndex t = tier(cfg(1, 1), HostEnv.standalone());
        Gate gate = heldLargeMerge(t);
        // rows of the inputs of the merge: deleted, replaced, and deleted and used again, the last two now in the tail
        for (long id = 0; id < 20; id++) delete(t, id);
        for (long id = 20; id < 40; id++) add(t, id);
        for (long id = 40; id < 60; id++) {
            delete(t, id);
            add(t, id);
        }
        long next = BASE + TAIL;
        addWithoutWaiting(t, next, (next += HALF));

        // while the seal beside the merge builds: writes to rows of its frozen tail, to rows of the merge inputs, and to deleted ids
        AtomicReference<String> sealer = new AtomicReference<>();
        t.setSealHooks(() -> {
            if (!sealer.compareAndSet(null, Thread.currentThread().getName())) return;
            for (long id = 20; id < 25; id++) delete(t, id); // frozen: deleted
            for (long id = 25; id < 30; id++) add(t, id); // frozen: replaced
            for (long id = 40; id < 45; id++) {
                // frozen: deleted and used again
                delete(t, id);
                add(t, id);
            }
            for (long id = 60; id < 65; id++) delete(t, id); // input: deleted
            for (long id = 0; id < 5; id++) add(t, id); // deleted before the seal: used again
            checkModel(t, "while the seal beside the merge builds");
        }, null);
        long seals = t.stats().seals();
        gate.step();
        t.setSealHooks(null, null);
        assertEquals("tiered-worker", sealer.get(), "one build thread: the worker itself seals, between two inserts of the merge");
        assertEquals(seals + 1, t.stats().seals());
        checkModel(t, "after the seal beside the merge");

        // writes to rows of the segment that was sealed beside the merge, then a second one
        for (long id = 30; id < 35; id++) delete(t, id);
        for (long id = 35; id < 38; id++) add(t, id);
        for (long id = 5; id < 8; id++) add(t, id);
        addWithoutWaiting(t, next, (next += HALF));
        gate.step();
        assertEquals(seals + 2, t.stats().seals());
        for (long id = 38; id < 40; id++) delete(t, id);
        checkModel(t, "after the second seal beside the merge");

        // a search that began before the swap answers from its version, whatever is written and published while it scans
        float[] before = model.get(100L);
        CountDownLatch inSearch = new CountDownLatch(1),
            mayScan = new CountDownLatch(1);
        AtomicReference<Hit[]> seen = new AtomicReference<>();
        Thread reader = new Thread(() ->
            seen.set(
                t.search(before, 1, x -> {
                    inSearch.countDown();
                    try {
                        mayScan.await();
                    } catch (InterruptedException e) {
                        throw new IllegalStateException(e);
                    }
                    return x == 100L;
                })
            )
        );
        reader.start();
        assertTrue(inSearch.await(60, TimeUnit.SECONDS));
        delete(t, 100L);
        gate.openForGood();
        assertTrue(t.awaitIdle(60_000));
        mayScan.countDown();
        reader.join(60_000);
        assertEquals(1, seen.get().length, "the search began before the delete");
        assertEquals(self(before), seen.get()[0].score(), 1e-6f);

        assertEquals(1, t.segmentCount());
        assertEquals(0, t.stats().failures());
        checkModel(t, "after the swaps");
        t.checkpoint(dir);
        t.close();
        TieredIndex again = TieredIndex.open(dir, cfg(1, 1));
        opened.add(again);
        checkModel(again, "reopened");
    }

    @Test
    void aMergeLetsOnlyAboutItsOwnRowsBeSealedBesideIt() throws Exception {
        TieredIndex t = tier(cfg(1, 1), HostEnv.standalone());
        for (long id = 0; id < TAIL; id++) add(t, id);
        assertTrue(t.awaitIdle(60_000));
        Gate gate = new Gate();
        t.setMergeHook(gate);
        for (long id = TAIL; id < 2 * TAIL; id++) add(t, id);
        gate.await(); // a merge of 200 rows
        long next = 2 * TAIL;
        long seals = t.stats().seals();
        addWithoutWaiting(t, next, (next += HALF));
        gate.step();
        assertEquals(seals + 1, t.stats().seals(), "the first one: nothing was sealed beside this merge before");
        addWithoutWaiting(t, next, (next += HARD));
        gate.step();
        assertEquals(seals + 1, t.stats().seals(), "200 rows were sealed beside a merge of 200 rows: no more");
        assertFalse(t.awaitCapacity(System.nanoTime()), "so a writer that is faster than the merge waits again");
        gate.openForGood();
        assertTrue(t.awaitIdle(60_000));
        assertTrue(t.awaitCapacity(System.nanoTime()));
        checkModel(t, "after the merges");
    }

    @Test
    void aCallOfMergeNowSealsNothingBesideIt() {
        TieredIndex t = tier(cfg(8, 1), HostEnv.standalone());
        for (int s = 0; s < 2; s++) {
            for (long id = s * 50L; id < s * 50L + 50; id++) add(t, id);
            t.sealNow();
        }
        AtomicInteger looks = new AtomicInteger();
        t.setMergeHook(looks::incrementAndGet);
        t.mergeNow();
        assertEquals(1, t.segmentCount());
        assertEquals(0, looks.get());
        checkModel(t, "after mergeNow");
    }

    @Test
    void aFailedSealBesideAMergeLeavesTheMergeToFinish() throws Exception {
        TieredIndex t = tier(cfg(1, 1), HostEnv.standalone());
        Gate gate = heldLargeMerge(t);
        long next = BASE + TAIL;
        addWithoutWaiting(t, next, (next += HALF));
        t.setSealHooks(() -> {
            throw new IllegalStateException("injected");
        }, null);
        long seals = t.stats().seals();
        gate.step();
        t.setSealHooks(null, null);
        assertEquals(seals, t.stats().seals());
        assertEquals(1, t.stats().failures());
        assertEquals("injected", t.lastError().getMessage());
        assertEquals(HALF, t.pendingTail(), "the frozen tail keeps its rows");
        checkModel(t, "after the failed seal");
        addWithoutWaiting(t, next, (next += HALF));
        gate.step();
        assertEquals(seals, t.stats().seals(), "this merge tries no further seal");
        gate.openForGood();
        assertTrue(t.awaitIdle(60_000));
        assertEquals(1, t.stats().failures());
        assertTrue(t.pendingTail() < TAIL, "the worker sealed what was left");
        assertEquals(TieredIndex.Health.OK, t.health());
        checkModel(t, "after the merges");
    }

    @Test
    void closeReturnsOnlyAfterASealBesideAMergeHasEnded() throws Exception {
        TieredIndex t = tier(cfg(1, 2), HostEnv.standalone()); // two build threads: the worker waits for them while one of them seals
        largeSegment(t);
        CountDownLatch filled = new CountDownLatch(1),
            sealing = new CountDownLatch(1),
            maySeal = new CountDownLatch(1);
        t.setMergeHook(() -> {
            try {
                filled.await();
            } catch (InterruptedException e) {
                throw new IllegalStateException(e);
            }
        });
        for (long id = BASE; id < BASE + TAIL; id++) add(t, id);
        long end = System.nanoTime() + 60_000_000_000L;
        while (t.activity() != 2 && System.nanoTime() < end) Thread.sleep(1);
        assertEquals(2, t.activity());
        addWithoutWaiting(t, BASE + TAIL, BASE + TAIL + HALF);
        AtomicReference<Thread> sealer = new AtomicReference<>();
        t.setSealHooks(() -> {
            sealer.set(Thread.currentThread());
            sealing.countDown();
            while (maySeal.getCount() > 0) {
                try {
                    maySeal.await();
                } catch (InterruptedException ignored) {
                    // close interrupts the worker, not the build thread; wait on either way
                }
            }
        }, null);
        Thread closer = new Thread(t::close, "closer");
        try {
            filled.countDown();
            assertTrue(sealing.await(60, TimeUnit.SECONDS));
            assertTrue(sealer.get().getName().startsWith("tiered-build-"), sealer.get().getName());
            closer.start();
            closer.join(1_000);
            assertTrue(closer.isAlive(), "close returned while a seal beside the merge was running");
        } finally {
            maySeal.countDown();
        }
        closer.join(60_000);
        assertFalse(closer.isAlive());
        assertFalse(t.workerAlive());
        sealer.get().join(60_000);
        assertFalse(sealer.get().isAlive());
        assertEquals(0, t.stats().merges());
        assertEquals(0, t.stats().failures());
        assertNull(t.lastError());
    }

    /** #560, review: full segments are never inputs of a merge beside, so a seal that the size limit splits does not make it run for ever */
    @Test
    void aMergeBesideDoesNotRebuildFullSegmentsForEver() throws Exception {
        TieredIndex.Config c = new TieredIndex.Config(
            TAIL,
            0L,
            50,
            1,
            4,
            0.9,
            0,
            8,
            Quant.NONE,
            GraphIndex.Params.defaults().withEfConstruction(64),
            1
        ).withMaxSegmentRows(300);
        TieredIndex t = tier(c, HostEnv.standalone());
        Gate gate = new Gate();
        t.setMergeHook(gate);
        long id = 0;
        for (int seg = 1; seg <= 2; seg++) {
            // two segments of 100 rows: the worker merges them, and the gate holds that merge
            addWithoutWaiting(t, id, (id += TAIL));
            long end = System.nanoTime() + TimeUnit.SECONDS.toNanos(60);
            while (t.segmentCount() < seg && System.nanoTime() < end) LockSupport.parkNanos(1_000_000L);
            assertEquals(seg, t.segmentCount());
        }
        gate.await();
        addWithoutWaiting(t, id, (id += 400)); // half of the hard limit of 800: sealed beside as a segment of 300 and one of 100
        gate.step(); // on the old code this never returned
        assertEquals(2, t.activity(), "the merge is still what runs");
        assertEquals(2 + 2, t.segmentCount(), "the full segment of 300 and the one of 100 were not merged again");
        assertEquals(0, t.stats().merges());
        gate.openForGood();
        assertTrue(t.awaitIdle(60_000));
        checkModel(t, "after the merges");
    }

    /** #560, review: one turn does one merge's worth of work, however many small segments are waiting */
    @Test
    void oneTurnBesideAMergeBuildsAtMostOneMergesWorthOfRows() throws Exception {
        Host host = new Host();
        host.oneBuildOnly.set(false);
        try {
            TieredIndex t = tier(cfg(1, 1), host);
            Gate gate = heldLargeMerge(t);
            host.noMerge = true; // the small merges are refused while the segments pile up
            long id = BASE + TAIL;
            for (int round = 0; round < 11; round++) {
                addWithoutWaiting(t, id, (id += HALF + 20));
                gate.step();
            }
            assertEquals(0, t.stats().merges());
            assertEquals(2 + 11, t.segmentCount());
            host.noMerge = false;
            long merges = 0;
            for (int attempt = 0; attempt < 40 && merges == 0; attempt++) {
                // the back-off of the refusals grows with them: try until a turn merges
                Thread.sleep(250);
                addWithoutWaiting(t, id, (id += HALF + 20));
                gate.step();
                merges = t.stats().merges();
            }
            assertTrue(merges >= 1, "the turn merged");
            assertEquals(
                1,
                merges,
                "one merge of four segments uses most of the 4 times the hard limit in rows that a turn may build, so no second one starts (the old code ran 3)"
            );
            gate.openForGood();
            assertTrue(t.awaitIdle(60_000));
            checkModel(t, "after the merges");
            t.close();
        } finally {
            for (Gate g : gates) g.openForGood();
            host.one.shutdownNow();
        }
    }

    /** #560, review: the running merge is priced in the layout it started in, and the inputs by their physical rows */
    @Test
    void theBudgetCheckOfAMergeBesideUsesTheLayoutOfTheParentAndPhysicalRows() {
        TieredIndex t = tier(cfg(1, 1), HostEnv.standalone());
        Layout heap = new Layout(false, false, false),
            compact = new Layout(true, true, false);
        long parentRows = 100_000,
            input = 4 * 100;
        assertTrue(t.permitBytes(parentRows, heap) > t.permitBytes(parentRows, compact), "the layouts are priced apart");
        long budget = t.permitBytes(parentRows, compact) + t.permitBytes(input, heap);
        assertTrue(t.besideMergeFits(0, budget, parentRows, compact, input, heap), "priced as it was started");
        assertFalse(t.besideMergeFits(0, budget, parentRows, heap, input, heap), "priced by the layout of now it would not fit");
        assertFalse(t.besideMergeFits(0, budget, parentRows, compact, input + 1000, heap), "more physical rows, more bytes");
        assertTrue(t.besideMergeFits(7, Long.MAX_VALUE, parentRows, heap, input, heap), "no budget fits");
    }

    /** #560, review: side segments whose rows are all deleted are merged without a failure */
    @Test
    void sideSegmentsWhoseRowsAreAllDeletedAreMergedAway() throws Exception {
        TieredIndex t = tier(cfg(1, 1), HostEnv.standalone());
        Gate gate = heldLargeMerge(t);
        long id = BASE + TAIL;
        for (int round = 0; round < 3; round++) {
            long from = id;
            addWithoutWaiting(t, id, (id += HALF));
            for (long x = from; x < id; x++) delete(t, x);
            gate.step();
        }
        assertEquals(0, t.stats().failures());
        assertEquals(2, t.activity(), "the merge is still what runs");
        gate.openForGood();
        assertTrue(t.awaitIdle(60_000));
        assertEquals(0, t.stats().failures());
        checkModel(t, "after the merges");
    }

    /** #560, review: a merge beside is deferred when the memory budget does not hold what is held and both builds */
    @Test
    void aMergeBesideIsDeferredWhenTheBudgetDoesNotFit() throws Exception {
        Host host = new Host();
        host.oneBuildOnly.set(false);
        try {
            TieredIndex t = tier(cfg(1, 1), host);
            Gate gate = heldLargeMerge(t);
            long id = BASE + TAIL;
            addWithoutWaiting(t, id, (id += HALF));
            gate.step();
            assertEquals(1, t.sealedBesideSizes().length);
            addWithoutWaiting(t, id, (id += HALF));
            host.budget = t.bytesHeld() + t.permitBytes(BASE + TAIL) + t.estimatedBuildBytes(HALF); // room for the seal, not for the seal and a merge
            gate.step();
            assertEquals(2, t.sealedBesideSizes().length, "the second seal ran");
            assertEquals(0, t.stats().merges(), "the merge beside was deferred");
            host.budget = Long.MAX_VALUE;
            addWithoutWaiting(t, id, (id += HALF));
            gate.step();
            assertTrue(t.stats().merges() >= 1, "with room it runs");
            gate.openForGood();
            assertTrue(t.awaitIdle(60_000));
            checkModel(t, "after the merges");
            t.close();
        } finally {
            for (Gate g : gates) g.openForGood();
            host.one.shutdownNow();
        }
    }

    /** a host with one thread that can refuse a second build while a merge holds its permit */
    private static final class Host implements HostEnv {

        final ExecutorService one = Executors.newSingleThreadExecutor();
        final AtomicInteger tasks = new AtomicInteger(),
            merging = new AtomicInteger(),
            sealsBesideAMerge = new AtomicInteger();
        final AtomicBoolean oneBuildOnly = new AtomicBoolean(true);
        volatile long budget = Long.MAX_VALUE;
        volatile boolean noMerge;
        final AtomicInteger refusedMerges = new AtomicInteger();

        @Override
        public java.util.concurrent.Executor executor() {
            return task -> {
                tasks.incrementAndGet();
                one.execute(task);
            };
        }

        @Override
        public Permit acquireBuild(BuildKind kind, long estimatedPeakBytes) {
            if (kind == BuildKind.SEAL && merging.get() > 0) {
                sealsBesideAMerge.incrementAndGet();
                if (oneBuildOnly.get()) return null;
            }
            if (kind != BuildKind.MERGE) return () -> {};
            if (noMerge) {
                refusedMerges.incrementAndGet();
                return null;
            }
            merging.incrementAndGet();
            return merging::decrementAndGet;
        }

        @Override
        public long memoryBudgetBytes() {
            return budget;
        }
    }

    @Test
    void aHostDecidesWhetherATailIsSealedBesideAMerge() throws Exception {
        Host host = new Host();
        try {
            TieredIndex t = tier(cfg(1, 1), host);
            Gate gate = heldLargeMerge(t);
            int tasks = host.tasks.get();
            long seals = t.stats().seals();
            long next = BASE + TAIL;
            addWithoutWaiting(t, next, (next += HALF));
            gate.step();
            assertEquals(1, host.sealsBesideAMerge.get(), "a permit is asked for");
            assertEquals(seals, t.stats().seals(), "and without it nothing is built");

            host.oneBuildOnly.set(false);
            host.budget = t.bytesHeld() + t.estimatedBuildBytes(BASE + TAIL); // room for the merge, none for a seal beside it
            Thread.sleep(100); // past the back-off of the refusal
            gate.step();
            assertEquals(1, host.sealsBesideAMerge.get(), "over the budget no permit is asked for");
            assertEquals(seals, t.stats().seals());

            host.budget = Long.MAX_VALUE;
            gate.step();
            assertEquals(2, host.sealsBesideAMerge.get());
            assertEquals(seals + 1, t.stats().seals());
            assertEquals(tasks, host.tasks.get(), "no task beside the one that merges");
            assertEquals(0, t.stats().merges());
            checkModel(t, "hosted, beside the held merge");
            gate.openForGood();
            assertTrue(t.awaitIdle(60_000));
            assertEquals(0, host.merging.get());
            checkModel(t, "hosted, after the merges");
            t.close();
        } finally {
            for (Gate g : gates) g.openForGood();
            host.one.shutdownNow();
        }
    }

    /**
     * Random writes beside rate-limited background merges with several build threads. While writes go on, a thread of a merge waits at its look
     * until the tail has reached half of the hard limit, so a merge that overlaps the writes seals beside itself. The writer pauses between its
     * bursts, so that the worker, which seals before it merges, gets to merge while writes go on.
     */
    @Test
    void randomWritesBesideSlowMergesLeaveWhatWasWritten() throws Exception {
        TieredIndex.Config c = new TieredIndex.Config(
            128,
            0L,
            64,
            2,
            2,
            0.3,
            40_000,
            4,
            Quant.NONE,
            GraphIndex.Params.defaults().withEfConstruction(32),
            3,
            true,
            0.1
        );
        TieredIndex t = tier(c, HostEnv.standalone());
        AtomicBoolean written = new AtomicBoolean();
        t.setMergeHook(() -> {
            while (!written.get() && t.pendingTail() < 256 && t.workerAlive()) LockSupport.parkNanos(100_000L);
        });
        Random r = new Random(216);
        try {
            for (int op = 0; op < 24_000; op++) {
                long id = r.nextInt(8000);
                if (r.nextInt(5) == 0) delete(t, id);
                else add(t, id);
                if (op % 64 == 63) LockSupport.parkNanos(2_000_000L);
            }
        } finally {
            written.set(true);
        }
        assertTrue(t.awaitIdle(120_000));
        TieredIndex.Stats s = t.stats();
        assertEquals(0, s.failures(), String.valueOf(t.lastError()));
        int beside = 0;
        for (int i = 0; i < s.taskKinds().length; i++) {
            if (s.taskKinds()[i] != 1) continue;
            for (int j = 0; j < s.taskKinds().length; j++) {
                if (s.taskKinds()[j] == 2 && s.taskStartNs()[j] - s.taskStartNs()[i] <= 0 && s.taskEndNs()[i] - s.taskEndNs()[j] <= 0) beside++;
            }
        }
        assertTrue(beside > 0, "no seal ran beside a merge, so this run tested nothing of it: " + s.seals() + " seals, " + s.merges() + " merges");
        checkModel(t, "after the random writes");
    }

    /** a merge only when a rule asks: maxSegments 8, and a segment is compacted when 0.3 of it is hidden; ratio 0 is no size-ratio trigger */
    private static TieredIndex.Config foldCfg(double ratio) {
        return new TieredIndex.Config(TAIL, 0L, 50, 8, 4, 0.3, 0, 4, Quant.NONE, GraphIndex.Params.defaults().withEfConstruction(64), 1, false, ratio);
    }

    /**
     * deletes the {@code count} ids from {@code from} on, 0.3 of their segment or more, in one batch, and returns once the gate holds the
     * compaction. One batch (issue #294): the worker can start the compaction at the delete that reaches 0.3, and the compaction reads the
     * marks before its first look. Deleted one at a time, the later deletes would race with that read, and the ones it did not see would stay
     * on the compacted segment as marks; with enough of them the dead rule compacts it again. {@link TieredIndex#apply} publishes all of them
     * at once under the write lock, which the compaction takes to read them, so it sees none or all of them.
     */
    private void heldCompaction(TieredIndex t, Gate gate, long from, int count) throws InterruptedException {
        List<Long> ids = new ArrayList<>();
        for (long id = from; id < from + count; id++) ids.add(id);
        t.apply(new TieredIndex.Batch(List.of(), ids));
        for (long id : ids) model.put(id, null);
        gate.await();
    }

    /** lets the held merge go on look by look, until the gate holds the first look of the merge after it */
    private static void stepToTheNextMerge(TieredIndex t, Gate gate) throws InterruptedException {
        long merges = t.stats().merges();
        while (t.stats().merges() == merges) gate.step();
    }

    /** {@code seals} times: fills the tail to half of the hard limit and lets the held merge seal it */
    private long sealBeside(TieredIndex t, Gate gate, long next, int seals) throws InterruptedException {
        for (int i = 0; i < seals; i++) {
            long before = t.stats().seals();
            addWithoutWaiting(t, next, (next += HALF));
            gate.step();
            assertEquals(before + 1, t.stats().seals());
        }
        return next;
    }

    private static int[] sizes(TieredIndex t) {
        int[] s = t.stats().segmentSizes().clone();
        Arrays.sort(s);
        return s;
    }

    private static String show(TieredIndex t) {
        return Arrays.toString(sizes(t));
    }

    @Test
    void theSegmentsSealedBesideAMergeAreFoldedRightAfterIt() throws Exception {
        TieredIndex t = tier(foldCfg(0), HostEnv.standalone());
        largeSegment(t);
        Gate gate = new Gate();
        t.setMergeHook(gate);
        heldCompaction(t, gate, 0, 900);
        sealBeside(t, gate, BASE, 3);
        assertEquals(4, t.segmentCount(), "the large segment and three that no rule would merge: " + show(t));

        gate.openForGood();
        assertTrue(t.awaitIdle(60_000));
        assertEquals(2, t.stats().merges(), "the compaction and the fold");
        assertEquals("[" + 3 * HALF + ", " + (BASE - 900) + "]", show(t));
        assertEquals(0, t.stats().failures());
        checkModel(t, "after the fold");
    }

    @Test
    void oneSegmentSealedBesideAMergeIsLeftToTheOtherRules() throws Exception {
        TieredIndex t = tier(foldCfg(0), HostEnv.standalone());
        largeSegment(t);
        Gate gate = new Gate();
        t.setMergeHook(gate);
        heldCompaction(t, gate, 0, 900);
        sealBeside(t, gate, BASE, 1);
        gate.openForGood();
        assertTrue(t.awaitIdle(60_000));
        assertEquals(1, t.stats().merges(), "there is nothing to fold one segment with");
        assertEquals("[" + HALF + ", " + (BASE - 900) + "]", show(t));
        checkModel(t, "after the compaction");
    }

    @Test
    void writesDuringTheFoldAreKeptAndAFoldedSegmentIsNotFoldedAgain() throws Exception {
        TieredIndex t = tier(foldCfg(0), HostEnv.standalone());
        largeSegment(t);
        Gate gate = new Gate();
        t.setMergeHook(gate);
        heldCompaction(t, gate, 0, 900);
        long next = sealBeside(t, gate, BASE, 2);
        // rows of the segments that the fold will take, deleted before it reads them
        for (long id = BASE; id < BASE + 20; id++) delete(t, id);
        stepToTheNextMerge(t, gate);
        assertEquals(1, t.stats().merges(), "the compaction has ended, and the fold is held at its first look");
        assertEquals(3, t.segmentCount());
        assertEquals(2, t.activity());
        // while the fold runs: rows of its inputs are deleted and replaced, and it seals the tail beside itself like any background merge
        for (long id = BASE + 20; id < BASE + 30; id++) delete(t, id);
        for (long id = BASE + 30; id < BASE + 40; id++) add(t, id);
        next = sealBeside(t, gate, next, 1);
        checkModel(t, "while the fold is held");
        gate.openForGood();
        assertTrue(t.awaitIdle(60_000));
        assertEquals(2, t.stats().merges(), "one segment was sealed beside the fold: nothing to fold it with");
        int folded = 2 * HALF - 20; // the 20 rows that were deleted before the fold read them are gone, the 20 later ones are marked
        assertEquals("[" + (HALF + 10) + ", " + folded + ", " + (BASE - 900) + "]", show(t)); // the tail held the 10 replaced rows
        checkModel(t, "after the fold");

        // a second long merge: its two segments join the one that was left beside the fold; the folded segment stays as it is
        Gate second = new Gate();
        t.setMergeHook(second);
        heldCompaction(t, second, 900, 700); // 900 and 700 of 3,000 rows: 700 of the 2,100 that were left
        sealBeside(t, second, next, 2);
        second.openForGood();
        assertTrue(t.awaitIdle(60_000));
        assertEquals(4, t.stats().merges());
        assertEquals("[" + folded + ", " + (3 * HALF + 10) + ", " + (BASE - 1600) + "]", show(t));
        assertEquals(0, t.stats().failures());
        checkModel(t, "after the second fold");
    }

    @Test
    void underTheSizeRatioTriggerTheFoldLeavesTheLargestSegment() throws Exception {
        TieredIndex t = tier(foldCfg(100), HostEnv.standalone()); // a ratio that nothing here reaches
        largeSegment(t);
        Gate gate = new Gate();
        t.setMergeHook(gate);
        heldCompaction(t, gate, 0, BASE - HALF / 2); // what is left of the large segment is smaller than a segment sealed beside it
        sealBeside(t, gate, BASE, 2);
        gate.openForGood();
        assertTrue(t.awaitIdle(60_000));
        assertEquals(1, t.stats().merges(), "one of the two is now the largest, and the other has nothing to be folded with");
        assertEquals("[" + HALF / 2 + ", " + HALF + ", " + HALF + "]", show(t));
        checkModel(t, "after the compaction");
    }

    @Test
    void aFoldAsksForAMergePermitAndARefusedOneIsTriedAgain() throws Exception {
        Host host = new Host();
        host.oneBuildOnly.set(false);
        try {
            TieredIndex t = tier(foldCfg(0), host);
            largeSegment(t);
            Gate gate = new Gate();
            t.setMergeHook(gate);
            heldCompaction(t, gate, 0, 900);
            sealBeside(t, gate, BASE, 2);
            host.noMerge = true; // the compaction holds its permit already
            gate.openForGood();
            long end = System.nanoTime() + TimeUnit.SECONDS.toNanos(60);
            while (host.refusedMerges.get() == 0 && System.nanoTime() < end) {
                t.maintain();
                LockSupport.parkNanos(1_000_000L);
            }
            assertTrue(host.refusedMerges.get() > 0, "the fold asked for a permit");
            assertEquals(1, t.stats().merges());
            assertEquals(3, t.segmentCount(), "without one nothing is folded");
            host.noMerge = false;
            assertTrue(t.awaitIdle(60_000));
            assertEquals(2, t.stats().merges());
            assertEquals(2, t.segmentCount());
            assertEquals(0, host.merging.get());
            checkModel(t, "hosted, after the fold");
            t.close();
        } finally {
            for (Gate g : gates) g.openForGood();
            host.one.shutdownNow();
        }
    }

    @Test
    void theMarkForTheFoldIsNotSaved() throws Exception {
        Host host = new Host();
        host.oneBuildOnly.set(false);
        try {
            TieredIndex t = tier(foldCfg(0), host);
            largeSegment(t);
            Gate gate = new Gate();
            t.setMergeHook(gate);
            heldCompaction(t, gate, 0, 900);
            sealBeside(t, gate, BASE, 2);
            host.noMerge = true;
            gate.openForGood();
            long end = System.nanoTime() + TimeUnit.SECONDS.toNanos(60);
            while (host.refusedMerges.get() == 0 && System.nanoTime() < end) {
                t.maintain();
                LockSupport.parkNanos(1_000_000L);
            }
            assertTrue(host.refusedMerges.get() > 0);
            t.checkpoint(dir);
            t.close();
            TieredIndex again = TieredIndex.open(dir, foldCfg(0));
            opened.add(again);
            assertTrue(again.awaitIdle(60_000));
            assertEquals(0, again.stats().merges(), "after open these segments are like any other");
            assertEquals(3, again.segmentCount());
            checkModel(again, "reopened");
        } finally {
            for (Gate g : gates) g.openForGood();
            host.one.shutdownNow();
        }
    }
}
