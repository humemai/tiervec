package ai.humem.tiervec;

import static org.junit.jupiter.api.Assertions.assertArrayEquals;
import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertTrue;

import java.util.HashSet;
import java.util.Random;
import java.util.Set;
import java.util.concurrent.Executor;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.RejectedExecutionException;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicInteger;
import java.util.concurrent.atomic.AtomicReference;
import java.util.function.LongPredicate;
import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.Timeout;

/**
 * The exact scans of one search run together on the host's executor (issue #321, option A): the answer does not depend on the number of threads
 * that run them (the calling thread alone, or helpers beside it), with and without SQ8 codes, for a filter that makes every segment scan, for a filter
 * with a count, and for a filter that lets the walk answer. A delete that lands during the scans (issue #230) is never returned and never costs a hit.
 */
@Timeout(value = 5, unit = TimeUnit.MINUTES)
class ParallelScanTest {
    private static final int DIM = 16, N = 6000, SEGMENT = 1000, K = 10;

    /** the executor of a host that runs tasks inline while the tier is built, then refuses them (the calling thread does everything) or runs them on a pool */
    private static final class Host implements HostEnv {
        final ExecutorService pool = Executors.newFixedThreadPool(4, r -> {
            Thread t = new Thread(r, "scan-test");
            t.setDaemon(true);
            return t;
        });
        volatile int mode; // 0 inline, 1 refuse, 2 pool
        final Executor executor = task -> {
            switch (mode) {
                case 0 -> task.run();
                case 1 -> throw new RejectedExecutionException("test");
                default -> pool.execute(task);
            }
        };

        @Override
        public Executor executor() {
            return executor;
        }

        @Override
        public Permit acquireBuild(BuildKind kind, long estimatedPeakBytes) {
            return () -> {};
        }
    }

    private static float[][] vectors() {
        Random r = new Random(7);
        float[][] v = new float[N][DIM];
        for (float[] x : v) for (int j = 0; j < DIM; j++) x[j] = (float) r.nextGaussian();
        return v;
    }

    private static TieredIndex build(Host host, float[][] v, boolean sq8) {
        TieredIndex.Config cfg = TieredIndex.Config.defaults()
                .withTail(SEGMENT, 100)
                .withMaxSegments(100)
                .withMergeTriggerRatio(0.0)
                .withSplitBeam(false)
                .withGraph(new GraphIndex.Params(16, 100, 100, 1.0f, sq8, 42L, 0));
        TieredIndex t = new TieredIndex(DIM, Metric.L2, cfg, host);
        for (int i = 0; i < N; i++) {
            t.add(i, v[i]);
            if ((i + 1) % SEGMENT == 0) t.sealNow();
        }
        return t;
    }

    private static float[] query(Random r) {
        float[] q = new float[DIM];
        for (int j = 0; j < DIM; j++) q[j] = (float) r.nextGaussian();
        return q;
    }

    private record Counted(LongPredicate p, long count) implements SizedIdFilter {
        @Override
        public boolean test(long id) {
            return p.test(id);
        }

        @Override
        public long allowedCount() {
            return count;
        }
    }

    @Test
    void theAnswerDoesNotDependOnTheThreadsThatScan() {
        float[][] v = vectors();
        LongPredicate rare = id -> id % 250 == 3; // share 0.004: every segment scans
        LongPredicate common = id -> id % 2 == 0; // share 0.5: the walk answers
        SizedIdFilter few =
                new Counted(id -> id % 700 == 5, 9); // a count of at most ef: every segment scans on the hint
        for (boolean sq8 : new boolean[] {true, false}) {
            Host host = new Host();
            try (TieredIndex t = build(host, v, sq8)) {
                assertEquals(6, t.segmentCount());
                Random r = new Random(5);
                float[][] qs = new float[40][];
                for (int i = 0; i < qs.length; i++) qs[i] = query(r);
                LongPredicate[] filters = {rare, common, few, null};
                for (double below : new double[] {0.02, 1.0}) {
                    t.filterScanBelow(below);
                    for (LongPredicate f : filters) {
                        host.mode = 1;
                        long helped = t.metrics().get("tiervec.scanJobsOnHelpers");
                        Hit[][] alone = new Hit[qs.length][];
                        for (int i = 0; i < qs.length; i++) alone[i] = t.search(qs[i], K, f);
                        assertEquals(
                                helped,
                                t.metrics().get("tiervec.scanJobsOnHelpers"),
                                "a refusing executor leaves every scan to the caller");
                        host.mode = 2;
                        for (int i = 0; i < qs.length; i++)
                            assertArrayEquals(
                                    alone[i], t.search(qs[i], K, f), "sq8 " + sq8 + " below " + below + " query " + i);
                        host.mode = 0; // inline: the task runs on the caller at once, the same answers again
                        for (int i = 0; i < qs.length; i++)
                            assertArrayEquals(alone[i], t.search(qs[i], K, f), "inline, sq8 " + sq8 + " query " + i);
                    }
                }
                assertTrue(
                        t.metrics().get("tiervec.searchesWithParallelScan") > 0, "searches had scans to run together");
                assertTrue(
                        t.metrics().get("tiervec.scanJobsOnHelpers") > 0,
                        "a task of the pool ran a scan in some search");
                // the answers are the exact ones, not only equal to each other: the rare filter's top K are the K
                // nearest of its ids
                t.filterScanBelow(0.02);
                host.mode = 2;
                for (int i = 0; i < 10; i++) {
                    Set<Long> got = new HashSet<>();
                    for (Hit h : t.search(qs[i], K, rare)) got.add(h.id());
                    Set<Long> want = exactTop(v, qs[i], rare);
                    if (!sq8) assertEquals(want, got, "exact on fp32, query " + i);
                    else assertTrue(overlap(want, got) >= 9, "the scan on codes rescores a short list, query " + i);
                }
            } finally {
                host.pool.shutdownNow();
            }
        }
    }

