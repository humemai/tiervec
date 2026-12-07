package com.humemai.vec.harness;

import com.humemai.vec.Metric;

import java.io.DataInputStream;
import java.io.DataOutputStream;
import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.Paths;
import java.nio.file.StandardCopyOption;
import java.util.concurrent.ForkJoinPool;
import java.util.stream.IntStream;

/** Exact top-K ground truth by brute force (row index = id), cached under GT_DIR, written atomically (tmp file then move). */
public final class GroundTruth {
    public static final Path GT_DIR = Paths.get(System.getenv().getOrDefault("OWNVEC_GT", "~/build-scratch/own-vector-20261107/gt"));
    public static final int K = 100;
    private static final int MAGIC = 0x47543031; // GT01

    private GroundTruth() {}

    /** [query][rank] = base row, best first, ties to the lower row */
    public static int[][] get(Datasets ds, int n, int threads) throws IOException {
        final int nq = ds.queries.length;
        final Path f = GT_DIR.resolve(String.format("%s-n%d-nq%d-%s-k%d.gt", ds.name, n, nq, ds.metric.name().toLowerCase(), K));
        if (Files.exists(f)) {
            try (DataInputStream in = new DataInputStream(new java.io.BufferedInputStream(Files.newInputStream(f), 1 << 20))) {
                if (in.readInt() != MAGIC) throw new IOException("bad magic " + f);
                final int q = in.readInt(), k = in.readInt();
                if (q != nq || k != K) throw new IOException("shape mismatch " + f);
                final int[][] g = new int[q][k];
                for (int i = 0; i < q; i++) for (int j = 0; j < k; j++) g[i][j] = in.readInt();
                return g;
            }
        }
        final int[][] g = compute(ds, n, threads);
        Files.createDirectories(GT_DIR);
        final Path tmp = GT_DIR.resolve(f.getFileName() + ".tmp" + ProcessHandle.current().pid());
        try (DataOutputStream out = new DataOutputStream(new java.io.BufferedOutputStream(Files.newOutputStream(tmp), 1 << 20))) {
            out.writeInt(MAGIC); out.writeInt(nq); out.writeInt(K);
            for (final int[] r : g) for (final int v : r) out.writeInt(v);
        }
        Files.move(tmp, f, StandardCopyOption.ATOMIC_MOVE);
        return g;
    }

    static int[][] compute(Datasets ds, int n, int threads) {
        final Metric m = ds.metric;
        final float[] inv = new float[n];
        if (m == Metric.COSINE) for (int i = 0; i < n; i++) { final float nr = Vec.norm(ds.row(i)); inv[i] = nr == 0f ? 0f : 1f / nr; }
        final int nq = ds.queries.length;
        final int[][] g = new int[nq][];
        final ForkJoinPool pool = new ForkJoinPool(Math.max(1, threads));
        try {
            pool.submit(() -> IntStream.range(0, nq).parallel().forEach(qi -> {
                final float[] q = ds.queries[qi];
                final float qn = m == Metric.COSINE ? Vec.norm(q) : 1f;
                final float qi_inv = qn == 0f ? 0f : 1f / qn;
                final TopK top = new TopK(K);
                for (int i = 0; i < n; i++) {
                    final float s;
                    switch (m) {
                        case L2: s = -Vec.l2sq(q, ds.row(i)); break;
                        case DOT: s = Vec.dot(q, ds.row(i)); break;
                        default: s = Vec.dot(q, ds.row(i)) * inv[i] * qi_inv;
                    }
                    top.offer(i, s);
                }
                final com.humemai.vec.Hit[] h = top.drain();
                final int[] r = new int[K];
                for (int j = 0; j < K; j++) r[j] = (int) h[j].id();
                g[qi] = r;
            })).join();
        } finally { pool.shutdown(); }
        return g;
    }

    /** mean over queries of |returned top-k ids intersect truth top-k| / k */
    public static double recall(int[][] gt, long[][] returned, int k) {
        long hit = 0;
        for (int qi = 0; qi < returned.length; qi++) {
            for (final long id : returned[qi]) for (int j = 0; j < k; j++) if (gt[qi][j] == id) { hit++; break; }
        }
        return hit / (double) ((long) returned.length * k);
    }
}
