package ai.humem.tiervec;

import java.util.Arrays;
import java.util.Map;
import java.util.SplittableRandom;
import java.util.concurrent.Executor;

/**
 * The size-threshold screen S26 (docs/SCREEN-IDEAS.md, issue #275): the seal by age of the library itself, on the real clock, for the case
 * that the screen replays on a clock of its own ({@code MemoryArm.Tier}). A tier with {@code smallLimit} 100 and {@code tailAgeMs} 50 gets
 * 150 rows, and then one row at a time with a pause of 150 ms after each; the host calls {@code maintain()} after the pause, as its timer
 * would. It prints the segments after each step, and exits with 1 unless the seals of the load hold its 150 rows and each later row became
 * a segment of its own. It changes nothing in the library and decides nothing; it shows that the tiny segments come from the library.
 */
public final class AgeSealCheck {
    private AgeSealCheck() {}

    public static void main(String[] args) throws InterruptedException {
        HostEnv inline = new HostEnv() {
            @Override public Executor executor() { return Runnable::run; }
            @Override public Permit acquireBuild(BuildKind kind, long estimatedPeakBytes) { return () -> {}; }
        };
        TieredIndex.Config c = TieredIndex.Config.fromMap(Map.of("smallLimit", "100", "tailLimit", "2000", "tailAgeMs", "50", "buildThreads", "1"));
        int dim = 16, single = 5;
        SplittableRandom r = new SplittableRandom(1);
        TieredIndex t = new TieredIndex(dim, Metric.COSINE, c, inline);
        boolean ok;
        try {
            for (int i = 0; i < 150; i++) t.add(i, unit(r, dim));
            System.out.println("AGE-SEAL step=load rows=150 segments=" + Arrays.toString(t.segmentSizes()) + " tail=" + t.stats().tailSize());
            Thread.sleep(150);
            t.maintain();
            System.out.println("AGE-SEAL step=pause segments=" + Arrays.toString(t.segmentSizes()) + " tail=" + t.stats().tailSize());
            for (int j = 0; j < single; j++) {
                t.add(1000 + j, unit(r, dim));
                Thread.sleep(150);
                t.maintain();
                System.out.println("AGE-SEAL step=row" + (j + 1) + " segments=" + Arrays.toString(t.segmentSizes()) + " tail=" + t.stats().tailSize());
            }
            // the load may already be sealed by age in parts (once 100 rows are live, a tail older than 50 ms is due), so only its total is checked
            int[] sizes = t.segmentSizes();
            TieredIndex.Stats s = t.stats();
            int n = sizes.length;
            ok = n > single && s.tailSize() == 0 && s.merges() == 0 && s.sealedVectors() == 150 + single
                    && Arrays.stream(sizes, n - single, n).allMatch(x -> x == 1) && Arrays.stream(sizes, 0, n - single).sum() == 150;
            System.out.println("AGE-SEAL result=" + (ok ? "OK" : "DIFFERENT") + " seals=" + s.seals() + " merges=" + s.merges()
                    + " sealedVectors=" + s.sealedVectors() + " expected=the 150 rows of the load, then " + single + " segments of 1 row");
        } finally {
            t.close();
        }
        if (!ok) System.exit(1);
    }

    private static float[] unit(SplittableRandom r, int dim) {
        float[] v = new float[dim];
        double n = 0;
        for (int i = 0; i < dim; i++) {
            v[i] = (float) (r.nextDouble() * 2 - 1);
            n += v[i] * v[i];
        }
        float s = (float) (1 / Math.sqrt(n));
        for (int i = 0; i < dim; i++) v[i] *= s;
        return v;
    }
}
