package ai.humem.tiervec;

import java.lang.management.ManagementFactory;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.List;
import java.util.SplittableRandom;

/**
 * The child of {@link SealedHeapRegionsTest}: builds {@code count} collections of {@code rows} rows on the defaults (each ends as one sealed
 * segment), checkpoints and closes them, opens them all again, and prints the live heap per open collection after four calls of
 * {@code System.gc()} (the measure of {@code idleHeapBytes} in gate 3 of #331). The JVM flags of the parent say which collector and which
 * region size.
 */
public final class SealedHeapChild {

    public static void main(String[] a) throws Exception {
        final int dim = Integer.parseInt(a[0]),
            rows = Integer.parseInt(a[1]),
            count = Integer.parseInt(a[2]);
        final Path root = Path.of(a[3]);
        final TieredIndex.Config cfg = TieredIndex.Config.defaults();
        // one collection that is not measured, so that the classes are loaded and its garbage is gone before the first reading
        build(cfg, dim, 1200, 99, null).close();
        for (int c = 0; c < count; c++) build(cfg, dim, rows, c, root.resolve("t" + c)).close();
        final long before = heapUsed();
        final List<TieredIndex> open = new ArrayList<>();
        for (int c = 0; c < count; c++) open.add(TieredIndex.open(root.resolve("t" + c), cfg));
        for (TieredIndex t : open) if (!t.awaitIdle(600_000)) throw new IllegalStateException("a tier did not become idle");
        final long after = heapUsed();
        System.out.println(
            "PER=" +
                (after - before) / count +
                " HELD=" +
                open.get(0).bytesHeld() +
                " SEGMENTS=" +
                open.get(0).segmentCount() +
                " TAIL=" +
                open.get(0).pendingTail()
        );
        for (TieredIndex t : open) t.close();
        System.exit(0);
    }

    private static TieredIndex build(TieredIndex.Config cfg, int dim, int rows, int seed, Path checkpointTo) throws Exception {
        final TieredIndex t = new TieredIndex(dim, Metric.COSINE, cfg);
        final SplittableRandom r = new SplittableRandom(seed);
        List<TieredIndex.IdVector> adds = new ArrayList<>();
        for (int i = 0; i < rows; i++) {
            final float[] v = new float[dim];
            for (int j = 0; j < dim; j++) v[j] = (float) r.nextDouble() - 0.5f;
            adds.add(new TieredIndex.IdVector(seed * 1_000_000L + i, v));
            if (adds.size() == 500 || i == rows - 1) {
                t.apply(new TieredIndex.Batch(adds, List.of()));
                adds = new ArrayList<>();
            }
        }
        if (!t.awaitIdle(600_000)) throw new IllegalStateException("a tier did not become idle");
        if (checkpointTo != null) {
            Files.createDirectories(checkpointTo);
            t.checkpoint(checkpointTo);
        }
        return t;
    }

    private static long heapUsed() throws InterruptedException {
        for (int i = 0; i < 4; i++) {
            System.gc();
            Thread.sleep(150);
        }
        return ManagementFactory.getMemoryMXBean().getHeapMemoryUsage().getUsed();
    }
}
