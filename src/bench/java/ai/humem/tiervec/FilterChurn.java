package ai.humem.tiervec;

import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.SplittableRandom;
import java.util.function.LongPredicate;

/**
 * Screens S18 and S22 (issue #161): over the long churn, queries of one cluster filtered to the rows of another, on live graphs (graph-a10,
 * and the same graph with the outside slot of S22 at 8 draws, graph-a10-out, and at 1 draw, graph-a10-out1) and on a graph built from the
 * same rows at every checkpoint (rebuild). Counts only, nothing timed; the distances are counted by the copy of the library that
 * scripts/instrument_distances.py makes.
 */
final class FilterChurn {
    private static final int DIM = 768, CLUSTERS = 8, K = 10;
    /** the live graphs, by the value of {@link GraphIndex#outsideDraws}; the arm rebuild follows them in the output */
    private static final String[] ARMS = {"graph-a10", "graph-a10-out", "graph-a10-out1", "rebuild"};
    private static final int[] DRAWS = {0, 8, 1};

    private FilterChurn() {}

    public static void main(String[] args) throws IOException {
        Map<String, String> o = new LinkedHashMap<>(Map.of("seed", "1", "rows", "10000", "turnover", "15", "checkpoints", "15", "queries", "25",
                "out", "target/filter-churn/out"));
        for (int i = 0; i + 1 < args.length; i += 2) {
            if (!args[i].startsWith("--") || o.put(args[i].substring(2), args[i + 1]) == null) throw new IllegalArgumentException("bad option " + args[i]);
        }
        // the data and the write mix of the screen, and the shape a10k (AgentMemory)
        Runbook.Params params = new Runbook.Params(Long.parseLong(o.get("seed")), DIM, Integer.parseInt(o.get("rows")), 1,
                Double.parseDouble(o.get("turnover")), CLUSTERS, 0.125, Integer.parseInt(o.get("checkpoints")), 100, 50, DIM);
        Path out = Path.of(o.get("out"));
        Files.createDirectories(out);
        Path file = out.resolve("churn.runbook");
        String sha = Runbook.generate(params).write(file);
        Runbook.Read read = Runbook.read(file);
        MemoryReplay.Answers answers = new MemoryReplay.Answers(read.runbook());
        float[][] centres = Runbook.centres(read.runbook().params, 0);
        // the queries: new rows of each cluster, from a stream of their own, the same at every checkpoint
        float[][][] queries = new float[CLUSTERS][][];
        for (int c = 0; c < CLUSTERS; c++) {
            queries[c] = Runbook.queriesOf(read.runbook().params, c, Integer.parseInt(o.get("queries")), 18_000_000L + 1000 * params.seed() + c);
        }
        if (!DistanceCount.active()) throw new IllegalStateException("compile the copy of the library that scripts/instrument_distances.py makes");
        List<String> lines = new ArrayList<>(List.of("seed\tcheckpoint\tarm\tfrom\tto\tqueries\tallowed\trecallSum\tshortOfAllowed\tshortOfTen\tempty\tscans\thits\tdistances"));
        MemoryReplay.Result r;
        try (Live arm = new Live(o.get("seed"), centres, queries, lines)) {
            r = MemoryReplay.run(read.runbook(), answers, () -> arm, 10);
        }
        Files.write(out.resolve("s22.tsv"), lines);
        List<String> result = List.of("RUN lanes=" + Kern.lanes() + " kernels=" + (Kernels.VECTOR ? "vector" : "scalar") + " runbookSha256=" + sha + " "
                + params.describe(), "REPLAY violations=" + r.violations.failing(r.atomicBatches, r.fullAnswers) + " added=" + r.added + " deleted=" + r.deleted
                + Bench.f(" recallChurnMean=%.4f recallFinal=%.4f", r.churnMeanRecall(), r.finalRecall()));
        Files.write(out.resolve("result.txt"), result);
        result.forEach(System.out::println);
        Files.delete(file);
    }

    /** the arm {@code graph} of the benchmark with its default settings, which also runs the filtered searches at every checkpoint */
    private static final class Live implements MemoryArm {
        private final String seed;
        private final GraphIndex[] graphs = new GraphIndex[DRAWS.length];
        /** graph-a10, which also answers the searches of the replay */
        private final GraphIndex index;
        private final float[][] centres;
        private final float[][][] queries;
        private final List<String> lines;
        /** the live rows in the order of their last write, as the arm rebuild keeps them */
        private final LinkedHashMap<Long, float[]> live = new LinkedHashMap<>();
        private final Map<Long, Integer> clusterOf = new java.util.HashMap<>();
        private int checkpoint;

