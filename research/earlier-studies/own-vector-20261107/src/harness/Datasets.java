package com.humemai.vec.harness;

import com.humemai.vec.Metric;

import java.io.IOException;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.nio.channels.FileChannel;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.Paths;
import java.util.Random;
import java.util.regex.Matcher;
import java.util.regex.Pattern;

/**
 * Dataset readers and seeded synthetic generators.
 * Names: sift128, dbpedia768, dbpedia256, dbpedia1536 (100k rows each), sift128m (1000000 rows, fix2: sift128-1000000) and dbpedia1536m (999000 rows, amendment 2: dbpedia-openai3-1536-1000000 is the 1M source minus its 1000 held-out queries) (npy files of vector-quant-screen-20261025 under DATA_ROOT; fvecs also read when base.fvecs/q.fvecs exist in the dir),
 * synth-random-D (random normalized, COSINE), synth-cluster-D (clustered, normalized, COSINE). Synthetic: seed fixed (20261107), base rows are a pure function of (D, row).
 */
public final class Datasets {
    public static final Path DATA_ROOT = Paths.get(System.getenv().getOrDefault("OWNVEC_DATA", "~/build-scratch/vector-quant-screen/data"));
    public static final long SEED = 20261107L;

    public final String name;
    public final Metric metric;
    public final int dim;
    public final float[][] base;
    public final float[][] queries;
    /** the base the dataset directory holds in total (rows available), n may be smaller */
    public final int rowsAvailable;
    public final String source;
    /** fix2: memory-mapped base (1 GiB segments, rows copied out on demand by row(i)); null when the base is in the heap (then base is not null) */
    private final java.nio.FloatBuffer[] maps;
    private final int mapRows;

    private Datasets(String name, Metric metric, int dim, float[][] base, float[][] queries, int rowsAvailable, String source, java.nio.FloatBuffer[] maps, int mapRows) {
        this.name = name; this.metric = metric; this.dim = dim; this.base = base; this.queries = queries; this.rowsAvailable = rowsAvailable; this.source = source; this.maps = maps; this.mapRows = mapRows;
    }

    /** row i of the base: the stored array when the base is in the heap, a fresh copy when it is memory-mapped (so an index may keep what it is given) */
    public float[] row(int i) {
        if (base != null) return base[i];
        final int per = rowsPerSeg(dim);
        final float[] out = new float[dim];
        maps[i / per].get((i % per) * dim, out);
        return out;
    }

    /** number of base rows loaded (n) */
    public int rowCount() { return base != null ? base.length : mapRows; }

    static int rowsPerSeg(int dim) { return (int) Math.max(1L, (1L << 30) / ((long) dim * 4L)); }

    private static java.nio.FloatBuffer[] mapSegments(Path p, long off, int rows, int dim) throws IOException {
        final int per = rowsPerSeg(dim);
        final java.nio.FloatBuffer[] segs = new java.nio.FloatBuffer[(rows + per - 1) / per];
        try (FileChannel ch = FileChannel.open(p)) {
            for (int s = 0; s < segs.length; s++) {
                final int first = s * per, cnt = Math.min(per, rows - first);
                final java.nio.MappedByteBuffer mb = ch.map(FileChannel.MapMode.READ_ONLY, off + (long) first * dim * 4L, (long) cnt * dim * 4L);
                segs[s] = mb.order(ByteOrder.LITTLE_ENDIAN).asFloatBuffer();
            }
        }
        return segs;
    }

    /** one row read straight from the npy file (the reference for the memory-mapped reader in Fix2Test) */
    static float[] npyRow(Path p, int row) throws IOException {
        final int[] shape = npyShape(p);
        final long off = npyOffset;
        final float[] out = new float[shape[1]];
        final ByteBuffer b = ByteBuffer.allocate(shape[1] * 4).order(ByteOrder.LITTLE_ENDIAN);
        try (FileChannel ch = FileChannel.open(p)) {
            long pos = off + (long) row * shape[1] * 4L;
            while (b.hasRemaining()) { final int r = ch.read(b, pos); if (r < 0) throw new IOException("short read " + p); pos += r; }
        }
        b.flip();
        b.asFloatBuffer().get(out);
        return out;
    }

    /** directory of a named real dataset, or null for synthetic names */
    static Path dirOf(String name) {
        switch (name) {
            case "sift128": return DATA_ROOT.resolve("sift128-100000");
            case "dbpedia768": return DATA_ROOT.resolve("dbpedia-openai3-768-100000");
            case "dbpedia1536": return DATA_ROOT.resolve("dbpedia-openai3-1536-100000");
            case "dbpedia256": return DATA_ROOT.resolve("dbpedia-openai3-256-100000");
            case "sift128m": return DATA_ROOT.resolve("sift128-1000000");
            case "dbpedia1536m": return DATA_ROOT.resolve("dbpedia-openai3-1536-1000000");
            default: return null;
        }
    }

