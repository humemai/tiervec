package ai.humem.tiervec;

import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.List;
import java.util.Map;
import java.util.function.LongConsumer;
import java.util.function.LongSupplier;
import java.util.concurrent.Executor;
import java.util.concurrent.RejectedExecutionException;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicLong;

/**
 * The background maintenance of a tier on a host, as a script of steps with the observations after each, written as lines for the Rust test
 * {@code java_maintenance_is_equal} (issue #418, phase 6, rows host-health and host-maintain). A line is {@code scenario key value}, tab separated.
 * The script is the same in {@code rust/tests/maintain.rs}: change one and the other changes with it.
 */
public final class MaintainProbe {
    static final int DIM = 8;
    static final StringBuilder OUT = new StringBuilder();

    static float[] vector(long id) {
        float[] v = new float[DIM];
        for (int d = 0; d < DIM; d++) v[d] = ((id * 31 + d * 7L) % 97) / 97.0f;
        return v;
    }

    static TieredIndex.Config config() {
        return config(0L);
    }

    static TieredIndex.Config config(long ageMs) {
        GraphIndex.Params p = GraphIndex.Params.defaults().withM(8).withEfConstruction(48);
        return new TieredIndex.Config(40, ageMs, 0, 64, 64, 0.3, 0, 4, Quant.NONE, p, 1, false, 0.10, TieredIndex.MergeMode.REBUILD,
                TieredIndex.VectorStorage.HEAP);
    }

    /** a host that runs a task on the calling thread, or queues it, and that can refuse tasks or builds */
    static final class Host implements HostEnv {
        final AtomicBoolean refuseTasks = new AtomicBoolean(), refuseBuilds = new AtomicBoolean(), queueing = new AtomicBoolean();
        final AtomicLong tasks = new AtomicLong();
        final ArrayDeque<Runnable> queue = new ArrayDeque<>();

        public Executor executor() {
            return task -> {
                if (refuseTasks.get()) throw new RejectedExecutionException("refused");
                tasks.incrementAndGet();
                if (queueing.get()) queue.add(task);
                else task.run();
            };
        }

        public Permit acquireBuild(BuildKind kind, long bytes) {
            if (refuseBuilds.get()) return null;
            kinds.add(kind.name());
            grants.incrementAndGet();
            return releases::incrementAndGet;
        }

        final List<String> kinds = new ArrayList<>();
        final AtomicLong grants = new AtomicLong(), releases = new AtomicLong();
        final List<Long> delaysMs = new ArrayList<>();
        final List<Runnable> timer = new ArrayList<>();
        final AtomicBoolean timed = new AtomicBoolean(), sinked = new AtomicBoolean();
        final List<String> counterNames = new ArrayList<>(), gaugeNames = new ArrayList<>();
        final Map<String, AtomicLong> counted = new java.util.TreeMap<>();

        public boolean schedule(Runnable task, long delayNanos) {
            if (!timed.get()) return false;
            delaysMs.add(delayNanos / 1_000_000L);
            timer.add(task);
            return true;
        }

        public MetricSink metrics() {
            if (!sinked.get()) return null;
            return new MetricSink() {
                public LongConsumer counter(String name) {
                    counterNames.add(name);
                    AtomicLong c = counted.computeIfAbsent(name, k -> new AtomicLong());
                    return c::addAndGet;
                }

                public void gauge(String name, LongSupplier value) {
                    gaugeNames.add(name);
                }
            };
        }

        /** runs the oldest queued task and no other: what it queues meanwhile stays queued */
        boolean runOne() {
            Runnable r = queue.poll();
            if (r == null) return false;
            r.run();
            return true;
        }

        void runQueued() {
            Runnable r;
            while ((r = queue.poll()) != null) r.run();
        }
    }

    static void obs(String scenario, String key, Object value) {
        OUT.append(scenario).append('\t').append(key).append('\t').append(value).append('\n');
    }

    static void state(String scenario, String step, TieredIndex t, Host host) {
        String s = step + ".";
        obs(scenario, s + "segments", t.stats().segments());
        obs(scenario, s + "tail", t.pendingTail());
        obs(scenario, s + "live", t.stats().live());
        obs(scenario, s + "health", t.health());
        obs(scenario, s + "workerAlive", t.workerAlive());
        obs(scenario, s + "activity", t.activity());
        obs(scenario, s + "hasError", t.lastError() != null);
        obs(scenario, s + "tasks", host.tasks.get() > 0); // not the number: a retry after the 50 ms back-off adds one on a slow machine
        Map<String, Long> m = t.metrics();
        obs(scenario, s + "seals", m.get("tiervec.seals") == null ? -1 : m.get("tiervec.seals"));
        obs(scenario, s + "failures", m.get("tiervec.failures"));
        obs(scenario, s + "deferrals", m.get("tiervec.deferredBuilds") > 0);
        obs(scenario, s + "backpressure", m.get("tiervec.backpressureWaits") > 0);
    }

