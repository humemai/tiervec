package ai.humem.tiervec;

import java.lang.management.ManagementFactory;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.SplittableRandom;
import javax.management.ObjectName;

/**
 * tiervec#227: the heap that one tier takes against what bytesHeld() reports, and the classes that make up the difference.
 * Args: TIERS ROWS DIM [histogram]. Heap: used heap after full collections minus a baseline in the same JVM. Not timed.
 */
public final class TierHeap {
    public static void main(String[] args) throws Exception {
        int tiers = Integer.parseInt(args[0]), rows = Integer.parseInt(args[1]), dim = Integer.parseInt(args[2]);
        boolean histogram = args.length > 3;
        HostEnv env = new HostEnv() {
            public java.util.concurrent.Executor executor() { return Runnable::run; }
            public Permit acquireBuild(BuildKind kind, long bytes) { return () -> {}; }
        };
        List<TieredIndex> keep = new ArrayList<>(tiers);
        make(dim, rows, env, new SplittableRandom(0)).close(); // loads the classes, so that the baseline holds them
        Map<String, long[]> h0 = histogram ? histogram() : null;
        long base = used();
        SplittableRandom r = new SplittableRandom(1);
        for (int i = 0; i < tiers; i++) keep.add(make(dim, rows, env, r));
        long heap = used() - base;
        long held = 0;
        for (TieredIndex t : keep) held += t.bytesHeld();
        System.out.printf("tiers=%d rows=%d dim=%d heapPerTier=%d bytesHeldPerTier=%d difference=%d%n", tiers, rows, dim,
                heap / tiers, held / tiers, (heap - held) / tiers);
        if (histogram) {
            Map<String, long[]> h1 = histogram();
            List<Object[]> d = new ArrayList<>();
            for (Map.Entry<String, long[]> e : h1.entrySet()) {
                long[] before = h0.getOrDefault(e.getKey(), new long[2]);
                d.add(new Object[] {e.getKey(), e.getValue()[0] - before[0], e.getValue()[1] - before[1]});
            }
            d.sort((a, b) -> Long.compare((long) b[2], (long) a[2]));
            System.out.println("bytesPerTier instancesPerTier class");
            for (Object[] o : d.subList(0, Math.min(30, d.size())))
                System.out.printf("%10.0f %8.2f %s%n", (long) o[2] / (double) tiers, (long) o[1] / (double) tiers, o[0]);
        }
        for (TieredIndex t : keep) t.close();
    }

    static TieredIndex make(int dim, int rows, HostEnv env, SplittableRandom r) {
        TieredIndex t = new TieredIndex(dim, Metric.COSINE, TieredIndex.Config.defaults(), env);
        for (int i = 0; i < rows; i++) {
            float[] v = new float[dim];
            for (int d = 0; d < dim; d++) v[d] = (float) r.nextDouble() - 0.5f;
            t.add(i, v);
        }
        return t;
    }

    static long used() throws InterruptedException {
        for (int i = 0; i < 4; i++) { System.gc(); Thread.sleep(50); }
        return ManagementFactory.getMemoryMXBean().getHeapMemoryUsage().getUsed();
    }

    static Map<String, long[]> histogram() throws Exception {
        String s = (String) ManagementFactory.getPlatformMBeanServer().invoke(new ObjectName("com.sun.management:type=DiagnosticCommand"),
                "gcClassHistogram", new Object[] {new String[0]}, new String[] {String[].class.getName()});
        Map<String, long[]> m = new HashMap<>();
        for (String line : s.split("\n")) {
            String[] f = line.trim().split("\\s+");
            if (f.length >= 4 && f[0].endsWith(":")) m.put(f[3], new long[] {Long.parseLong(f[1]), Long.parseLong(f[2])});
        }
        return m;
    }
}
