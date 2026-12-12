package ai.humem.tiervec;

import static ai.humem.tiervec.SegmentTestSupport.vectors;
import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertNotNull;
import static org.junit.jupiter.api.Assertions.assertNull;
import static org.junit.jupiter.api.Assertions.assertThrows;
import static org.junit.jupiter.api.Assertions.assertTrue;

import java.lang.ref.WeakReference;
import java.nio.file.Path;
import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.HashSet;
import java.util.List;
import java.util.Set;
import java.util.concurrent.Executor;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.RejectedExecutionException;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicInteger;
import org.junit.jupiter.api.AfterEach;
import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.Timeout;
import org.junit.jupiter.api.io.TempDir;

/** The host environment of issue #13: no thread of the library's own, permits before every build, refusals, the memory budget, and close. */
@Timeout(value = 5, unit = TimeUnit.MINUTES)
class HostEnvTest {
    private static final int DIM = 16;

    @TempDir
    Path dir;

    private final List<TieredIndex> opened = new ArrayList<>();

    @AfterEach
    void closeAll() {
        for (TieredIndex t : opened) t.close();
    }

    /** a host: the executor of the test, a count of the permits, a switch that refuses them, a budget, and a timer that only records */
    private static final class Host implements HostEnv {
        final Executor executor;
        volatile boolean refuse;
        volatile long budget = Long.MAX_VALUE;
        final List<BuildKind> asked = new ArrayList<>();
        final List<Long> estimates = new ArrayList<>();
        final AtomicInteger held = new AtomicInteger();
        final List<Runnable> timers = new ArrayList<>();
        final List<Long> delays = new ArrayList<>();
        volatile boolean throwOnSchedule;

        Host(Executor executor) {
            this.executor = executor;
        }

        @Override
        public Executor executor() {
            return executor;
        }

        @Override
        public synchronized Permit acquireBuild(BuildKind kind, long estimatedPeakBytes) {
            asked.add(kind);
            estimates.add(estimatedPeakBytes);
            if (refuse) return null;
            held.incrementAndGet();
            return held::decrementAndGet;
        }

        @Override
        public long memoryBudgetBytes() {
            return budget;
        }

        @Override
        public synchronized boolean schedule(Runnable task, long delayNanos) {
            if (throwOnSchedule) throw new IllegalStateException("timer is down");
            timers.add(task);
            delays.add(delayNanos);
            return true;
        }
    }

    /** an executor that runs nothing until the test says so */
    private static final class Queue implements Executor {
        private final ArrayDeque<Runnable> tasks = new ArrayDeque<>();

        @Override
        public synchronized void execute(Runnable r) {
            tasks.add(r);
        }

        synchronized int size() {
            return tasks.size();
        }

        void runAll() {
            for (; ; ) {
                Runnable r;
                synchronized (this) {
                    r = tasks.poll();
                }
                if (r == null) return;
                r.run();
            }
        }
    }

    /** the host's timer: a wait runs no maintenance on a same-thread host (issue #486), so the test calls maintain() until the back-off has passed and the work ran */
    private static void driveUntil(TieredIndex t, java.util.function.BooleanSupplier done, String what)
            throws InterruptedException {
        long end = System.nanoTime() + 60_000_000_000L;
        while (!done.getAsBoolean() && System.nanoTime() < end) {
            t.maintain();
            Thread.sleep(10);
        }
        assertTrue(done.getAsBoolean(), what);
    }

    private static TieredIndex.Config cfg(int tailLimit, int maxSegments, int buildThreads) {
        return new TieredIndex.Config(
                tailLimit,
                0L,
                50,
                maxSegments,
                4,
                0.3,
                0,
                4,
                Quant.NONE,
                GraphIndex.Params.defaults().withEfConstruction(64),
                buildThreads);
    }

    private TieredIndex tier(TieredIndex.Config c, HostEnv env) {
        TieredIndex t = new TieredIndex(DIM, Metric.L2, c, env);
        opened.add(t);
        return t;
    }

    private static Set<Thread> threads() {
        ThreadGroup mine = Thread.currentThread().getThreadGroup(); // the JVM's own helper threads live in other groups
        Set<Thread> s = new HashSet<>();
        for (Thread t : Thread.getAllStackTraces().keySet()) {
            if (t.getThreadGroup() == mine) s.add(t);
        }
        return s;
    }

    private static void fill(TieredIndex t, float[][] data, int from, int to) {
        for (int i = from; i < to; i++) t.add(i, data[i]);
    }

