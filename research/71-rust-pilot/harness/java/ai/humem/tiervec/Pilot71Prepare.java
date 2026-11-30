package ai.humem.tiervec;

import java.io.IOException;
import java.io.InputStream;
import java.io.PrintWriter;
import java.io.Reader;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.nio.channels.FileChannel;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.StandardOpenOption;
import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.Properties;
import java.util.Random;
import java.util.stream.IntStream;

/**
 * Writes one cell of the comparison of issue #71 (research/71-rust-pilot/PLAN.md): an index directory written once by the library, with
 * {@code sealNow} before {@code checkpoint}, the query file that every arm reads, and the exact answers over the rows that are not hidden.
 * It runs on the JVM only; the drivers ({@link Pilot71Driver} and {@code rust/examples/pilot71.rs}) read what it writes.
 *
 * <pre>
 * Pilot71Prepare OUT --layout one|default --codes fp32|sq8 --hidden FRACTION [--k 10] [--ef 100]
 *     (--data DIR --rows N --queries Q | --synthetic l2|cosine DIM ROWS QUERIES SEED)
 * </pre>
 *
 * <p>{@code --data} reads the files of {@code scripts/prep_real_dataset.py} or {@code scripts/prep_ann_hdf5.py} (docs/BENCHMARKS.md): the first
 * {@code N} rows of {@code vectors.f32} and the first {@code Q} rows of {@code queries.f32}. Their {@code truth.i32} is not used, because it
 * answers for all rows; the exact answers here are computed again in double precision over the rows that stay visible. Ids are row numbers.
 *
 * <p>{@code --layout one} writes one segment with no seal and no merge but the one asked for; {@code default} writes with
 * {@code TieredIndex.Config.defaults()} and leaves the segments as that configuration does. Hidden rows are deleted after the seal, so they are
 * hidden rows of sealed segments, not rows that never reached one.
 *
 * <p>Files in {@code OUT}: {@code index/} (the tier directory), {@code queries.f32} (little endian float32, row after row), {@code exact.tsv}
 * (one line per query, the ids of the exact top {@code k}, best first, comma separated), and {@code cell.properties} (written last).
 */
public final class Pilot71Prepare {
    private Pilot71Prepare() {}

