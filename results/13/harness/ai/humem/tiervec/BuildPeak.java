package ai.humem.tiervec;

import com.sun.management.GarbageCollectorMXBean;
import java.lang.management.ManagementFactory;
import java.lang.management.MemoryPoolMXBean;
import java.lang.management.MemoryType;
import java.lang.management.MemoryUsage;
import java.util.ArrayList;
import java.util.HashSet;
import java.util.Iterator;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.SplittableRandom;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;

/**
 * tiervec#13: the heap that one build needs at its peak against the estimate that the tier gives HostEnv.acquireBuild. Not timed.
 *
 * <p>Args: KIND ROWS DIM SQ8 MODE. KIND: seal (the tail of ROWS rows becomes a segment), merge (four segments of ROWS/4 rows become one),
 * rebuild (rebuildFrom over records that the source makes one by one), rebuild-held (the same over vectors that the host holds before).
 * MODE sample: a second thread asks for a full collection again and again while the build runs; the peak is the largest heap in use right
 * after one of those collections, so it holds live objects only and can miss a phase that is shorter than the gap between two. MODE run: the
 * build alone, for a run under a heap cap. All vectors are normal floats from a seeded generator; M 16, efConstruction 200, 4 build threads,
 * no rate limit.
 */
public final class BuildPeak {
    static final Set<String> HEAP_POOLS = new HashSet<>();
    static final List<GarbageCollectorMXBean> COLLECTORS = ManagementFactory.getPlatformMXBeans(GarbageCollectorMXBean.class);

    public static void main(String[] args) throws Exception {
        String kind = args[0];
        int rows = Integer.parseInt(args[1]), dim = Integer.parseInt(args[2]);
        boolean sq8 = args[3].equals("1"), sample = args[4].equals("sample");
        for (MemoryPoolMXBean p : ManagementFactory.getMemoryPoolMXBeans()) if (p.getType() == MemoryType.HEAP) HEAP_POOLS.add(p.getName());
        ExecutorService pool = Executors.newFixedThreadPool(4, r -> {
            Thread t = new Thread(r);
            t.setDaemon(true);
            return t;
        });
        HostEnv env = new HostEnv() {
            public java.util.concurrent.Executor executor() { return pool; }
            public Permit acquireBuild(BuildKind k, long bytes) { return () -> {}; }
        };
        GraphIndex.Params graph = GraphIndex.Params.defaults().withSq8(sq8);
        // no seal or merge starts on its own: a tail limit that is never reached, no seal by age, room for many segments
        TieredIndex.Config cfg = new TieredIndex.Config(1 << 26, 0L, 0, 64, 4, 0.3, 0, 4, Quant.NONE, graph, 4, false, 0.0);
        build("seal", 3000, dim, cfg, env).run(); // loads the classes of every path, so that the baseline holds them
        build("merge", 3000, dim, cfg, env).run();
        build("rebuild", 3000, dim, cfg, env).run();
        Job job = build(kind, rows, dim, cfg, env);
        long estimate = job.tier.estimatedBuildBytes(rows);
        long held = job.tier.bytesHeld();
        if (!sample) {
            job.run();
            System.out.printf("RUN kind=%s rows=%d dim=%d sq8=%d estimate=%d ok%n", kind, rows, dim, sq8 ? 1 : 0, estimate);
            return;
        }
        long base = fullCollections(3);
        long[] peak = {base};
        int[] samples = {0};
        boolean[] done = {false};
        long pause = rows <= 20_000 ? 1 : 5;
        Thread sampler = new Thread(() -> {
            while (!isDone(done)) {
                System.gc();
                peak[0] = Math.max(peak[0], usedAfterLastGc());
                samples[0]++;
                try {
                    Thread.sleep(pause);
                } catch (InterruptedException e) {
                    return;
                }
            }
        });
        sampler.start();
        Thread.sleep(20);
        job.run();
        synchronized (done) { done[0] = true; }
        sampler.join();
        long after = fullCollections(3);
        peak[0] = Math.max(peak[0], after);
        System.out.printf("PEAK kind=%s rows=%d dim=%d sq8=%d estimate=%d base=%d peak=%d after=%d samples=%d heldBefore=%d heldAfter=%d%n",
                kind, rows, dim, sq8 ? 1 : 0, estimate, base, peak[0], after, samples[0], held, job.tier.bytesHeld());
    }

    static boolean isDone(boolean[] done) {
        synchronized (done) { return done[0]; }
    }

    record Job(TieredIndex tier, Runnable work) {
        void run() { work.run(); }
    }

    static Job build(String kind, int rows, int dim, TieredIndex.Config cfg, HostEnv env) {
        TieredIndex t = new TieredIndex(dim, Metric.COSINE, cfg, env);
        SplittableRandom r = new SplittableRandom(rows * 31L + dim);
        switch (kind) {
            case "seal" -> {
                for (int i = 0; i < rows; i++) t.add(i, vector(dim, r));
                return new Job(t, t::sealNow);
            }
            case "merge" -> {
                int at = 0;
                for (int s = 0; s < 4; s++) {
                    for (int end = (int) ((long) rows * (s + 1) / 4); at < end; at++) t.add(at, vector(dim, r));
                    t.sealNow();
                }
                if (t.segmentSizes().length != 4) throw new IllegalStateException("segments " + t.segmentSizes().length);
                return new Job(t, () -> {
                    t.mergeNow();
                    if (t.segmentSizes().length != 1 || t.segmentSizes()[0] != rows) throw new IllegalStateException("merge");
                });
            }
            case "rebuild" -> {
                Iterable<TieredIndex.IdVector> src = () -> new Iterator<>() {
                    int i;
                    public boolean hasNext() { return i < rows; }
                    public TieredIndex.IdVector next() { return new TieredIndex.IdVector(i++, vector(dim, r)); }
                };
                return new Job(t, () -> t.rebuildFrom(src));
            }
            case "rebuild-held" -> {
                List<TieredIndex.IdVector> src = new ArrayList<>(rows);
                for (int i = 0; i < rows; i++) src.add(new TieredIndex.IdVector(i, vector(dim, r)));
                return new Job(t, () -> t.rebuildFrom(src));
            }
            default -> throw new IllegalArgumentException(kind);
        }
    }

    static float[] vector(int dim, SplittableRandom r) {
        float[] v = new float[dim];
        for (int d = 0; d < dim; d++) v[d] = (float) r.nextGaussian();
        return v;
    }

    static long fullCollections(int n) throws InterruptedException {
        for (int i = 0; i < n; i++) {
            System.gc();
            Thread.sleep(30);
        }
        return usedAfterLastGc();
    }

    /** the heap in use right after the latest collection of any collector */
    static long usedAfterLastGc() {
        long end = -1, used = 0;
        for (GarbageCollectorMXBean c : COLLECTORS) {
            var info = c.getLastGcInfo();
            if (info == null || info.getEndTime() < end) continue;
            end = info.getEndTime();
            used = 0;
            for (Map.Entry<String, MemoryUsage> e : info.getMemoryUsageAfterGc().entrySet())
                if (HEAP_POOLS.contains(e.getKey())) used += e.getValue().getUsed();
        }
        return used;
    }
}
