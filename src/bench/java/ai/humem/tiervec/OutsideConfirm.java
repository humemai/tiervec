package ai.humem.tiervec;

import java.io.BufferedWriter;
import java.io.IOException;
import java.io.OutputStreamWriter;
import java.io.Writer;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.nio.channels.FileChannel;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.StandardOpenOption;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.IdentityHashMap;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Properties;
import java.util.SplittableRandom;
import java.util.function.LongPredicate;
import java.util.zip.GZIPOutputStream;

/**
 * Screen S23 (issue #161), research only: the confirmation of screen S22 on real embeddings. One run replays the long churn into one arm
 * (graph-a10, graph-a10-out, or rebuild) on vectors that scripts/prep_pool.py wrote, and at every checkpoint searches with a filter that
 * allows the rows of one cluster for queries of another, as screen S18 does. Beside recall and distance computations it records how the
 * walk of each filtered search ended: "budget" (its visit budget stopped it, and a scan answered), "short" (it ended on its own with fewer
 * than k results, and a scan answered), "drained" (it ran out of nodes with at least k and fewer than ef results, and answered), or "full"
 * (it answered with ef results). Counts only, nothing timed; the distances are counted by the copy of the library that
 * scripts/instrument_distances.py makes.
 */
final class OutsideConfirm {
    private static final int DIM = 768, CLUSTERS = 8, K = 10, FILTERED = 25;
    private static final List<String> ARMS = List.of("graph-a10", "graph-a10-out", "rebuild");

    private OutsideConfirm() {}

    public static void main(String[] args) throws IOException {
        Map<String, String> o = new LinkedHashMap<>();
        o.put("data", "");
        o.put("seed", "1");
        o.put("rows", "10000");
        o.put("turnover", "15");
        o.put("checkpoints", "15");
        o.put("arm", "graph-a10");
        o.put("held", "2000");
        o.put("probe-every", "10");
        o.put("out", "target/outside-confirm/out");
        for (int i = 0; i < args.length; i += 2) {
            String name = args[i].startsWith("--") ? args[i].substring(2) : "";
            if (!o.containsKey(name) || i + 1 >= args.length) throw new IllegalArgumentException("unknown option or missing value: " + args[i]);
            o.put(name, args[i + 1]);
        }
        String arm = o.get("arm");
        if (!ARMS.contains(arm)) throw new IllegalArgumentException("--arm is one of " + ARMS);
        if (!DistanceCount.active()) throw new IllegalStateException("compile the copy of the library that scripts/instrument_distances.py makes");
        long seed = Long.parseLong(o.get("seed"));
        int rows = Integer.parseInt(o.get("rows"));
        Path out = Path.of(o.get("out"));
        Files.createDirectories(out);
        List<String> result = new ArrayList<>();
        line(result, "OUTSIDE-CONFIRM format=1 arm=" + arm + " jdk=" + System.getProperty("java.runtime.version") + " arch=" + System.getProperty("os.arch")
                + " kernels=" + (Kernels.VECTOR ? "vector" : "scalar") + " lanes=" + Kern.lanes() + " commit=" + Bench.sh("git", "rev-parse", "HEAD"));
        RealPool pool = new RealPool(Path.of(o.get("data")), seed, Integer.parseInt(o.get("held")));
        line(result, "DATA " + pool.describe());
        // the settings of the long churn of the screen: write mix, 100 queries per checkpoint, batches of at most 50
        Runbook.Params params = new Runbook.Params(seed, DIM, rows, 1, Double.parseDouble(o.get("turnover")), CLUSTERS, 0.125,
                Integer.parseInt(o.get("checkpoints")), 100, 50, DIM);
        Runbook runbook = Runbook.generate(params, pool);
        // the file is not kept: only the SHA-256 of what it would hold
        String sha = runbook.write(Path.of("/dev/null"));
        line(result, "RUNBOOK sha256=" + sha + " probeEvery=" + o.get("probe-every") + " " + params.describe());
        MemoryReplay.Answers answers = new MemoryReplay.Answers(runbook);
        line(result, Bench.f("ANSWERS queries=%d intrinsicDimension=%.1f contrast10=%.3f", answers.queries, answers.intrinsicDimension(), answers.contrast()));
        MemoryReplay.Result r;
        try (Writer filter = new BufferedWriter(new OutputStreamWriter(new GZIPOutputStream(Files.newOutputStream(out.resolve("filter.tsv.gz"))),
                StandardCharsets.UTF_8), 1 << 16)) {
            filter.write("checkpoint\tfrom\tto\tquery\tallowed\tgood\thits\tend\tvisited\tcollected\tdistances\n");
            Arm replayed = new Arm(arm, pool, filter);
            r = MemoryReplay.run(runbook, answers, () -> replayed, Integer.parseInt(o.get("probe-every")));
        }
        List<String> checkpoints = new ArrayList<>(List.of("checkpoint\trecall\t" + GraphShape.HEADER));
        for (int i = 0; i < r.recallSum.length; i++) checkpoints.add(Bench.f("%d\t%.6f\t", i, r.recall(i)) + r.shapes[i].row());
        Files.write(out.resolve("checkpoints.tsv"), checkpoints);
        StringBuilder kinds = new StringBuilder();
        for (Violations.Kind k : Violations.Kind.values()) kinds.append(' ').append(k.key).append('=').append(r.violations.count(k));
        line(result, "REPLAY violations=" + r.violations.failing(r.atomicBatches, r.fullAnswers) + kinds + " added=" + r.added + " deleted=" + r.deleted
                + " searches=" + r.searches + " probes=" + r.probes + " writeDistances=" + r.writeDistances + " searchDistances=" + r.searchDistances
                + " checkpointSearches=" + r.checkpointSearches + " bytesHeld=" + r.bytesHeld + " liveRows=" + r.liveRows
                + Bench.f(" recallChurnMean=%.6f recallFinal=%.6f recallLowest=%.6f", r.churnMeanRecall(), r.finalRecall(), r.lowestRecall()));
        for (String x : r.violations.examples) line(result, "EXAMPLE " + x);
        for (String x : r.failures) line(result, "FAILURE " + x);
        line(result, "SUMMARY status=OK");
        Files.write(out.resolve("result.txt"), result);
    }