    @Test
    void aDeleteDuringTheScansIsNeverReturnedAndCostsNoHit() throws Exception {
        float[][] v = vectors();
        for (boolean sq8 : new boolean[] {true, false}) {
            Host host = new Host();
            try (TieredIndex t = build(host, v, sq8)) {
                host.mode = 2;
                t.filterScanBelow(0.02);
                LongPredicate rare = id -> id % 50 == 3; // 120 ids in all, a scan in every segment
                final AtomicInteger deletedUpTo = new AtomicInteger(-1); // every rare id up to this one is deleted
                final AtomicBoolean stop = new AtomicBoolean();
                final AtomicReference<Throwable> err = new AtomicReference<>();
                Thread deleter = new Thread(() -> {
                    try {
                        for (int id = 3; id < N - 60 * 50 && !stop.get(); id += 50) {
                            t.delete(id);
                            deletedUpTo.set(id);
                            Thread.sleep(1);
                        }
                    } catch (Throwable e) {
                        err.set(e);
                    }
                });
                deleter.start();
                Random r = new Random(9);
                int searches = 0;
                while (deleter.isAlive() && err.get() == null) {
                    int before = deletedUpTo.get();
                    Hit[] h = t.search(query(r), K, rare);
                    searches++;
                    assertEquals(K, h.length, "a delete that lands in a scan costs no hit: 60 live ids at least pass");
                    Set<Long> seen = new HashSet<>();
                    for (Hit x : h) {
                        assertTrue(rare.test(x.id()));
                        assertFalse(
                                x.id() <= before,
                                "id " + x.id() + " was deleted before the search began (up to " + before + ")");
                        assertTrue(seen.add(x.id()), "twice " + x.id());
                    }
                }
                stop.set(true);
                deleter.join();
                if (err.get() != null) throw new AssertionError(err.get());
                assertTrue(searches > 5, "searches " + searches);
                // after the deletes the parallel answer is the sequential one
                host.mode = 1;
                Random q = new Random(21);
                float[][] qs = new float[20][];
                Hit[][] alone = new Hit[qs.length][];
                for (int i = 0; i < qs.length; i++) {
                    qs[i] = query(q);
                    alone[i] = t.search(qs[i], K, rare);
                }
                host.mode = 2;
                for (int i = 0; i < qs.length; i++)
                    assertArrayEquals(alone[i], t.search(qs[i], K, rare), "after the deletes, query " + i);
            } finally {
                host.pool.shutdownNow();
            }
        }
    }

    @Test
    void aSearchWithAContextScansOnItsOwnThread() {
        float[][] v = vectors();
        Host host = new Host();
        try (TieredIndex t = build(host, v, true)) {
            host.mode = 2;
            t.filterScanBelow(0.02);
            long before = t.metrics().get("tiervec.searchesWithParallelScan");
            SearchContext never = () -> false;
            Random r = new Random(3);
            for (int i = 0; i < 10; i++) t.search(query(r), K, id -> id % 250 == 3, never);
            assertEquals(
                    before,
                    t.metrics().get("tiervec.searchesWithParallelScan"),
                    "the poll of a context is one thread's");
        } finally {
            host.pool.shutdownNow();
        }
    }

    private static int overlap(Set<Long> a, Set<Long> b) {
        int c = 0;
        for (long x : a) if (b.contains(x)) c++;
        return c;
    }

    private static Set<Long> exactTop(float[][] v, float[] q, LongPredicate allow) {
        double[] d = new double[N];
        Long[] order = new Long[N];
        for (int i = 0; i < N; i++) {
            order[i] = (long) i;
            double s = 0;
            for (int j = 0; j < DIM; j++) s += (double) (v[i][j] - q[j]) * (v[i][j] - q[j]);
            d[i] = allow.test(i) ? s : Double.MAX_VALUE;
        }
        java.util.Arrays.sort(order, (a, b) -> Double.compare(d[(int) (long) a], d[(int) (long) b]));
        Set<Long> out = new HashSet<>();
        for (int i = 0; i < K; i++) out.add(order[i]);
        return out;
    }
}