    private static void assertFindsItself(TieredIndex t, float[][] data, int n) {
        int found = 0;
        for (int i = 0; i < n; i += 10) {
            Hit[] h = t.search(data[i], 1, null);
            if (h.length == 1 && h[0].id() == i) found++;
        }
        assertTrue(found >= (n / 10) * 9 / 10, found + " of " + n / 10);
    }

    @Test
    void aHostedTierCreatesNoThreadAndAsksForAPermitBeforeEveryBuild() throws Exception {
        float[][] data = vectors(3000, DIM, 11);
        Host host =
                new Host(Runnable::run); // a same-thread executor: any other thread would be one that the library made
        Set<Thread> before = threads();
        TieredIndex t = tier(cfg(200, 2, 4), host);
        Set<Thread> during = new HashSet<>();
        t.setSealHooks(() -> during.addAll(threads()), null);
        fill(t, data, 0, 3000);
        for (int i = 0; i < 300; i++) t.delete(i * 7);
        assertTrue(t.awaitIdle(60_000));
        t.mergeNow();
        t.rebuildFrom(List.of(new TieredIndex.IdVector(1, data[1])));
        assertTrue(
                t.stats().seals() > 0 && t.stats().merges() > 0,
                "seals " + t.stats().seals() + ", merges " + t.stats().merges());
        during.addAll(threads());
        during.removeAll(before);
        assertTrue(during.isEmpty(), "new threads: " + during);
        assertFalse(t.workerAlive());
        assertEquals(TieredIndex.Health.OK, t.health());
        assertEquals(
                t.stats().seals(),
                host.asked.stream().filter(k -> k == HostEnv.BuildKind.SEAL).count());
        assertEquals(
                t.stats().merges(),
                host.asked.stream().filter(k -> k == HostEnv.BuildKind.MERGE).count());
        assertTrue(host.estimates.stream().allMatch(e -> e > 0), "estimates " + host.estimates);
        assertEquals(0, host.held.get(), "every permit was closed");
    }

    @Test
    void aRebuildAsksForAPermitAndARefusalLeavesTheIndexAsItWas() {
        float[][] data = vectors(400, DIM, 12);
        Host host = new Host(Runnable::run);
        TieredIndex t = tier(cfg(1_000_000, 8, 1), host);
        fill(t, data, 0, 100);
        List<TieredIndex.IdVector> records = new ArrayList<>();
        for (int i = 0; i < 400; i++) records.add(new TieredIndex.IdVector(i, data[i]));
        host.refuse = true;
        assertThrows(BuildRefusedException.class, () -> t.rebuildFrom(records));
        assertThrows(
                BuildRefusedException.class, () -> t.rebuildFrom(() -> new TieredIndex.Snapshot(399, records), 1L));
        assertThrows(BuildRefusedException.class, t::sealNow);
        assertEquals(100, t.size());
        assertEquals(0, t.segmentCount());
        host.refuse = false;
        t.rebuildFrom(records);
        assertEquals(400, t.size());
        assertEquals(
                List.of(
                        HostEnv.BuildKind.REBUILD,
                        HostEnv.BuildKind.REBUILD,
                        HostEnv.BuildKind.SEAL,
                        HostEnv.BuildKind.REBUILD),
                host.asked);
        t.add(1000, data[0]);
        t.sealNow();
        host.refuse = true;
        assertThrows(BuildRefusedException.class, t::mergeNow);
        assertEquals(2, t.segmentCount());
    }

    /** an executor that refuses every task until {@code inline} is set, then runs each one on the calling thread after {@code delayMs} */
    private static final class Switch implements Executor {
        volatile boolean inline;
        volatile long delayMs;
        volatile Runnable beforeRun;

        @Override
        public void execute(Runnable r) {
            if (!inline) throw new RejectedExecutionException("held by the test");
            Runnable hook = beforeRun;
            if (hook != null) hook.run();
            if (delayMs > 0) {
                try {
                    Thread.sleep(delayMs);
                } catch (InterruptedException e) {
                    Thread.currentThread().interrupt();
                }
            }
            r.run();
        }
    }

