package ai.humem.tiervec;

import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.SplittableRandom;
import java.util.concurrent.atomic.AtomicReference;

/**
 * The checks of the JVector arm of the agent-memory benchmark that a replay on one thread cannot make (issue #160): a write waits while a
 * removal holds its lock and the wait is counted, and writes and searches of several threads beside removals leave exactly the live rows. The CI
 * job "bench smoke" compiles it with the arm and runs it. Exit code 1 when a check failed.
 */
public final class JVectorMemoryArmCheck {
    private static final int DIM = 16, THREADS = 4, IDS = 200, WRITES = 1500;
    private static int checks, failures;
    /** while true a failure is counted and not printed: the check of the check */
    private static boolean quiet;

    private static synchronized void check(boolean ok, String what) {
        checks++;
        if (!ok && failures++ < 20 && !quiet) System.out.println("SELFCHECK-FAILURE " + what);
    }

    private static float[] unit(SplittableRandom r) {
        float[] v = new float[DIM];
        double n = 0;
        for (int i = 0; i < DIM; i++) {
            v[i] = (float) (r.nextDouble() - 0.5);
            n += v[i] * v[i];
        }
        for (int i = 0; i < DIM; i++) v[i] /= (float) Math.sqrt(n);
        return v;
    }

    public static void main(String[] args) throws Exception {
        waitIsCounted();
        writersAndSearchersBesideRemovals();
        shortAnswers();
        shortAnswersAreCounted();
        System.out.println("SELFCHECK-SUMMARY jvector checks=" + checks + " failures=" + failures);
        System.exit(failures == 0 && checks > 0 ? 0 : 1);
    }

    /**
     * Evidence for the short answers of collections of 20 rows, printed and not a check: updates whose vectors move from cluster to cluster,
     * and for the first search with fewer than 10 of the 20 live ids, the base layer as a walk from the entry node finds it.
     */
    private static void shortAnswers() {
        for (String removeAt : new String[] {"0.2", "0.05"}) {
            long searches = 0, shortOnes = 0;
            String first = null;
            for (int seed = 0; seed < 20; seed++) {
                SplittableRandom r = new SplittableRandom(seed);
                float[][] centres = {unit(r), unit(r), unit(r), unit(r)};
                try (JVectorMemoryArm arm = new JVectorMemoryArm(DIM, Map.of("removeAt", removeAt))) {
                    for (int i = 0; i < 420; i++) {
                        float[] v = unit(r), centre = centres[(i / 40) % centres.length];
                        double n = 0;
                        for (int d = 0; d < DIM; d++) {
                            v[d] = centre[d] + 0.3f * v[d];
                            n += v[d] * v[d];
                        }
                        for (int d = 0; d < DIM; d++) v[d] /= (float) Math.sqrt(n);
                        arm.put(i < 20 ? i : r.nextInt(20), v);
                        arm.maintain();
                        if (i < 20) continue;
                        int hits = arm.search(unit(r), 10, null).length;
                        searches++;
                        if (hits < 10 && shortOnes++ == 0)
                            first = "seed=" + seed + " write=" + i + " hits=" + hits + " " + arm.reachability();
                    }
                }
            }
            System.out.println("jvector short answers removeAt=" + removeAt + " searches=" + searches + " short="
                    + shortOnes + (first == null ? "" : " first: " + first));
        }
    }

    /**
     * 200 unfiltered searches for ten hits. The arm does not promise ten (issue #160, {@link MemoryArm#fullAnswers}): after removals a graph can
     * hold live rows that a walk from the entry node does not reach, and then every search of that graph returns the same few hits (issue #433: a
     * run with 602 live rows returned 2 for all 200 searches, and the same check passed on a rerun). So a short answer is counted and printed, not
     * failed. What is checked: at least one hit when a row is live, never more than ten, no id that is not live, the score of each hit, and
     * distinct ids. Returns the count line.
     */
    static String unfilteredAnswers(MemoryArm arm, Map<Long, float[]> all, SplittableRandom r) {
        int searches = 200, shortOnes = 0, fewest = 10;
        for (int i = 0; i < searches; i++) {
            float[] q = unit(r);
            Hit[] hits = arm.search(q, 10, null);
            int most = Math.min(10, all.size());
            check(
                    hits.length <= most && (hits.length > 0 || all.isEmpty()),
                    "between 1 and " + most + " hits: " + hits.length);
            if (hits.length < most) shortOnes++;
            fewest = Math.min(fewest, hits.length);
            check(java.util.Arrays.stream(hits).mapToLong(Hit::id).distinct().count() == hits.length, "distinct ids");
            for (Hit h : hits) {
                check(
                        all.containsKey(h.id()) && Math.abs(h.score() - LiveRows.cosine(q, all.get(h.id()))) < 1e-4,
                        "a live id with its score: " + h);
            }
        }
        return "unfiltered searches=" + searches + " short=" + shortOnes + " fewestHits=" + fewest;
    }