    static void fill(TieredIndex t, long from, long n) {
        for (long id = from; id < from + n; id++) t.add(id, vector(id));
    }

    static long deadline(long ms) {
        return System.nanoTime() + ms * 1_000_000L;
    }

    public static void main(String[] a) throws Exception {
        // A: a full tail seals on the host; a refused build is a deferral and is retried; a refused task is FAILED until a task is accepted
        {
            Host host = new Host();
            try (TieredIndex t = new TieredIndex(DIM, Metric.L2, config(), host)) {
                state("A", "empty", t, host);
                obs("A", "empty.idle", t.awaitIdle(50));
                obs("A", "empty.capacity", t.awaitCapacity(deadline(50)));
                host.refuseBuilds.set(true);
                fill(t, 0, 50);
                state("A", "refusedBuild", t, host);
                host.refuseBuilds.set(false);
                long end = System.nanoTime() + 20_000_000_000L;
                while (t.stats().segments() < 1 && System.nanoTime() < end) {
                    t.maintain();
                    Thread.sleep(5);
                }
                state("A", "retried", t, host);
                obs("A", "retried.idle", t.awaitIdle(2000));
                host.refuseTasks.set(true);
                fill(t, 100, 60);
                state("A", "refusedTask", t, host);
                host.refuseTasks.set(false);
                fill(t, 200, 1);
                state("A", "acceptedAgain", t, host);
                obs("A", "acceptedAgain.idle", t.awaitIdle(2000));
            }
        }
        // B: a tier whose tasks are queued and not run: the tail grows to the hard limit, a wait for room ends at its deadline, and runs when the host runs the tasks
        {
            Host host = new Host();
            host.queueing.set(true);
            try (TieredIndex t = new TieredIndex(DIM, Metric.L2, config(), host)) {
                fill(t, 0, 160);
                state("B", "full", t, host);
                obs("B", "full.queued", host.queue.size());
                obs("B", "full.idle", t.awaitIdle(50));
                obs("B", "full.capacity", t.awaitCapacity(deadline(50)));
                state("B", "waited", t, host);
                host.runQueued();
                state("B", "ran", t, host);
                obs("B", "ran.capacity", t.awaitCapacity(deadline(1000)));
                obs("B", "ran.idle", t.awaitIdle(2000));
            }
        }
        // C: a closed tier. Nothing due: idle, with room. A seal due: not idle. awaitCapacity of a closed tier that has room.
        {
            Host host = new Host();
            host.queueing.set(true);
            TieredIndex t = new TieredIndex(DIM, Metric.L2, config(), host);
            fill(t, 0, 10);
            t.close();
            obs("C", "small.health", t.health());
            obs("C", "small.idle", t.awaitIdle(50));
            obs("C", "small.capacity", t.awaitCapacity(deadline(50)));
            Host host2 = new Host();
            host2.queueing.set(true);
            TieredIndex u = new TieredIndex(DIM, Metric.L2, config(), host2);
            fill(u, 0, 45);
            u.close();
            obs("C", "due.health", u.health());
            obs("C", "due.idle", u.awaitIdle(50));
            obs("C", "due.capacity", u.awaitCapacity(deadline(50)));
            obs("C", "due.maintainDoesNothing", host2.queue.size());
            Host host3 = new Host();
            host3.queueing.set(true);
            TieredIndex w = new TieredIndex(DIM, Metric.L2, config(), host3);
            fill(w, 0, 160);
            w.close();
            obs("C", "full.capacity", w.awaitCapacity(deadline(50)));
        }
        // D: the timer of the host: the seal by age is asked once per tail, a refused build asks for its retry with a back-off that doubles
        {
            Host host = new Host();
            host.timed.set(true);
            try (TieredIndex t = new TieredIndex(DIM, Metric.L2, config(1000L), host)) {
                fill(t, 0, 1);
                obs("D", "age.calls", host.delaysMs.size());
                obs("D", "age.delayWithinAge", host.delaysMs.get(0) > 0 && host.delaysMs.get(0) <= 1000);
                fill(t, 1, 1);
                obs("D", "sameTail.calls", host.delaysMs.size());
            }
            // a tier without a seal by age, so that the only timer calls are the retries of a refused build
            Host refusing = new Host();
            refusing.timed.set(true);
            refusing.refuseBuilds.set(true);
            refusing.queueing.set(true);
            try (TieredIndex t = new TieredIndex(DIM, Metric.L2, config(), refusing)) {
                // the executor only queues: the row that makes the tail full queues one task, and nothing runs until the script runs it, one task for
                // each attempt, so that no pause can add an attempt. What a run queues stays queued (the timer task of the retry, below)
                fill(t, 0, 40);
                obs("D", "fill.queued", refusing.queue.size());
                obs("D", "fill.delays", String.join(",", refusing.delaysMs.stream().map(String::valueOf).toList()));
                for (int round = 0; round < 4; round++) {
                    obs("D", "retry" + round + ".ran", refusing.runOne());
                    obs("D", "retry" + round + ".delays", String.join(",", refusing.delaysMs.stream().map(String::valueOf).toList()));
                    obs("D", "retry" + round + ".queued", refusing.queue.size());
                    // the host's timer calls the task when the delay is over: a wait of at least the delay opens the back-off, and a longer one changes nothing
                    Thread.sleep(refusing.delaysMs.get(refusing.delaysMs.size() - 1) + 10);
                    refusing.timer.get(refusing.timer.size() - 1).run();
                    obs("D", "retry" + round + ".timerQueued", refusing.queue.size());
                }
                obs("D", "deferrals", t.metrics().get("tiervec.deferredBuilds") >= 3);
            }
        }
        // E: the sink of the host is bound when the tier is made; the counters are asked once per name and receive each increment
        {
            Host host = new Host();
            host.sinked.set(true);
            try (TieredIndex t = new TieredIndex(DIM, Metric.L2, config(), host)) {
                obs("E", "counters", String.join(",", host.counterNames));
                obs("E", "gauges", String.join(",", host.gaugeNames));
                fill(t, 0, 45);
                obs("E", "seals", host.counted.get("tiervec.seals").get());
                obs("E", "sealedVectors", host.counted.get("tiervec.sealedVectors").get());
                obs("E", "backpressureWaits", host.counted.get("tiervec.backpressureWaits").get());
            }
        }
        // F: a permit for each build, of its kind, released when the build ended
        {
            Host host = new Host();
            try (TieredIndex t = new TieredIndex(DIM, Metric.L2, config(), host)) {
                fill(t, 0, 41);
                fill(t, 100, 41);
                t.mergeNow();
                obs("F", "kinds", String.join(",", host.kinds));
                obs("F", "granted", host.grants.get());
                obs("F", "released", host.releases.get());
                obs("F", "segments", t.stats().segments());
            }
        }
        // G: the bytes that the tiers of the process hold (HeapShare): the room of a tier is what the limit of the process leaves beside the OTHER
        // tiers, a closed tier leaves the sum, and the budget of the host wins when it is the smaller
        {
            long max = Runtime.getRuntime().maxMemory();
            long base = HeapShare.total();
            Host host = new Host();
            TieredIndex tierA = new TieredIndex(DIM, Metric.L2, config(), host);
            TieredIndex tierB = new TieredIndex(DIM, Metric.L2, config(), host);
            obs("G", "empty.roomIsLimit", tierB.memoryRoom() == max - base);
            fill(tierA, 0, 45);
            long total = HeapShare.total();
            obs("G", "tierA.reported", total > base);
            obs("G", "tierB.roomBesideA", tierB.memoryRoom() == max - total);
            obs("G", "tierA.roomExcludesOwn", tierA.memoryRoom() == max - base);
            fill(tierB, 0, 45);
            obs("G", "tierB.reported", HeapShare.total() > total);
            obs("G", "tierB.roomExcludesOwn", tierB.memoryRoom() == max - total);
            tierA.close();
            obs("G", "tierA.closedLeavesSum", tierB.memoryRoom() == max - base);
            tierB.close();
            obs("G", "allClosed", HeapShare.total() == base);
            HostEnv small = new HostEnv() {
                public Executor executor() { return Runnable::run; }
                public Permit acquireBuild(BuildKind kind, long bytes) { return () -> {}; }
                public long memoryBudgetBytes() { return 1000L; }
            };
            try (TieredIndex c = new TieredIndex(DIM, Metric.L2, config(), small)) {
                obs("G", "budgetWins", c.memoryRoom() == 1000L);
            }
        }
        System.out.print(OUT);
    }
}
