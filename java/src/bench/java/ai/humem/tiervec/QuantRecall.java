package ai.humem.tiervec;

import java.io.IOException;
import java.lang.management.ManagementFactory;
import java.lang.ref.Reference;
import java.nio.file.Files;
import java.nio.file.Path;
import java.time.Instant;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.HashSet;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.stream.IntStream;

/**
 * The recall studies of the quantized codes (issues #73 and #72), on a real embedding set that scripts/prep_real_dataset.py or
 * scripts/prep_ann_hdf5.py wrote. Nothing is timed and nothing is changed in the library: a shared runner gives the same recall as any host,
 * because the recall of these programs does not depend on time.
 *
 * <p>{@code --study binary} (#73): a {@link FlatIndex} with {@link Quant#BINARY} at each of the {@code --rows} and each of the {@code --rerank}
 * factors, with the default calibration (the first 512 rows), against an exact scan of the same rows. The line {@code BINARY} holds the mean
 * and the lowest recall@10 over the queries. A cell where {@code rerankFactor * k} reaches the rows must be exact (the library says so), and
 * the exact index ({@link Quant#NONE}) must equal the scan of this program: either failing fails the run, so a wrong figure is not printed
 * as a result.
 *
 * <p>{@code --study sq8} (#72): one sealed {@link GraphIndex} of {@code --rows} rows, built in one thread with {@code --seed}, with
 * {@code --arm fp32} or {@code --arm sq8} ({@link GraphIndex.Params#sq8}); recall@10 at each of the beam widths {@code --efs}, and the heap
 * that stays used after full collections, with the builder alive and with only the sealed graph (the rows and queries of the program stay
 * held in both, and are not counted). Run each arm in its own JVM, so that the heap of one arm is not in the other.
 *
 * <p>Recall counts a hit when its id is among the exact top k, or when its exact score is at least the k-th exact score minus a rounding
 * tolerance (relative 1e-6, and at least 1e-6), so a tie that the two dot products order differently is not a miss (recall by score, as in
 * EfSweep).
 *
 * <p>Options, each with a value: {@code --data} (a directory of {@link RealData}), {@code --dim} (0: the dimension of the data; below it, on a
 * cosine set: the first coordinates, scaled to length 1 again), {@code --queries}, {@code --rows}, {@code --rerank}, {@code --arm},
 * {@code --efs}, {@code --seed}, {@code --name} (the name of the data in the lines; empty: the directory and the dimension), {@code --out}.
 */
public final class QuantRecall {

    private static final int K = 10;
    private static final String RERANK = "1,5,10,50,100,500,1000",
        EFS = "20,50,100,200,400";

    private final List<String> lines = new ArrayList<>();
    private final List<String> table = new ArrayList<>();
    private int failures;

    private Metric metric;
    private float[][] asked;
    private String name;

    private void line(String s) {
        System.out.println(s);
        lines.add(s);
    }

    private void fail(String what) {
        failures++;
        line("FAILURE " + what);
    }

    public static void main(String[] args) throws IOException {
        Map<String, String> o = new LinkedHashMap<>();
        o.put("study", "");
        o.put("data", "");
        o.put("dim", "0");
        o.put("queries", "1000");
        o.put("rows", "100000");
        o.put("rerank", RERANK);
        o.put("arm", "fp32");
        o.put("efs", EFS);
        o.put("seed", "1");
        o.put("name", "");
        o.put("out", "target/quant-recall/out");
        for (int i = 0; i < args.length; i += 2) {
            String key = args[i].startsWith("--") ? args[i].substring(2) : "";
            if (!o.containsKey(key) || i + 1 >= args.length) {
                System.err.println("unknown option or missing value: " + args[i]);
                System.exit(2);
            }
            o.put(key, args[i + 1]);
        }
        if (!List.of("binary", "sq8").contains(o.get("study")) || o.get("data").isEmpty() || !List.of("fp32", "sq8").contains(o.get("arm"))) {
            System.err.println("--study is binary or sq8, --data is a directory, --arm is fp32 or sq8");
            System.exit(2);
        }
        QuantRecall run = new QuantRecall();
        int code = run.run(o);
        if (code == 0) {
            Path out = Path.of(o.get("out"));
            Files.createDirectories(out);
            Files.write(out.resolve("result.txt"), run.lines);
            Files.write(out.resolve(o.get("study") + ".tsv"), run.table);
            code = run.failures == 0 ? 0 : 1;
        }
        System.exit(code);
    }

    private static int[] ints(String csv) {
        return Arrays.stream(csv.split(",")).mapToInt(Integer::parseInt).toArray();
    }