    /** the first n base rows and the first nq queries (0 = all) */
    public static Datasets load(String name, int n, int nq) throws IOException { return load(name, n, nq, false); }

    /** mmap = fix2: the npy base is memory-mapped (base is null, use row(i) and rowCount()); queries are read into the heap as before */
    public static Datasets load(String name, int n, int nq, boolean mmap) throws IOException {
        final Path dir = dirOf(name);
        if (dir != null) {
            final Metric m = metricOf(Files.readString(dir.resolve("meta.json")));
            if (mmap) {
                if (Files.exists(dir.resolve("base.fvecs"))) throw new IOException("mmap needs an npy base: " + dir);
                final int[] mshape = npyShape(dir.resolve("base.npy"));
                final long moff = npyOffset;
                if (n > mshape[0]) throw new IOException(name + " holds " + mshape[0] + " rows, asked " + n);
                final float[][] mq = npyRows(dir.resolve("q.npy"), nq);
                return new Datasets(name, m, mshape[1], null, mq, mshape[0], dir + " (memory-mapped base)", mapSegments(dir.resolve("base.npy"), moff, n, mshape[1]), n);
            }
            final float[][] q, b;
            final int avail;
            if (Files.exists(dir.resolve("base.fvecs"))) {
                b = fvecs(dir.resolve("base.fvecs"), n); q = fvecs(dir.resolve("q.fvecs"), nq);
                avail = -1;
            } else {
                final int[] shape = npyShape(dir.resolve("base.npy"));
                avail = shape[0];
                if (n > avail) throw new IOException(name + " holds " + avail + " rows, asked " + n);
                b = npyRows(dir.resolve("base.npy"), n); q = npyRows(dir.resolve("q.npy"), nq);
            }
            return new Datasets(name, m, b[0].length, b, q, avail, dir.toString(), null, 0);
        }
        final Matcher sm = Pattern.compile("synth-(random|cluster)-(\\d+)").matcher(name);
        if (!sm.matches()) throw new IOException("unknown dataset " + name + " (sift128, dbpedia768, dbpedia256, dbpedia1536, sift128m, dbpedia1536m, synth-random-D, synth-cluster-D)");
        final int d = Integer.parseInt(sm.group(2));
        final boolean cl = sm.group(1).equals("cluster");
        final float[][] b = new float[n][], q = new float[nq <= 0 ? 1000 : nq][];
        for (int i = 0; i < n; i++) b[i] = synth(cl, d, 0, i);
        for (int i = 0; i < q.length; i++) q[i] = synth(cl, d, 1, i);
        return new Datasets(name, Metric.COSINE, d, b, q, Integer.MAX_VALUE, "synthetic seed " + SEED, null, 0);
    }

    private static final int CLUSTERS = 64;
    private static final float SIGMA = 0.35f;

    /** row i of stream (0 = base, 1 = queries); clustered points are a centre plus gaussian noise, normalized; queries use the same centres */
    static float[] synth(boolean clustered, int d, int stream, int i) {
        final Random r = new Random(SEED * 31 + d * 1_000_003L + stream * 7_919L + i * 104_729L);
        final float[] v = new float[d];
        if (clustered) {
            final Random cr = new Random(SEED + d * 17L + (r.nextInt(CLUSTERS) + 1) * 9_973L);
            final float[] c = new float[d];
            for (int j = 0; j < d; j++) c[j] = (float) cr.nextGaussian();
            final float[] cn = Vec.normalized(c);
            for (int j = 0; j < d; j++) v[j] = cn[j] + SIGMA * (float) r.nextGaussian() / (float) Math.sqrt(d);
        } else {
            for (int j = 0; j < d; j++) v[j] = (float) r.nextGaussian();
        }
        return Vec.normalized(v);
    }

    static Metric metricOf(String metaJson) throws IOException {
        final Matcher m = Pattern.compile("\"similarity\":\\s*\"([A-Z_]+)\"").matcher(metaJson);
        if (!m.find()) throw new IOException("no similarity in meta.json");
        switch (m.group(1)) {
            case "EUCLIDEAN": return Metric.L2;
            case "COSINE": return Metric.COSINE;
            case "DOT_PRODUCT": return Metric.DOT;
            default: throw new IOException("similarity " + m.group(1));
        }
    }