    /** issue #486: a wait with a deadline runs no maintenance on its own thread, also when the host runs its tasks on the calling thread */
    @Test
    void awaitIdleRunsNoMaintenanceOnAHostThatRunsTasksOnTheCallingThread() {
        float[][] data = vectors(150, DIM, 21);
        Switch exec = new Switch();
        TieredIndex t = tier(cfg(20, 8, 1), new Host(exec));
        fill(t, data, 0, 150); // a seal is due, and the host has refused every task so far
        assertEquals(0, t.stats().seals());
        exec.inline = true;
        long t0 = System.nanoTime();
        assertFalse(t.awaitIdle(20), "a seal is due and nothing else runs it");
        long ms = (System.nanoTime() - t0) / 1_000_000L;
        assertTrue(ms < 1_000, "awaitIdle(20 ms) took " + ms + " ms");
        assertEquals(0, t.stats().seals(), "the wait ran a build on its own thread");
        t.maintain(); // the host's own call, outside a wait, runs the work inline as before
        assertTrue(t.stats().seals() > 0);
        assertTrue(t.awaitIdle(60_000));
    }

    /** issue #486 review: a write that coalesces into a task that a wait cut is not lost: the host's timer is armed to run the work later, off the waiting thread */
    @Test
    void aRequestThatACutTaskHeldIsHandedToTheHostTimer() {
        float[][] data = vectors(150, DIM, 24);
        Switch exec = new Switch();
        Host host = new Host(exec);
        TieredIndex t = tier(cfg(20, 8, 1), host);
        fill(t, data, 0, 150); // a seal is due, no task has run
        exec.inline = true;
        exec.beforeRun = () -> { // a writer on another thread would do this while the task holds its place: its request
            // coalesces
            exec.beforeRun = null;
            t.maintain();
        };
        assertFalse(t.awaitIdle(20));
        assertEquals(0, t.stats().seals(), "the waiting thread ran no step");
        List<Runnable> timers;
        synchronized (host) {
            timers = new ArrayList<>(host.timers);
        }
        assertEquals(1, timers.size(), "the cut task armed the host's timer once");
        timers.get(0).run(); // the host's timer thread
        assertTrue(t.stats().seals() > 0, "the timer ran the work");
    }

    /** issue #486 review: the one cut retry belongs to its own callback: an age callback or an older retry does not free it for a second one */
    @Test
    void onlyTheCutRetryThatOwnsTheFlagFreesIt() {
        float[][] data = vectors(150, DIM, 25);
        Switch exec = new Switch();
        Host host = new Host(exec);
        TieredIndex t = tier(
                new TieredIndex.Config(
                        20,
                        60_000L,
                        50,
                        8,
                        4,
                        0.3,
                        0,
                        4,
                        Quant.NONE,
                        GraphIndex.Params.defaults().withEfConstruction(64),
                        1),
                host);
        fill(t, data, 0, 150); // a seal is due; timers[0] is the age callback
        assertEquals(1, host.timers.size());
        Runnable age = host.timers.get(0);
        cutWait(t, exec);
        assertEquals(2, host.timers.size(), "the first cut arms a retry");
        Runnable cut1 = host.timers.get(1);
        fire(age, exec); // an age callback runs while the retry is pending
        cutWait(t, exec);
        assertEquals(2, host.timers.size(), "the age callback did not free the flag");
        fire(cut1, exec); // the retry that owns the flag
        cutWait(t, exec);
        assertEquals(3, host.timers.size(), "the owner freed it, the next cut arms a new retry");
        fire(cut1, exec); // the older retry again: not the owner of the new token
        cutWait(t, exec);
        assertEquals(3, host.timers.size(), "an older retry did not free the newer token");
        assertEquals(0, t.stats().seals());
    }

    /** issue #486 review: a timer that throws does not keep the cut retry token, so the next cut arms a retry once the timer is back */
    @Test
    void aTimerThatThrowsFreesTheCutRetryToken() {
        float[][] data = vectors(150, DIM, 26);
        Switch exec = new Switch();
        Host host = new Host(exec);
        TieredIndex t = tier(cfg(20, 8, 1), host);
        fill(t, data, 0, 150);
        host.throwOnSchedule = true;
        cutWait(t, exec);
        assertEquals(0, host.timers.size());
        host.throwOnSchedule = false;
        cutWait(t, exec);
        assertEquals(1, host.timers.size(), "the token of the failed arming was freed");
    }