    private int run(Map<String, String> o) throws IOException {
        String study = o.get("study");
        int[] rows = ints(o.get("rows"));
        int most = Arrays.stream(rows).max().orElse(0);
        int queries = Integer.parseInt(o.get("queries")),
            dim = Integer.parseInt(o.get("dim"));
        if (most < 1000 || queries < 1) {
            System.err.println("--rows are at least 1000 and --queries at least 1");
            return 2;
        }
        line("QUANT-RECALL format=1 study=" + study);
        String commit = Bench.sh("git", "rev-parse", "HEAD");
        line(
            "RUN started=" +
                Instant.now() +
                " commit=" +
                (commit == null ? "unknown" : commit) +
                " jdk=" +
                System.getProperty("java.runtime.version") +
                " arch=" +
                System.getProperty("os.arch") +
                " kernels=" +
                (Kernels.VECTOR ? "vector" : "scalar") +
                " lanes=" +
                Kern.lanes()
        );
        line("OPTIONS " + o + " k=" + K);
        RealData set = RealData.open(Path.of(o.get("data")));
        line("DATASET " + set.describe());
        metric = set.metric();
        if (most > set.count) throw new IllegalArgumentException(most + " rows asked, the set holds " + set.count);
        float[][] data = set.readVectors(most);
        asked = set.readQueries(queries);
        if (dim != 0 && dim != set.dim) {
            if (dim > set.dim || metric != Metric.COSINE) throw new IllegalArgumentException(
                "--dim cuts a cosine set only, to fewer dimensions than " + set.dim
            );
            cut(data, dim);
            cut(asked, dim);
        }
        dim = data[0].length;
        name = o.get("name").isEmpty() ? set.dir.getFileName() + "-" + dim : o.get("name");
        if (study.equals("binary")) binary(data, rows, ints(o.get("rerank")), dim);
        else sq8(data, rows[0], o.get("arm"), ints(o.get("efs")), Long.parseLong(o.get("seed")), dim);
        line("SUMMARY status=" + (failures == 0 ? "OK" : "FAILED") + " failures=" + failures);
        return 0;
    }

    private static void cut(float[][] v, int dim) {
        for (int i = 0; i < v.length; i++) {
            v[i] = Arrays.copyOf(v[i], dim);
            Bench.Gen.norm(v[i]);
        }
    }

    private float sim(float[] a, float[] b) {
        if (metric != Metric.L2) return FilterScreen.dot(a, b);
        float s = 0;
        for (int i = 0; i < a.length; i++) {
            float d = a[i] - b[i];
            s -= d * d;
        }
        return s;
    }

    /** the exact top k of every query over the first {@code n} rows: the rows, and the k-th score */
    private record Truth(int[][] rows, float[] kth) {}

    private Truth truth(float[][] data, int n) {
        int[][] top = new int[asked.length][];
        float[] kth = new float[asked.length];
        IntStream.range(0, asked.length)
            .parallel()
            .forEach(i -> {
                float[] s = new float[n];
                for (int row = 0; row < n; row++) s[row] = sim(asked[i], data[row]);
                top[i] = FilterScreen.top(s, null, K);
                kth[i] = s[top[i][top[i].length - 1]];
            });
        return new Truth(top, kth);
    }

    /** the recall of one answer: hits that are in the exact top k or that score as much as the k-th, over k */
    private static double recall(Hit[] hits, Truth t, int q) {
        Set<Long> want = new HashSet<>();
        for (int row : t.rows[q]) want.add((long) row);
        float floor = t.kth[q] - Math.max(1e-6f, Math.abs(t.kth[q]) * 1e-6f);
        Set<Long> seen = new HashSet<>();
        int found = 0;
        for (Hit h : hits) {
            if (!seen.add(h.id())) throw new IllegalStateException("a hit twice: " + h.id());
            if (want.contains(h.id()) || h.score() >= floor) found++;
        }
        return Math.min(1.0, found / (double) t.rows[q].length);
    }

    // ---- #73: the recall of the binary flat index ----

    private void binary(float[][] data, int[] sizes, int[] factors, int dim) {
        table.add("data\tdim\trows\trerankFactor\tcandidates\tqueries\trecallMean\trecallMin\tbytesHeld\texactRows");
        for (int n : sizes) {
            Truth t = truth(data, n);
            // the exact index must equal the scan of this program, or the figures below say nothing
            double[] exact = flat(data, n, dim, Quant.NONE, 0, t);
            line("BINARY-EXACT data=" + name + " rows=" + n + " recallMean=" + f(exact[0]) + " recallMin=" + f(exact[1]) + " bytesHeld=" + (long) exact[2]);
            if (exact[1] < 1.0) fail("the exact flat index of " + n + " rows differs from the scan of the program (lowest recall " + f(exact[1]) + ")");
            for (int factor : factors) {
                double[] r = flat(data, n, dim, Quant.BINARY, factor, t);
                boolean exactPath = (long) factor * K >= n;
                line(
                    "BINARY data=" +
                        name +
                        " metric=" +
                        metric +
                        " dim=" +
                        dim +
                        " rows=" +
                        n +
                        " rerankFactor=" +
                        factor +
                        " candidates=" +
                        (long) factor * K +
                        " queries=" +
                        asked.length +
                        " recallMean=" +
                        f(r[0]) +
                        " recallMin=" +
                        f(r[1]) +
                        " bytesHeld=" +
                        (long) r[2] +
                        " exactPath=" +
                        exactPath
                );
                table.add(
                    name +
                        "\t" +
                        dim +
                        "\t" +
                        n +
                        "\t" +
                        factor +
                        "\t" +
                        (long) factor * K +
                        "\t" +
                        asked.length +
                        "\t" +
                        f(r[0]) +
                        "\t" +
                        f(r[1]) +
                        "\t" +
                        (long) r[2] +
                        "\t" +
                        exactPath
                );
                // the library says that a search that keeps as many candidates as there are rows scans fp32 and is exact
                if (exactPath && r[1] < 1.0) fail(
                    "rerankFactor " + factor + " keeps " + (long) factor * K + " of " + n + " rows and is not exact (lowest recall " + f(r[1]) + ")"
                );
            }
        }
    }