    private static void line(List<String> result, String s) {
        result.add(s);
        System.out.println(s);
    }

    /**
     * The vectors of a real set by cluster, as scripts/prep_pool.py writes them. For each cluster the seed picks {@value #FILTERED} queries of
     * the filtered searches and {@code held} queries of the runbook, which are never rows; the other vectors are the pool of the rows.
     */
    private static final class RealPool implements Runbook.Pool {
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
            p.stringPropertyNames().stream().sorted().forEach(k -> m.append(k).append('=').append(p.getProperty(k)).append(' '));
            int count = Integer.parseInt(p.getProperty("count"));
            if (Integer.parseInt(p.getProperty("dim")) != DIM || Integer.parseInt(p.getProperty("clusters")) != CLUSTERS) {
                throw new IllegalArgumentException("the set needs " + DIM + " dimensions and " + CLUSTERS + " clusters");
            }
            byte[] label = Files.readAllBytes(dir.resolve("cluster.u8"));
            if (label.length != count) throw new IllegalArgumentException("cluster.u8 has " + label.length + " bytes, the set " + count + " vectors");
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
                if (mine.size() <= FILTERED + held) throw new IllegalStateException("cluster " + i + " has only " + mine.size() + " vectors");
                SplittableRandom r = new SplittableRandom(18_000_000L + 1000 * seed + i);
                for (int j = 0; j < FILTERED + held; j++) java.util.Collections.swap(mine, j, j + r.nextInt(mine.size() - j));
                for (int j = 0; j < FILTERED; j++) filtered[i][j] = mine.get(j);
                queries[i] = mine.subList(FILTERED, FILTERED + held).toArray(new float[0][]);
                List<float[]> rest = new ArrayList<>(mine.subList(FILTERED + held, mine.size()));
                free.add(rest);
                m.append("pool").append(i).append('=').append(rest.size()).append(' ');
            }
            meta = m.append("filteredPerCluster=").append(FILTERED).append(" heldPerCluster=").append(held).toString();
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

        String describe() { return meta; }

        @Override public float[][] centres() { return centres; }

        @Override public float[] take(int c, SplittableRandom r) {
            List<float[]> mine = free.get(c);
            if (mine.isEmpty()) throw new IllegalStateException("the pool of cluster " + c + " is empty");
            int i = r.nextInt(mine.size());
            float[] v = mine.get(i), last = mine.remove(mine.size() - 1);
            if (i < mine.size()) mine.set(i, last);
            return v;
        }

        @Override public void give(int c, float[] v) { free.get(c).add(v); }