    /** issue #486 review: an exception that reaches submit() after an inline task freed its claim does not free the claim of a successor */
    @Test
    void aLateExceptionFromTheExecutorLeavesTheClaimOfASuccessor() {
        float[][] data = vectors(400, DIM, 27);
        List<Runnable> parked = new ArrayList<>();
        TieredIndex[] self = new TieredIndex[1];
        boolean[] mode = new boolean[2]; // 0: throw after the inline run, 1: park every task
        int[] depth = new int[1];
        Executor exec = r -> {
            if (mode[1] || depth[0] > 0) {
                parked.add(r);
                return;
            }
            if (!mode[0]) throw new RejectedExecutionException("held by the test");
            depth[0]++;
            try {
                r.run(); // the seal runs, and the task frees its claim
                mode[0] = false;
                fill(
                        self[0], data, 200,
                        260); // the first write past the limit submits a successor, which parks and holds the claim
                assertEquals(1, parked.size());
            } finally {
                depth[0]--;
            }
            throw new RejectedExecutionException("late");
        };
        TieredIndex t = tier(cfg(20, 8, 1), new Host(exec));
        self[0] = t;
        fill(t, data, 0, 150); // a seal is due
        mode[0] = true;
        t.maintain();
        mode[1] = true;
        t.maintain(); // the claim of the successor stands: this call coalesces
        assertEquals(1, parked.size(), "a late exception freed the claim of the successor");
    }

    /** a wait that cuts the inline task at its deadline */
    private static void cutWait(TieredIndex t, Switch exec) {
        exec.inline = true;
        assertFalse(t.awaitIdle(20));
    }

    /** a timer callback of a host whose executor refuses the task */
    private static void fire(Runnable timer, Switch exec) {
        exec.inline = false;
        timer.run();
    }

    /** issue #486 review: an interrupted caller still makes the room on a same-thread host, and keeps its interrupt flag */
    @Test
    void anInterruptedAwaitCapacityStillRunsTheSealOnASameThreadHost() {
        float[][] data = vectors(400, DIM, 23);
        Switch exec = new Switch();
        TieredIndex t = tier(cfg(20, 8, 1), new Host(exec));
        fill(t, data, 0, 200); // the hard tail limit
        exec.inline = true;
        Thread.currentThread().interrupt();
        try {
            long t0 = System.nanoTime();
            assertTrue(t.awaitCapacity(t0 + 30_000_000_000L), "the seal makes room");
            long ms = (System.nanoTime() - t0) / 1_000_000L;
            assertTrue(ms < 10_000, "took " + ms + " ms");
            assertTrue(t.stats().seals() > 0);
            assertTrue(Thread.currentThread().isInterrupted(), "the interrupt flag is kept");
        } finally {
            Thread.interrupted();
        }
    }

    /** issue #486: awaitCapacity may run the seal on the calling thread, but starts no step after its deadline */
    @Test
    void awaitCapacityStartsNoStepAfterItsDeadlineOnAHostThatRunsTasksOnTheCallingThread() {
        float[][] data = vectors(400, DIM, 22);
        Switch exec = new Switch();
        TieredIndex t = tier(cfg(20, 8, 1), new Host(exec)); // hard tail limit: 4 * max(20, 50) = 200
        fill(t, data, 0, 200);
        exec.inline = true;
        exec.delayMs = 100; // the task reaches its first step 100 ms after the call asked for it
        long t0 = System.nanoTime();
        assertFalse(t.awaitCapacity(t0 + 20_000_000L), "the deadline passes before the task starts its step");
        assertEquals(0, t.stats().seals(), "a step started after the deadline");
        exec.delayMs = 0;
        assertTrue(t.awaitCapacity(System.nanoTime() + 60_000_000_000L), "the seal runs on this thread and makes room");
        assertTrue(t.stats().seals() > 0);
    }

    @Test
    void aRefusedBackgroundBuildIsDeferredAndTriedAgainAfterABackOff() throws Exception {
        float[][] data = vectors(600, DIM, 13);
        Host host = new Host(Runnable::run);
        host.refuse = true;
        TieredIndex t = tier(cfg(100, 8, 1), host);
        long t0 = System.nanoTime();
        fill(t, data, 0, 300);
        long elapsed = System.nanoTime() - t0;
        assertEquals(0, t.segmentCount(), "nothing is built without a permit");
        assertEquals(0, t.stats().seals());
        assertTrue(t.metrics().get("tiervec.deferredBuilds") >= 1);
        // one ask per back-off period (50 ms, doubling), not one per write
        assertTrue(
                host.asked.size() <= 2 + elapsed / 50_000_000L,
                host.asked.size() + " asks in " + elapsed / 1_000_000 + " ms");
        assertEquals(TieredIndex.Health.OK, t.health(), "a refusal is not a failure");
        assertFindsItself(t, data, 300);
        host.refuse = false;
        driveUntil(t, () -> t.segmentCount() >= 1, "the next try gets its permit");
        assertTrue(t.awaitIdle(60_000));
        assertTrue(t.segmentCount() >= 1);
        assertFindsItself(t, data, 300);
    }