    /** {mean recall, lowest recall, bytes held} of a flat index of the first n rows */
    private double[] flat(float[][] data, int n, int dim, Quant quant, int factor, Truth t) {
        FlatIndex idx = new FlatIndex(dim, metric, quant, factor);
        for (int i = 0; i < n; i++) idx.add(i, data[i]);
        double[] rec = new double[asked.length];
        IntStream.range(0, asked.length)
            .parallel()
            .forEach(q -> rec[q] = recall(idx.search(asked[q], K, null), t, q));
        double[] out = { Arrays.stream(rec).average().orElse(0), Arrays.stream(rec).min().orElse(0), idx.bytesHeld() };
        idx.close();
        return out;
    }

    // ---- #72: SQ8 on the graph, recall and the heap after the build ----

    private void sq8(float[][] data, int n, String arm, int[] efs, long seed, int dim) {
        boolean sq8 = arm.equals("sq8");
        GraphIndex.Params params = GraphIndex.Params.defaults().withSq8(sq8);
        params = new GraphIndex.Params(
            params.M(),
            params.efConstruction(),
            params.efSearch(),
            params.alpha(),
            sq8,
            seed,
            params.outsideDraws(),
            params.fp16(),
            false
        );
        // the classes are loaded before the first count, by a graph of 3 rows that is closed
        try (GraphIndex warm = new GraphIndex(dim, metric, params)) {
            for (int i = 0; i < 3; i++) warm.add(i, data[i]);
            warm.seal();
        }
        long before = usedHeap();
        GraphIndex g = new GraphIndex(dim, metric, params);
        for (int i = 0; i < n; i++) g.add(i, data[i]);
        long builderHeap = usedHeap() - before;
        long builderHeld = g.bytesHeld();
        SealedGraph sealed = g.seal();
        g.close();
        g = null;
        long sealedHeap = usedHeap() - before;
        Reference.reachabilityFence(data);
        line(
            "SQ8-BUILD data=" +
                name +
                " metric=" +
                metric +
                " dim=" +
                dim +
                " rows=" +
                n +
                " arm=" +
                arm +
                " seed=" +
                seed +
                " M=" +
                params.M() +
                " efConstruction=" +
                params.efConstruction() +
                " builderBytesHeld=" +
                builderHeld +
                " builderHeapBytes=" +
                builderHeap +
                " sealedBytesHeld=" +
                sealed.bytesHeld() +
                " sealedHeapBytes=" +
                sealedHeap
        );
        table.add("data\tdim\trows\tarm\tseed\tef\tqueries\trecallMean\trecallMin\tbuilderBytesHeld\tbuilderHeapBytes\tsealedBytesHeld\tsealedHeapBytes");
        Truth t = truth(data, n);
        for (int ef : efs) {
            double[] rec = new double[asked.length];
            IntStream.range(0, asked.length)
                .parallel()
                .forEach(q -> rec[q] = recall(sealed.search(asked[q], K, null, ef), t, q));
            double mean = Arrays.stream(rec).average().orElse(0),
                min = Arrays.stream(rec).min().orElse(0);
            line(
                "SQ8 data=" +
                    name +
                    " rows=" +
                    n +
                    " arm=" +
                    arm +
                    " seed=" +
                    seed +
                    " ef=" +
                    ef +
                    " queries=" +
                    asked.length +
                    " recallMean=" +
                    f(mean) +
                    " recallMin=" +
                    f(min)
            );
            table.add(
                name +
                    "\t" +
                    dim +
                    "\t" +
                    n +
                    "\t" +
                    arm +
                    "\t" +
                    seed +
                    "\t" +
                    ef +
                    "\t" +
                    asked.length +
                    "\t" +
                    f(mean) +
                    "\t" +
                    f(min) +
                    "\t" +
                    builderHeld +
                    "\t" +
                    builderHeap +
                    "\t" +
                    sealed.bytesHeld() +
                    "\t" +
                    sealedHeap
            );
        }
        Reference.reachabilityFence(sealed);
    }

    static long usedHeap() {
        for (int i = 0; i < 3; i++) System.gc();
        return ManagementFactory.getMemoryMXBean().getHeapMemoryUsage().getUsed();
    }

    private static String f(double x) {
        return String.format(java.util.Locale.ROOT, "%.4f", x);
    }
}