    public static void main(String[] args) throws Exception {
        if (args.length < 1) throw new IllegalArgumentException("usage: see the class comment");
        Path out = Path.of(args[0]);
        Map<String, String> opt = new LinkedHashMap<>();
        List<String> synthetic = null;
        for (int i = 1; i < args.length; i++) {
            String a = args[i];
            if (a.equals("--synthetic")) {
                synthetic = List.of(args).subList(i + 1, i + 6);
                i += 5;
            } else if (a.startsWith("--") && i + 1 < args.length) {
                opt.put(a.substring(2), args[++i]);
            } else {
                throw new IllegalArgumentException("unknown argument " + a);
            }
        }
        if (Files.exists(out.resolve("cell.properties")) || Files.exists(out.resolve("index"))) throw new IllegalArgumentException(out + " is not empty");
        String layout = need(opt, "layout");
        String codes = need(opt, "codes");
        double hidden = Double.parseDouble(need(opt, "hidden"));
        int k = Integer.parseInt(opt.getOrDefault("k", "10"));
        int ef = Integer.parseInt(opt.getOrDefault("ef", "100"));
        if (!layout.equals("one") && !layout.equals("default")) throw new IllegalArgumentException("--layout is one or default");
        if (!codes.equals("fp32") && !codes.equals("sq8")) throw new IllegalArgumentException("--codes is fp32 or sq8");
        if (!(hidden >= 0 && hidden < 1)) throw new IllegalArgumentException("--hidden is a fraction in [0, 1)");

        Metric metric;
        float[][] rows;
        float[][] queries;
        String source;
        if (synthetic != null) {
            metric = metricOf(synthetic.get(0));
            int dim = Integer.parseInt(synthetic.get(1));
            int n = Integer.parseInt(synthetic.get(2));
            int q = Integer.parseInt(synthetic.get(3));
            long seed = Long.parseLong(synthetic.get(4));
            Random r = new Random(seed);
            float[][] centers = new float[16][dim];
            for (float[] c : centers) for (int i = 0; i < dim; i++) c[i] = (float) r.nextGaussian();
            rows = new float[n][];
            for (int i = 0; i < n; i++) rows[i] = near(r, centers, metric);
            queries = new float[q][];
            for (int i = 0; i < q; i++) queries[i] = near(r, centers, metric);
            source = "synthetic " + String.join(" ", synthetic);
        } else {
            Path data = Path.of(need(opt, "data"));
            Properties meta = new Properties();
            try (Reader in = Files.newBufferedReader(data.resolve("meta.properties"))) {
                meta.load(in);
            }
            if (!"1".equals(meta.getProperty("format"))) throw new IllegalArgumentException(data + ": meta.properties format is not 1");
            metric = metricOf(meta.getProperty("metric", "cosine"));
            if (metric == Metric.COSINE && !"true".equals(meta.getProperty("normalized")))
                throw new IllegalArgumentException(data + ": a cosine set must be normalized");
            int dim = Integer.parseInt(meta.getProperty("dim"));
            int count = Integer.parseInt(meta.getProperty("count"));
            int n = Integer.parseInt(need(opt, "rows"));
            int q = Integer.parseInt(need(opt, "queries"));
            if (n > count || q > Integer.parseInt(meta.getProperty("queries"))) throw new IllegalArgumentException(data + " has fewer rows or queries");
            rows = readRows(data.resolve("vectors.f32"), n, dim);
            queries = readRows(data.resolve("queries.f32"), q, dim);
            source = "data " + data.toAbsolutePath() + " rows " + n + " queries " + q;
        }
        int dim = rows[0].length;

        GraphIndex.Params params = GraphIndex.Params.defaults().withSq8(codes.equals("sq8"));
        int threads = Math.max(1, Math.min(8, Runtime.getRuntime().availableProcessors()));
        TieredIndex.Config cfg = layout.equals("one")
                ? new TieredIndex.Config(Math.max(1_000_000, rows.length + 1), 0L, 0, 100, 4, 2.0, 0, 4, Quant.NONE, params, threads)
                : TieredIndex.Config.defaults().withGraph(params);
        boolean[] gone = new boolean[rows.length];
        int hiddenRows = 0;
        Path dir = out.resolve("index");
        Files.createDirectories(out);
        int segments;
        try (TieredIndex t = new TieredIndex(dim, metric, cfg)) {
            for (int i = 0; i < rows.length; i++) t.add(i, rows[i]);
            t.sealNow();
            if (!t.awaitIdle(3_600_000)) throw new IllegalStateException("the seal did not finish");
            for (int i = 0; i < rows.length; i++) {
                if (hiddenRow(i, hidden)) {
                    if (!t.delete(i)) throw new IllegalStateException("row " + i + " was not live");
                    gone[i] = true;
                    hiddenRows++;
                }
            }
            if (t.pendingTail() != 0) throw new IllegalStateException("a tail of " + t.pendingTail() + " rows is left before the checkpoint");
            t.checkpoint(dir);
            if (!t.awaitIdle(3_600_000) || t.pendingTail() != 0) throw new IllegalStateException("the tier did not settle");
            segments = t.segmentCount();
        }
        if (layout.equals("one") && segments != 1) throw new IllegalStateException("layout one left " + segments + " segments");
        TieredIndex.Config frozen = new TieredIndex.Config(1_000_000, 0L, 0, 100, 4, 2.0, 0, 4, Quant.NONE, params, 1);
        try (TieredIndex t = TieredIndex.open(dir, frozen)) {
            if (t.size() != rows.length - hiddenRows || t.segmentCount() != segments)
                throw new IllegalStateException("reopened with " + t.size() + " rows in " + t.segmentCount() + " segments");
        }

        writeRows(out.resolve("queries.f32"), queries);
        long start = System.nanoTime();
        int[][] exact = new int[queries.length][];
        final Metric m = metric;
        IntStream.range(0, queries.length).parallel().forEach(qi -> exact[qi] = exactTop(rows, gone, queries[qi], k, m));
        try (PrintWriter w = new PrintWriter(Files.newBufferedWriter(out.resolve("exact.tsv")))) {
            for (int[] e : exact) {
                StringBuilder b = new StringBuilder();
                for (int j = 0; j < e.length; j++) b.append(j == 0 ? "" : ",").append(e[j]);
                w.print(b.append('\n'));
            }
            if (w.checkError()) throw new IOException("could not write exact.tsv");
        }
        long exactMs = (System.nanoTime() - start) / 1_000_000;
        Map<String, String> cell = new LinkedHashMap<>();
        cell.put("format", "1");
        cell.put("metric", metric.name().toLowerCase(Locale.ROOT));
        cell.put("dim", Integer.toString(dim));
        cell.put("rows", Integer.toString(rows.length));
        cell.put("hidden", Integer.toString(hiddenRows));
        cell.put("live", Integer.toString(rows.length - hiddenRows));
        cell.put("queries", Integer.toString(queries.length));
        cell.put("k", Integer.toString(k));
        cell.put("ef", Integer.toString(ef));
        cell.put("codes", codes);
        cell.put("layout", layout);
        cell.put("segments", Integer.toString(segments));
        cell.put("source", source);
        try (PrintWriter w = new PrintWriter(Files.newBufferedWriter(out.resolve("cell.properties")))) {
            for (Map.Entry<String, String> e : cell.entrySet()) w.print(e.getKey() + "=" + e.getValue() + "\n");
            if (w.checkError()) throw new IOException("could not write cell.properties");
        }
        System.out.println("Pilot71Prepare: " + out + ": " + cell + ", exact answers in " + exactMs + " ms");
    }