    @Test
    void aSealByAgeAsksTheTimerOfTheHostOncePerTail() throws Exception {
        float[][] data = vectors(100, DIM, 19);
        Host host = new Host(Runnable::run);
        TieredIndex.Config c = new TieredIndex.Config(
                1_000_000, 2_000L, 50, 8, 4, 0.3, 0, 4, Quant.NONE, GraphIndex.Params.defaults(), 1);
        TieredIndex t = tier(c, host);
        fill(t, data, 0, 100);
        assertEquals(1, host.timers.size(), "one request per tail, not one per write");
        long delay = host.delays.get(0);
        assertTrue(delay > 0 && delay <= 2_001_000_000L, "delay " + delay);
        assertEquals(0, t.segmentCount());
        Thread.sleep(delay / 1_000_000L + 50);
        host.timers.get(0).run();
        assertEquals(1, t.segmentCount(), "the timer task seals the old tail");
    }

    /** issue #331, gate 1: the timer of the host keeps the task of a tier until it runs, a minute by default, and the task must not keep the closed tier */
    @Test
    void aClosedTierIsNotKeptAliveByTheTaskItAskedTheTimerFor() throws Exception {
        float[][] data = vectors(100, DIM, 23);
        Host host = new Host(Runnable::run);
        TieredIndex.Config c = new TieredIndex.Config(
                1_000_000, 60_000L, 50, 8, 4, 0.3, 0, 4, Quant.NONE, GraphIndex.Params.defaults(), 1);
        TieredIndex t = new TieredIndex(DIM, Metric.L2, c, host); // not through tier(): its list would keep the tier
        fill(t, data, 0, 100);
        assertEquals(1, host.timers.size(), "the timer holds one task for the tail");
        t.close();
        WeakReference<TieredIndex> ref = new WeakReference<>(t);
        t = null;
        for (int i = 0; i < 40 && ref.get() != null; i++) {
            System.gc();
            Thread.sleep(50);
        }
        assertNull(ref.get(), "the task in the timer keeps the closed tier on the heap");
        host.timers.get(0).run(); // the task of a tier that is gone does nothing
    }

    @Test
    void aSmallMemoryBudgetShrinksTheTailDefersMergesAndKeepsTheBytesBelowIt() throws Exception {
        final int n = 3000;
        final long budget = 1L
                << 20; // the 3000 vectors fit in it (a tail row holds its vector once); a merge of all of them, by the
        // estimate, does not
        float[][] data = vectors(n, DIM, 14);
        Host host = new Host(Runnable::run);
        TieredIndex t = tier(cfg(2000, 1, 1), host);
        assertEquals(2000, t.effectiveTailLimit());
        host.budget = budget;
        int limit = t.effectiveTailLimit();
        assertTrue(limit < 2000 && limit >= 64, "tail limit " + limit);
        assertTrue(t.estimatedBuildBytes(n) > budget, "estimate " + t.estimatedBuildBytes(n));
        for (int i = 0; i < n; i++) {
            t.add(i, data[i]);
            assertTrue(
                    t.bytesHeld() < budget,
                    "after " + (i + 1) + " adds " + t.bytesHeld() + " bytes are held, the budget is " + budget);
        }
        t.sealNow();
        t.maintain();
        assertEquals(n, t.size());
        assertTrue(
                t.stats().seals() >= n / limit,
                "the tail seals at the smaller limit: " + t.stats().seals() + " seals at " + limit);
        assertTrue(t.segmentCount() >= 2, "a merge that does not fit waits: " + t.segmentCount() + " segment(s)");
        assertTrue(t.metrics().get("tiervec.deferredBuilds") >= 1);
        assertTrue(t.bytesHeld() < budget);
        assertFindsItself(t, data, n);
        host.budget = Long.MAX_VALUE;
        driveUntil(t, () -> t.segmentCount() == 1, "the merge runs when the budget allows it");
        assertTrue(t.awaitIdle(60_000));
        assertEquals(1, t.segmentCount());
    }