    // ---- npy (version 1 and 2, little-endian float32, C order)
    private static long npyOffset;
    private static int[] npyShape(Path p) throws IOException {
        try (FileChannel ch = FileChannel.open(p)) {
            final ByteBuffer b = ByteBuffer.allocate(512).order(ByteOrder.LITTLE_ENDIAN);
            ch.read(b, 0); b.flip();
            final int major = b.get(6);
            final int hl = major == 1 ? (b.getShort(8) & 0xffff) : b.getInt(8);
            final int hs = major == 1 ? 10 : 12;
            final byte[] h = new byte[hl]; b.position(hs); b.get(h);
            final String s = new String(h);
            final Matcher d = Pattern.compile("'descr':\\s*'([^']+)'").matcher(s);
            if (!d.find() || !d.group(1).equals("<f4")) throw new IOException("float32 expected: " + s);
            if (s.contains("'fortran_order': True")) throw new IOException("fortran order: " + s);
            final Matcher sh = Pattern.compile("\\((\\d+),\\s*(\\d+)\\)").matcher(s);
            if (!sh.find()) throw new IOException("shape " + s);
            npyOffset = hs + hl;
            return new int[] {Integer.parseInt(sh.group(1)), Integer.parseInt(sh.group(2))};
        }
    }

    /** first `rows` rows (0 = all) */
    static float[][] npyRows(Path p, int rows) throws IOException {
        final int[] shape = npyShape(p);
        final long off = npyOffset;
        final int n = rows <= 0 ? shape[0] : Math.min(rows, shape[0]), dim = shape[1];
        final float[][] out = new float[n][dim];
        try (FileChannel ch = FileChannel.open(p)) {
            final int chunk = 8192;
            final ByteBuffer b = ByteBuffer.allocate(chunk * dim * 4).order(ByteOrder.LITTLE_ENDIAN);
            for (int s = 0; s < n; s += chunk) {
                final int c = Math.min(chunk, n - s);
                b.clear(); b.limit(c * dim * 4);
                long pos = off + (long) s * dim * 4;
                while (b.hasRemaining()) { final int r = ch.read(b, pos); if (r < 0) throw new IOException("short read " + p); pos += r; }
                b.flip();
                final java.nio.FloatBuffer fb = b.asFloatBuffer();
                for (int i = 0; i < c; i++) fb.get(out[s + i]);
            }
        }
        return out;
    }

    /** int32 npy (the shipped gt.npy), used only to cross-check our own ground truth */
    public static int[][] npyInts(Path p) throws IOException {
        try (FileChannel ch = FileChannel.open(p)) {
            final ByteBuffer h = ByteBuffer.allocate(512).order(ByteOrder.LITTLE_ENDIAN);
            ch.read(h, 0); h.flip();
            final int major = h.get(6);
            final int hl = major == 1 ? (h.getShort(8) & 0xffff) : h.getInt(8);
            final int hs = major == 1 ? 10 : 12;
            final byte[] hb = new byte[hl]; h.position(hs); h.get(hb);
            final Matcher sh = Pattern.compile("\\((\\d+),\\s*(\\d+)\\)").matcher(new String(hb));
            if (!sh.find()) throw new IOException("shape");
            final int rows = Integer.parseInt(sh.group(1)), cols = Integer.parseInt(sh.group(2));
            final ByteBuffer b = ByteBuffer.allocate(rows * cols * 4).order(ByteOrder.LITTLE_ENDIAN);
            ch.read(b, hs + hl); b.flip();
            final int[][] g = new int[rows][cols];
            for (int i = 0; i < rows; i++) for (int j = 0; j < cols; j++) g[i][j] = b.getInt();
            return g;
        }
    }

    // ---- fvecs: per vector int32 dim then dim float32, little-endian
    static float[][] fvecs(Path p, int rows) throws IOException {
        try (FileChannel ch = FileChannel.open(p)) {
            final ByteBuffer d = ByteBuffer.allocate(4).order(ByteOrder.LITTLE_ENDIAN);
            ch.read(d, 0); d.flip();
            final int dim = d.getInt();
            final long rec = 4L + dim * 4L, total = ch.size() / rec;
            final int n = rows <= 0 ? (int) total : (int) Math.min(rows, total);
            final float[][] out = new float[n][dim];
            final ByteBuffer b = ByteBuffer.allocate((int) rec).order(ByteOrder.LITTLE_ENDIAN);
            for (int i = 0; i < n; i++) {
                b.clear(); long pos = i * rec;
                while (b.hasRemaining()) { final int r = ch.read(b, pos); if (r < 0) throw new IOException("short read"); pos += r; }
                b.flip(); if (b.getInt() != dim) throw new IOException("ragged fvecs");
                b.asFloatBuffer().get(out[i]);
            }
            return out;
        }
    }
}
