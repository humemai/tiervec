package ai.humem.tiervec;

import java.io.IOException;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.nio.channels.FileChannel;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.StandardOpenOption;
import java.util.ArrayList;
import java.util.IdentityHashMap;
import java.util.List;
import java.util.Map;
import java.util.Properties;
import java.util.SplittableRandom;

/**
 * Research only, screens S23 and S24 (issue #161), moved here from OutsideConfirm of S23 unchanged. The vectors of a real set by cluster, as scripts/prep_pool.py writes them. For each cluster the seed picks {@value #FILTERED} queries of
 * the filtered searches and {@code held} queries of the runbook, which are never rows; the other vectors are the pool of the rows.
 */
final class RealPool implements Runbook.Pool {
    /** as in screen S23 (OutsideConfirm on its branch): the dimension, the clusters, and the filtered queries per cluster */
    static final int DIM = 768, CLUSTERS = 8, FILTERED = 25;

    private final float[][] centres = new float[CLUSTERS][];
    private final List<List<float[]>> free = new ArrayList<>();
    private final float[][][] queries = new float[CLUSTERS][][];
    /** the queries of the filtered searches, the same at every checkpoint */
    final float[][][] filtered = new float[CLUSTERS][FILTERED][];
    /** the cluster of every vector of the set */
    final Map<float[], Integer> cluster = new IdentityHashMap<>();

    private final String meta;

    RealPool(Path dir, long seed, int held) throws IOException {
        Properties p = new Properties();
        try (var in = Files.newBufferedReader(dir.resolve("meta.properties"))) {
            p.load(in);
        }
        StringBuilder m = new StringBuilder();
        p.stringPropertyNames().stream()
                .sorted()
                .forEach(k -> m.append(k).append('=').append(p.getProperty(k)).append(' '));
        int count = Integer.parseInt(p.getProperty("count"));
        if (Integer.parseInt(p.getProperty("dim")) != DIM || Integer.parseInt(p.getProperty("clusters")) != CLUSTERS) {
            throw new IllegalArgumentException("the set needs " + DIM + " dimensions and " + CLUSTERS + " clusters");
        }
        byte[] label = Files.readAllBytes(dir.resolve("cluster.u8"));
        if (label.length != count)
            throw new IllegalArgumentException(
                    "cluster.u8 has " + label.length + " bytes, the set " + count + " vectors");
        float[][] c = read(dir.resolve("centres.f32"), CLUSTERS);
        System.arraycopy(c, 0, centres, 0, CLUSTERS);
        float[][] all = read(dir.resolve("pool.f32"), count);
        List<List<float[]>> of = new ArrayList<>();
        for (int i = 0; i < CLUSTERS; i++) of.add(new ArrayList<>());
        for (int i = 0; i < count; i++) {
            of.get(label[i]).add(all[i]);
            cluster.put(all[i], (int) label[i]);
        }
        for (int i = 0; i < CLUSTERS; i++) {
            List<float[]> mine = of.get(i);
            if (mine.size() <= FILTERED + held)
                throw new IllegalStateException("cluster " + i + " has only " + mine.size() + " vectors");
            SplittableRandom r = new SplittableRandom(18_000_000L + 1000 * seed + i);
            for (int j = 0; j < FILTERED + held; j++)
                java.util.Collections.swap(mine, j, j + r.nextInt(mine.size() - j));
            for (int j = 0; j < FILTERED; j++) filtered[i][j] = mine.get(j);
            queries[i] = mine.subList(FILTERED, FILTERED + held).toArray(new float[0][]);
            List<float[]> rest = new ArrayList<>(mine.subList(FILTERED + held, mine.size()));
            free.add(rest);
            m.append("pool").append(i).append('=').append(rest.size()).append(' ');
        }
        meta = m.append("filteredPerCluster=")
                .append(FILTERED)
                .append(" heldPerCluster=")
                .append(held)
                .toString();
    }

    private static float[][] read(Path file, int rows) throws IOException {
        if (Files.size(file) != (long) rows * DIM * 4) throw new IllegalArgumentException(file + " has the wrong size");
        float[][] v = new float[rows][DIM];
        ByteBuffer b = ByteBuffer.allocateDirect(2048 * DIM * 4).order(ByteOrder.LITTLE_ENDIAN);
        try (FileChannel ch = FileChannel.open(file, StandardOpenOption.READ)) {
            for (int row = 0; row < rows; ) {
                int take = Math.min(2048, rows - row);
                b.clear().limit(take * DIM * 4);
                while (b.hasRemaining()) if (ch.read(b) < 0) throw new IOException(file + " ends early");
                b.flip();
                var f = b.asFloatBuffer();
                for (int i = 0; i < take; i++) {
                    f.get(v[row]);
                    RealData.check(file, row, v[row], true);
                    row++;
                }
            }
        }
        return v;
    }

    String describe() {
        return meta;
    }

    @Override
    public float[][] centres() {
        return centres;
    }

    @Override
    public float[] take(int c, SplittableRandom r) {
        List<float[]> mine = free.get(c);
        if (mine.isEmpty()) throw new IllegalStateException("the pool of cluster " + c + " is empty");
        int i = r.nextInt(mine.size());
        float[] v = mine.get(i), last = mine.remove(mine.size() - 1);
        if (i < mine.size()) mine.set(i, last);
        return v;
    }

    @Override
    public void give(int c, float[] v) {
        free.get(c).add(v);
    }

    @Override
    public float[] query(int c, SplittableRandom r) {
        return queries[c][r.nextInt(queries[c].length)];
    }
}