    @Test
    void aMergeThatDoesNotFitTheBudgetWaitsAndAForcedOneRuns() throws Exception {
        float[][] data = vectors(900, DIM, 15);
        Queue queue = new Queue();
        Host host = new Host(queue);
        TieredIndex t = tier(cfg(1_000_000, 1, 1), host);
        for (int s = 0; s < 3; s++) {
            fill(t, data, s * 300, (s + 1) * 300);
            t.sealNow();
        }
        host.budget = t.bytesHeld() + t.estimatedBuildBytes(900) / 2;
        t.maintain();
        queue.runAll();
        assertEquals(3, t.segmentCount());
        assertEquals(0, t.stats().merges());
        assertEquals(1L, t.metrics().get("tiervec.deferredBuilds"));
        assertTrue(t.bytesHeld() < host.budget);
        assertFalse(host.asked.contains(HostEnv.BuildKind.MERGE), "a merge over the budget does not ask for a permit");
        host.budget = Long.MAX_VALUE;
        assertTrue(awaitIdleRunning(t, queue), "the merge runs after the back-off");
        assertEquals(1, t.segmentCount());
        fill(t, data, 0, 10);
        t.sealNow();
        host.budget = 1;
        t.mergeNow(); // a call of the host itself: the permit decides, not the budget
        assertEquals(1, t.segmentCount());
    }

    private static boolean awaitIdleRunning(TieredIndex t, Queue queue) throws InterruptedException {
        long end = System.nanoTime() + 60_000_000_000L;
        while (System.nanoTime() < end) {
            t.maintain();
            queue.runAll();
            if (t.segmentCount() == 1) return true;
            Thread.sleep(5);
        }
        return false;
    }

    @Test
    void anExecutorWithOneThreadFinishesAParallelBuild() throws Exception {
        float[][] data = vectors(4000, DIM, 16);
        ExecutorService one = Executors.newSingleThreadExecutor();
        try {
            Host host = new Host(one);
            TieredIndex t = tier(cfg(2000, 1, 4), host);
            fill(t, data, 0, 4000);
            assertTrue(t.awaitIdle(120_000));
            assertTrue(t.stats().seals() >= 1);
            assertFindsItself(t, data, 4000);
            t.close();
            one.shutdown();
            assertTrue(one.awaitTermination(60, TimeUnit.SECONDS), "no task of a closed tier stays");
        } finally {
            one.shutdownNow();
        }
    }

    @Test
    void closeCancelsAQueuedTaskAndARejectingExecutorShowsAsFailed() {
        float[][] data = vectors(300, DIM, 17);
        Queue queue = new Queue();
        Host host = new Host(queue);
        TieredIndex t = tier(cfg(100, 8, 1), host);
        fill(t, data, 0, 200);
        assertEquals(1, queue.size(), "one task is with the executor, however many writes asked");
        t.close();
        t.close();
        queue.runAll();
        assertEquals(0, t.stats().seals(), "a task that starts after close does nothing");
        assertTrue(host.asked.isEmpty());
        TieredIndex r = tier(cfg(100, 8, 1), new Host(task -> {
            throw new RejectedExecutionException("shut down");
        }));
        fill(r, data, 0, 150);
        assertEquals(TieredIndex.Health.FAILED, r.health());
        assertNotNull(r.lastError());
        assertEquals(150, r.size());
    }

    @Test
    void aRefusedTaskFreesTheClaimSoTheNextWriteSubmitsAgain() {
        float[][] data = vectors(300, DIM, 19);
        Queue queue = new Queue();
        boolean[] refuse = {true};
        TieredIndex t = tier(cfg(100, 8, 1), new Host(task -> {
            if (refuse[0]) throw new RejectedExecutionException("full");
            queue.execute(task);
        }));
        assertTrue(t.awaitIdle(50), "a tier with a host never had a worker");
        fill(t, data, 0, 150);
        assertEquals(TieredIndex.Health.FAILED, t.health());
        assertEquals(0, queue.size());
        refuse[0] = false;
        fill(t, data, 150, 160);
        assertEquals(1, queue.size(), "the refused task left no claim behind");
        assertEquals(TieredIndex.Health.OK, t.health());
    }

    @Test
    void aReopenedTierRunsOnTheHostToo() throws Exception {
        float[][] data = vectors(200, DIM, 18);
        Host host = new Host(Runnable::run);
        TieredIndex t = tier(cfg(1_000_000, 8, 1), host);
        fill(t, data, 0, 200);
        t.sealNow();
        t.checkpoint(dir);
        t.close();
        Set<Thread> before = threads();
        TieredIndex u = TieredIndex.open(dir, cfg(1_000_000, 8, 1), host);
        opened.add(u);
        Set<Thread> after = threads();
        after.removeAll(before);
        assertTrue(after.isEmpty(), "new threads: " + after);
        assertEquals(200, u.size());
        assertFalse(u.workerAlive());
    }
}