    private static String need(Map<String, String> opt, String key) {
        String v = opt.get(key);
        if (v == null) throw new IllegalArgumentException("--" + key + " is missing");
        return v;
    }

    private static Metric metricOf(String s) {
        return switch (s) {
            case "l2" -> Metric.L2;
            case "cosine" -> Metric.COSINE;
            default -> throw new IllegalArgumentException("metric is l2 or cosine, not " + s);
        };
    }

    /** about {@code fraction} of the rows, spread over the whole id range by a multiplicative hash */
    static boolean hiddenRow(long id, double fraction) {
        return Long.remainderUnsigned(id * 0x9E3779B97F4A7C15L, 1_000_000L) < Math.round(fraction * 1_000_000);
    }

    private static float[] near(Random r, float[][] centers, Metric metric) {
        float[] c = centers[r.nextInt(centers.length)];
        float[] v = new float[c.length];
        double norm = 0;
        for (int i = 0; i < v.length; i++) {
            v[i] = c[i] + 0.5f * (float) r.nextGaussian();
            norm += (double) v[i] * v[i];
        }
        if (metric == Metric.COSINE) for (int i = 0; i < v.length; i++) v[i] = (float) (v[i] / Math.sqrt(norm));
        return v;
    }

    private static float[][] readRows(Path file, int n, int dim) throws IOException {
        float[][] m = new float[n][dim];
        try (InputStream in = Files.newInputStream(file)) {
            byte[] row = new byte[dim * 4];
            for (int i = 0; i < n; i++) {
                if (in.readNBytes(row, 0, row.length) != row.length) throw new IOException(file + " ends before row " + i);
                ByteBuffer.wrap(row).order(ByteOrder.LITTLE_ENDIAN).asFloatBuffer().get(m[i]);
            }
        }
        return m;
    }

    private static void writeRows(Path file, float[][] m) throws IOException {
        ByteBuffer b = ByteBuffer.allocate(m.length * m[0].length * 4).order(ByteOrder.LITTLE_ENDIAN);
        for (float[] v : m) for (float x : v) b.putFloat(x);
        b.flip();
        try (FileChannel ch = FileChannel.open(file, StandardOpenOption.CREATE_NEW, StandardOpenOption.WRITE)) {
            while (b.hasRemaining()) ch.write(b);
        }
    }

    /** the k visible rows with the best score in double precision (higher is better), best first, ties by the lower id */
    private static int[] exactTop(float[][] rows, boolean[] gone, float[] q, int k, Metric metric) {
        double qn = 0;
        for (float x : q) qn += (double) x * x;
        double[] best = new double[k];
        int[] ids = new int[k];
        int have = 0;
        for (int i = 0; i < rows.length; i++) {
            if (gone[i]) continue;
            float[] v = rows[i];
            double s;
            if (metric == Metric.L2) {
                double d = 0;
                for (int j = 0; j < v.length; j++) {
                    double t = (double) v[j] - q[j];
                    d += t * t;
                }
                s = -d;
            } else {
                double dot = 0, vn = 0;
                for (int j = 0; j < v.length; j++) {
                    dot += (double) v[j] * q[j];
                    vn += (double) v[j] * v[j];
                }
                s = dot / Math.sqrt(vn * qn);
            }
            if (have < k || s > best[have - 1]) {
                int p = have < k ? have++ : k - 1;
                while (p > 0 && best[p - 1] < s) {
                    best[p] = best[p - 1];
                    ids[p] = ids[p - 1];
                    p--;
                }
                best[p] = s;
                ids[p] = i;
            }
        }
        if (have < k) {
            List<Integer> l = new ArrayList<>();
            for (int i = 0; i < have; i++) l.add(ids[i]);
            return l.stream().mapToInt(Integer::intValue).toArray();
        }
        return ids;
    }
}