        @Override public float[] query(int c, SplittableRandom r) { return queries[c][r.nextInt(queries[c].length)]; }
    }

    /** one arm of the benchmark with its default settings, which also runs the filtered searches at every checkpoint */
    private static final class Arm implements MemoryArm {
        private final String name;
        private final RealPool pool;
        private final Writer out;
        /** the live graph, or null in the arm rebuild */
        private final GraphIndex live;
        /** rebuild: the graph of the last checkpoint, and the exact index that answers the searches between the checkpoints */
        private GraphIndex built;
        private final FlatIndex exact;
        /** the live rows in the order of their last write */
        private final LinkedHashMap<Long, float[]> rows = new LinkedHashMap<>();
        private final Map<Long, Integer> clusterOf = new java.util.HashMap<>();
        private int checkpoint;

        Arm(String name, RealPool pool, Writer out) {
            this.name = name;
            this.pool = pool;
            this.out = out;
            if (name.equals("rebuild")) {
                live = null;
                exact = new FlatIndex(DIM, Metric.COSINE);
            } else {
                live = new GraphIndex(DIM, Metric.COSINE);
                live.outsideDraws = name.equals("graph-a10-out") ? 8 : 0;
                exact = null;
            }
        }

        private GraphIndex graph() { return live != null ? live : built; }

        @Override public void put(long id, float[] v) {
            rows.remove(id);
            rows.put(id, v);
            clusterOf.put(id, pool.cluster.get(v));
            if (live != null) live.add(id, v);
            else exact.add(id, v);
        }

        @Override public void delete(long id) {
            rows.remove(id);
            clusterOf.remove(id);
            if (live != null) live.delete(id);
            else exact.delete(id);
        }

        @Override public void maintain() {
            if (live == null) {
                exact.compactIfNeeded();
                return;
            }
            int dead = live.tombstoneCount();
            if (dead > 0 && dead > 0.2 * live.size()) live.consolidate();
        }

        @Override public void beforeCheckpoint() {
            if (live != null) return;
            if (built != null) built.close();
            built = new GraphIndex(DIM, Metric.COSINE);
            rows.forEach(built::add);
        }

        @Override public Hit[] search(float[] q, int k, LongPredicate allow) { return live != null ? live.search(q, k, allow) : exact.search(q, k, allow); }
        @Override public Hit[] checkpointSearch(float[] q, int k) { return graph().search(q, k, null); }
        @Override public long bytesHeld() { return graph() == null ? 0 : graph().bytesHeld(); }

        @Override public void close() {
            if (live != null) live.close();
            if (built != null) built.close();
            if (exact != null) exact.close();
        }

        /** the shape of the graph against the centres of the real set (not the generated ones that the replay passes), then the filtered searches */
        @Override public void describe(GraphShape shape, float[][] ignored) {
            shape.add(graph(), pool.centres());
            try {
                filtered(graph());
            } catch (IOException e) {
                throw new java.io.UncheckedIOException(e);
            }
            System.out.println("checkpoint " + checkpoint + " live " + rows.size() + " unreached " + shape.unreached);
            checkpoint++;
        }

        private void filtered(GraphIndex g) throws IOException {
            List<List<float[]>> of = new ArrayList<>();
            for (int c = 0; c < CLUSTERS; c++) of.add(new ArrayList<>());
            rows.forEach((id, v) -> of.get(clusterOf.get(id)).add(v));
            int ef = Math.max(K, g.params().efSearch());
            for (int to = 0; to < CLUSTERS; to++) {
                int allowed = of.get(to).size();
                if (allowed == 0) continue;
                for (int from = 0; from < CLUSTERS; from++) {
                    if (from == to) continue;
                    for (int qi = 0; qi < FILTERED; qi++) {
                        float[] q = pool.filtered[from][qi];
                        double[] near = new double[allowed];
                        for (int i = 0; i < allowed; i++) near[i] = dot(q, of.get(to).get(i));
                        Arrays.sort(near);
                        int want = Math.min(K, allowed);
                        double kth = near[allowed - want] - 1e-6;
                        int target = to;
                        int[] calls = new int[1];
                        g.traceVisited = -1;
                        long before = DistanceCount.soFar();
                        Hit[] hits = g.search(q, K, id -> {
                            calls[0]++;
                            Integer c = clusterOf.get(id);
                            return c != null && c == target;
                        });
                        long distances = DistanceCount.soFar() - before;
                        if (g.traceVisited < 0) throw new IllegalStateException("a filtered search did not walk");
                        String end = g.traceExhausted ? "budget" : g.traceCollected < K ? "short" : g.traceCollected < ef ? "drained" : "full";
                        // the rule of S18 for a scan: it asks the filter about every live row, which a walk does not
                        boolean scanned = end.equals("budget") || end.equals("short");
                        // (in a graph so small that a walk reaches every row, as in the smoke, a walk can ask about every row too)
                        if (scanned ? calls[0] < rows.size() : calls[0] >= rows.size() && g.traceVisited + 1 < rows.size()) {
                            throw new IllegalStateException("end " + end + " with " + calls[0] + " filter calls, " + g.traceVisited + " nodes visited");
                        }
                        int good = 0;
                        for (Hit h : hits) {
                            Integer c = clusterOf.get(h.id());
                            if (c == null || c != target) throw new IllegalStateException("a hit that is not allowed: " + h.id());
                            if (dot(q, rows.get(h.id())) >= kth) good++;
                        }
                        out.write(checkpoint + "\t" + from + "\t" + to + "\t" + qi + "\t" + allowed + "\t" + Math.min(good, want) + "\t" + hits.length + "\t"
                                + end + "\t" + g.traceVisited + "\t" + g.traceCollected + "\t" + distances + "\n");
                    }
                }
            }
        }

        private static double dot(float[] a, float[] b) {
            double d = 0;
            for (int i = 0; i < a.length; i++) d += (double) a[i] * b[i];
            return d;
        }
    }
}