    /** a short answer is counted and not failed, and a wrong one still fails: an arm that returns 2 live rows, one id twice, or a dead id */
    private static void shortAnswersAreCounted() {
        Map<Long, float[]> all = new HashMap<>();
        SplittableRandom r = new SplittableRandom(5);
        for (long id = 0; id < 30; id++) all.put(id, unit(r));
        int before = failures;
        String line = unfilteredAnswers(new Stub(all, 2, false), all, new SplittableRandom(6));
        check(
                failures == before && line.contains("short=200") && line.contains("fewestHits=2"),
                "a short answer is counted, not failed: " + line);
        before = failures;
        int checksBefore = checks;
        quiet = true;
        unfilteredAnswers(new Stub(all, 2, true), all, new SplittableRandom(6));
        quiet = false;
        int failed = failures - before;
        checks = checksBefore;
        failures = before;
        check(failed > 0, "a hit with a wrong id is still a failure");
    }

    /** an arm that returns the first {@code n} live rows, or ids that are not live */
    private record Stub(Map<Long, float[]> rows, int n, boolean dead) implements MemoryArm {
        @Override
        public void put(long id, float[] v) {}

        @Override
        public void delete(long id) {}

        @Override
        public Hit[] search(float[] q, int k, java.util.function.LongPredicate allow) {
            Hit[] h = new Hit[n];
            for (int i = 0; i < n; i++) h[i] = new Hit(dead ? 1000 + i : i, 0f);
            if (!dead) for (int i = 0; i < n; i++) h[i] = new Hit(i, (float) LiveRows.cosine(q, rows.get((long) i)));
            return h;
        }

        @Override
        public long bytesHeld() {
            return 0;
        }

        @Override
        public void close() {}
    }

    private static void waitIsCounted() throws InterruptedException {
        SplittableRandom r = new SplittableRandom(1);
        try (JVectorMemoryArm arm = new JVectorMemoryArm(DIM, Map.of())) {
            for (int i = 0; i < 100; i++) arm.put(i, unit(r));
            check(arm.writerWaits() == 0, "no write waits while no removal runs");
            Thread writer = new Thread(() -> arm.put(1000, unit(new SplittableRandom(2))));
            arm.writeLockOfRemoval().writeLock().lock();
            try {
                writer.start();
                long deadline = System.nanoTime() + 30_000_000_000L;
                while (!arm.writeLockOfRemoval().hasQueuedThread(writer) && System.nanoTime() < deadline)
                    Thread.onSpinWait();
                check(arm.writeLockOfRemoval().hasQueuedThread(writer), "a write waits while a removal holds the lock");
            } finally {
                arm.writeLockOfRemoval().writeLock().unlock();
            }
            writer.join(30_000);
            check(
                    !writer.isAlive() && arm.writerWaits() == 1 && arm.writerWaitNanos() > 0,
                    "the wait is counted: " + arm.writerWaits());
        }
    }

    private static void writersAndSearchersBesideRemovals() throws InterruptedException {
        AtomicReference<Throwable> error = new AtomicReference<>();
        List<Map<Long, float[]>> live = new ArrayList<>();
        try (JVectorMemoryArm arm = new JVectorMemoryArm(DIM, Map.of("removeAt", "0.05"))) {
            List<Thread> threads = new ArrayList<>();
            for (int t = 0; t < THREADS; t++) {
                int thread = t;
                Map<Long, float[]> mine = new HashMap<>();
                live.add(mine);
                threads.add(new Thread(() -> {
                    SplittableRandom r = new SplittableRandom(100 + thread);
                    try {
                        for (int i = 0; i < WRITES; i++) {
                            long id = (long) thread * IDS
                                    + r.nextInt(IDS); // the ids of one thread, so no two writes of an id run together
                            if (mine.containsKey(id) && r.nextInt(3) == 0) {
                                arm.delete(id);
                                mine.remove(id);
                            } else {
                                float[] v = unit(r);
                                arm.put(id, v);
                                mine.put(id, v);
                            }
                            arm.maintain();
                            if (i % 10 == 0) {
                                float[] q = unit(r);
                                arm.search(q, 10, null);
                                long[] one = {id};
                                Hit[] hits = arm.search(q, 1, Violations.only(one));
                                check(
                                        mine.containsKey(id)
                                                ? hits.length == 1
                                                        && Math.abs(hits[0].score() - LiveRows.cosine(q, mine.get(id)))
                                                                < 1e-4
                                                : hits.length == 0,
                                        "a thread reads its own write of the id " + id);
                            }
                        }
                    } catch (Throwable e) {
                        error.compareAndSet(null, e);
                    }
                }));
            }
            threads.forEach(Thread::start);
            for (Thread t : threads) t.join(120_000);
            check(threads.stream().noneMatch(Thread::isAlive), "every thread ended");
            if (error.get() != null) error.get().printStackTrace();
            check(error.get() == null, "no thread failed: " + error.get());

            Map<Long, float[]> all = new HashMap<>();
            live.forEach(all::putAll);
            SplittableRandom r = new SplittableRandom(7);
            for (Map.Entry<Long, float[]> e : all.entrySet()) {
                float[] q = unit(r);
                Hit[] hits = arm.search(q, 1, Violations.only(new long[] {e.getKey()}));
                check(
                        hits.length == 1 && Math.abs(hits[0].score() - LiveRows.cosine(q, e.getValue())) < 1e-4,
                        "the live id " + e.getKey() + " is held");
            }
            System.out.println("jvector concurrent check " + unfilteredAnswers(arm, all, r) + " " + arm.reachability());
            check(arm.counters().get("removals") > 0, "removals ran: " + arm.counters());
            System.out.println("jvector concurrent check " + arm.counters() + " live=" + all.size());
        }
    }
}