        Live(String seed, float[][] centres, float[][][] queries, List<String> lines) {
            this.seed = seed;
            this.centres = centres;
            this.queries = queries;
            this.lines = lines;
            for (int g = 0; g < DRAWS.length; g++) {
                graphs[g] = new GraphIndex(DIM, Metric.COSINE);
                graphs[g].outsideDraws = DRAWS[g];
            }
            this.index = graphs[0];
        }

        @Override public void put(long id, float[] v) {
            live.remove(id);
            live.put(id, v);
            clusterOf.put(id, GraphShape.cluster(v, centres));
            for (GraphIndex g : graphs) g.add(id, v);
        }

        @Override public void delete(long id) {
            live.remove(id);
            clusterOf.remove(id);
            for (GraphIndex g : graphs) g.delete(id);
        }

        @Override public void maintain() {
            for (GraphIndex g : graphs) {
                int dead = g.tombstoneCount();
                if (dead > 0 && dead > 0.2 * g.size()) g.consolidate();
            }
        }

        @Override public Hit[] search(float[] q, int k, LongPredicate allow) { return index.search(q, k, allow); }
        @Override public long bytesHeld() { return index.bytesHeld(); }
        @Override public void close() {}

        @Override public void beforeCheckpoint() {
            GraphIndex rebuild = new GraphIndex(DIM, Metric.COSINE);
            live.forEach(rebuild::add);
            List<List<Long>> rows = new ArrayList<>();
            for (int c = 0; c < CLUSTERS; c++) rows.add(new ArrayList<>());
            for (long id : live.keySet()) rows.get(clusterOf.get(id)).add(id);
            for (int to = 0; to < CLUSTERS; to++) {
                int allowed = rows.get(to).size();
                if (allowed == 0) continue;
                for (int from = 0; from < CLUSTERS; from++) {
                    if (from == to) continue;
                    long[][] sum = new long[ARMS.length][6]; // shortOfAllowed, shortOfTen, empty, scans, hits, distances
                    double[] recall = new double[ARMS.length];
                    int want = Math.min(K, allowed);
                    for (float[] q : queries[from]) {
                        double[] near = new double[allowed];
                        for (int i = 0; i < allowed; i++) near[i] = dot(q, live.get(rows.get(to).get(i)));
                        Arrays.sort(near);
                        double kth = near[allowed - want] - 1e-6;
                        for (int a = 0; a < ARMS.length; a++) {
                            int target = to;
                            int[] calls = new int[1];
                            long before = DistanceCount.soFar();
                            Hit[] hits = (a < graphs.length ? graphs[a] : rebuild).search(q, K, id -> {
                                calls[0]++;
                                Integer c = clusterOf.get(id);
                                return c != null && c == target;
                            });
                            sum[a][5] += DistanceCount.soFar() - before;
                            int good = 0;
                            for (Hit h : hits) {
                                Integer c = clusterOf.get(h.id());
                                if (c == null || c != target) throw new IllegalStateException("a hit that is not allowed: " + h.id());
                                if (dot(q, live.get(h.id())) >= kth) good++;
                            }
                            recall[a] += (double) Math.min(good, want) / want;
                            if (hits.length < want) sum[a][0]++;
                            if (allowed >= K && hits.length < K) sum[a][1]++;
                            if (hits.length == 0) sum[a][2]++;
                            // a walk asks about fewer rows than are live here; a scan asks about every live row
                            if (calls[0] >= live.size()) sum[a][3]++;
                            sum[a][4] += hits.length;
                        }
                    }
                    for (int a = 0; a < ARMS.length; a++) {
                        lines.add(seed + "\t" + checkpoint + "\t" + ARMS[a] + "\t" + from + "\t" + to + "\t" + queries[from].length + "\t" + allowed
                                + "\t" + Bench.f("%.6f", recall[a]) + "\t" + sum[a][0] + "\t" + sum[a][1] + "\t" + sum[a][2] + "\t" + sum[a][3] + "\t" + sum[a][4]
                                + "\t" + sum[a][5]);
                    }
                }
            }
            System.out.println("checkpoint " + checkpoint + " live " + live.size() + " per cluster " + rows.stream().map(List::size).toList());
            checkpoint++;
        }

        private static double dot(float[] a, float[] b) {
            double d = 0;
            for (int i = 0; i < a.length; i++) d += (double) a[i] * b[i];
            return d;
        }
    }
}
