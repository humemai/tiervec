package ai.humem.tiervec;

import java.io.BufferedWriter;
import java.io.IOException;
import java.io.OutputStreamWriter;
import java.io.Writer;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.HashMap;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.function.LongPredicate;
import java.util.zip.GZIPOutputStream;

/**
 * Screen S25 (issue #161), research only: an in-place delete after IP-DiskANN ({@link GraphIndex#inPlaceDelete}) over the long churn. One
 * run replays the long churn into one arm, on generated data ({@code --data gen}, the runbook of S6, S18, and S22) or on the real-data pool
 * of S23 ({@code --data <dir>} that scripts/prep_pool.py wrote). Arms: graph-a10 (the defaults, consolidate() when deleted nodes pass 0.2 of
 * the live ones), graph-a10-ipd (the in-place delete, the same trigger for the sweep), graph-a10-eq (graph-a10 with the trigger of
 * {@code --consolidate-at}, the control at equal write distances), and rebuild (a new graph of the live rows at every checkpoint). At every
 * checkpoint, besides the searches and the lost-row count of the replay (issue #256), queries of one cluster search with a filter that
 * allows only the live rows of another, as in screen S18. Counts only, nothing timed; the distances are counted by the copy of the library
 * that scripts/instrument_distances.py makes.
 */
final class InPlaceScreen {
    private static final int DIM = 768, CLUSTERS = 8, K = 10, FILTERED = 25;
    private static final List<String> ARMS = List.of("graph-a10", "graph-a10-ipd", "graph-a10-eq", "rebuild");

    private InPlaceScreen() {}

    public static void main(String[] args) throws IOException {
        Map<String, String> o = new LinkedHashMap<>();
        o.put("data", "gen");
        o.put("seed", "1");
        o.put("rows", "10000");
        o.put("turnover", "15");
        o.put("checkpoints", "15");
        o.put("arm", "graph-a10");
        o.put("consolidate-at", "0.2");
        o.put("held", "2000");
        o.put("probe-every", "10");
        o.put("self-queries", String.valueOf(MemoryReplay.SELF_QUERIES));
        o.put("out", "target/in-place/out");
        for (int i = 0; i < args.length; i += 2) {
            String name = args[i].startsWith("--") ? args[i].substring(2) : "";
            if (!o.containsKey(name) || i + 1 >= args.length) throw new IllegalArgumentException("unknown option or missing value: " + args[i]);
            o.put(name, args[i + 1]);
        }
        String arm = o.get("arm");
        if (!ARMS.contains(arm)) throw new IllegalArgumentException("--arm is one of " + ARMS);
        double at = Double.parseDouble(o.get("consolidate-at"));
        if (!arm.equals("graph-a10-eq") && at != 0.2) throw new IllegalArgumentException("--consolidate-at is for graph-a10-eq only");
        if (!(at > 0 && at <= 1)) throw new IllegalArgumentException("--consolidate-at is above 0 and at most 1");
        if (!DistanceCount.active()) throw new IllegalStateException("compile the copy of the library that scripts/instrument_distances.py makes");
        long seed = Long.parseLong(o.get("seed"));
        int rows = Integer.parseInt(o.get("rows"));
        Path out = Path.of(o.get("out"));
        Files.createDirectories(out);
        List<String> result = new ArrayList<>();
        line(result, "IN-PLACE format=1 arm=" + arm + " consolidateAt=" + at + " jdk=" + System.getProperty("java.runtime.version") + " arch="
                + System.getProperty("os.arch") + " kernels=" + (Kernels.VECTOR ? "vector" : "scalar") + " lanes=" + Kern.lanes() + " commit="
                + Bench.sh("git", "rev-parse", "HEAD"));
        // the settings of the long churn of the screen: write mix, 100 queries per checkpoint, batches of at most 50, noise in every dimension
        Runbook.Params params = new Runbook.Params(seed, DIM, rows, 1, Double.parseDouble(o.get("turnover")), CLUSTERS, 0.125,
                Integer.parseInt(o.get("checkpoints")), 100, 50, DIM);
        Runbook runbook;
        float[][] centres;
        float[][][] filtered = new float[CLUSTERS][][];
        Map<float[], Integer> poolCluster;
        if (o.get("data").equals("gen")) {
            runbook = Runbook.generate(params);
            centres = Runbook.centres(params, 0);
            // the queries of S18: new rows of each cluster from a random stream of their own
            for (int c = 0; c < CLUSTERS; c++) filtered[c] = Runbook.queriesOf(params, c, FILTERED, 18_000_000L + 1000 * seed + c);
            poolCluster = null;
            line(result, "DATA generated");
        } else {
            RealPool pool = new RealPool(Path.of(o.get("data")), seed, Integer.parseInt(o.get("held")));
            line(result, "DATA " + pool.describe());
            runbook = Runbook.generate(params, pool);
            centres = pool.centres();
            Runbook.poolCentres = centres;
            for (int c = 0; c < CLUSTERS; c++) filtered[c] = pool.filtered[c];
            poolCluster = pool.cluster;
        }
        // the file is not kept: only the SHA-256 of what it would hold
        String sha = runbook.write(Path.of("/dev/null"));
        line(result, "RUNBOOK sha256=" + sha + " probeEvery=" + o.get("probe-every") + " " + params.describe());
        MemoryReplay.Answers answers = new MemoryReplay.Answers(runbook);
        line(result, Bench.f("ANSWERS queries=%d intrinsicDimension=%.1f contrast10=%.3f", answers.queries, answers.intrinsicDimension(), answers.contrast()));
        MemoryReplay.Result r;
        Arm replayed;
        try (Writer filter = new BufferedWriter(new OutputStreamWriter(new GZIPOutputStream(Files.newOutputStream(out.resolve("filter.tsv.gz"))),
                StandardCharsets.UTF_8), 1 << 16)) {
            filter.write("checkpoint\tfrom\tto\tquery\tallowed\twant\tgood\thits\tdistances\n");
            replayed = new Arm(arm, at, centres, poolCluster, filtered, filter);
            r = MemoryReplay.run(runbook, answers, () -> replayed, Integer.parseInt(o.get("probe-every")), Integer.parseInt(o.get("self-queries")));
        }
        List<String> checkpoints = new ArrayList<>(List.of("checkpoint\trecall\tselfQueried\tlost\t" + GraphShape.HEADER));
        for (int i = 0; i < r.recallSum.length; i++) {
            checkpoints.add(Bench.f("%d\t%.6f\t%d\t%d\t", i, r.recall(i), r.selfQueried[i], r.lost[i]) + r.shapes[i].row());
        }
        Files.write(out.resolve("checkpoints.tsv"), checkpoints);
        StringBuilder kinds = new StringBuilder();
        for (Violations.Kind k : Violations.Kind.values()) kinds.append(' ').append(k.key).append('=').append(r.violations.count(k));
        line(result, "REPLAY violations=" + r.violations.failing(r.atomicBatches, r.fullAnswers) + kinds + " added=" + r.added + " deleted=" + r.deleted
                + " searches=" + r.searches + " probes=" + r.probes + " writeDistances=" + r.writeDistances + " searchDistances=" + r.searchDistances
                + " checkpointSearches=" + r.checkpointSearches + " bytesHeld=" + r.bytesHeld + " liveRows=" + r.liveRows
                + Bench.f(" recallChurnMean=%.6f recallFinal=%.6f recallLowest=%.6f", r.churnMeanRecall(), r.finalRecall(), r.lowestRecall()));
        line(result, "MAINTAIN consolidations=" + replayed.consolidations + " orphansRepaired=" + replayed.orphansRepaired() + " " + replayed.ipd());
        for (String x : r.violations.examples) line(result, "EXAMPLE " + x);
        for (String x : r.failures) line(result, "FAILURE " + x);
        line(result, "SUMMARY status=OK");
        Files.write(out.resolve("result.txt"), result);
    }

    private static void line(List<String> result, String s) {
        result.add(s);
        System.out.println(s);
    }

    /** one arm with the settings of the screen, which also runs the filtered searches at every checkpoint */
    private static final class Arm implements MemoryArm {
        private final double at;
        private final float[][] centres;
        /** the cluster of every vector of the real set, or null on generated data (then the nearest centre) */
        private final Map<float[], Integer> poolCluster;
        private final float[][][] filtered;
        private final Writer out;
        /** the live graph, or null in the arm rebuild */
        private final GraphIndex live;
        /** rebuild: the graph of the last checkpoint, and the exact index that answers the searches between the checkpoints */
        private GraphIndex built;
        private final FlatIndex exact;
        /** the live rows in the order of their last write */
        private final LinkedHashMap<Long, float[]> rows = new LinkedHashMap<>();
        private final Map<Long, Integer> clusterOf = new HashMap<>();
        private int checkpoint;
        long consolidations;

        Arm(String name, double at, float[][] centres, Map<float[], Integer> poolCluster, float[][][] filtered, Writer out) {
            this.at = at;
            this.centres = centres;
            this.poolCluster = poolCluster;
            this.filtered = filtered;
            this.out = out;
            if (name.equals("rebuild")) {
                live = null;
                exact = new FlatIndex(DIM, Metric.COSINE);
            } else {
                live = new GraphIndex(DIM, Metric.COSINE);
                live.inPlaceDelete = name.equals("graph-a10-ipd");
                // no scan-first plan, as on the commit of the first run (92ea8a6), before #12 made 0.02 the default
                live.filterScanBelow(0);
                exact = null;
            }
        }

        private GraphIndex graph() { return live != null ? live : built; }

        int orphansRepaired() { return live == null ? 0 : live.orphansRepaired(); }

        String ipd() {
            if (live == null) return "ipd=off";
            return "ipd=" + (live.inPlaceDelete ? "on" : "off") + " ipdCalls=" + live.ipdCalls + " ipdInFound=" + live.ipdInFound + " ipdInTrue="
                    + live.ipdInTrue + " ipdOut=" + live.ipdOut + " ipdOffered=" + live.ipdOffered + " ipdPruned=" + live.ipdPruned;
        }

        @Override public void put(long id, float[] v) {
            rows.remove(id);
            rows.put(id, v);
            clusterOf.put(id, poolCluster != null ? poolCluster.get(v) : GraphShape.cluster(v, centres));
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
            if (dead > 0 && dead > at * live.size()) {
                live.consolidate();
                consolidations++;
            }
        }

        @Override public void beforeCheckpoint() {
            if (live != null) return;
            if (built != null) built.close();
            built = new GraphIndex(DIM, Metric.COSINE);
            built.filterScanBelow(0);
            rows.forEach(built::add);
        }

        @Override public Hit[] search(float[] q, int k, LongPredicate allow) { return live != null ? live.search(q, k, allow) : exact.search(q, k, allow); }
        @Override public Hit[] checkpointSearch(float[] q, int k, LongPredicate allow) { return graph().search(q, k, allow); }
        @Override public long bytesHeld() { return graph() == null ? 0 : graph().bytesHeld(); }

        @Override public void close() {
            if (live != null) live.close();
            if (built != null) built.close();
            if (exact != null) exact.close();
        }

        /** the shape of the graph against the centres of the data, then the filtered searches */
        @Override public void describe(GraphShape shape, float[][] ignored) {
            shape.add(graph(), centres);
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
            for (int to = 0; to < CLUSTERS; to++) {
                int allowed = of.get(to).size();
                if (allowed == 0) continue;
                for (int from = 0; from < CLUSTERS; from++) {
                    if (from == to) continue;
                    for (int qi = 0; qi < filtered[from].length; qi++) {
                        float[] q = filtered[from][qi];
                        double[] near = new double[allowed];
                        for (int i = 0; i < allowed; i++) near[i] = dot(q, of.get(to).get(i));
                        Arrays.sort(near);
                        int want = Math.min(K, allowed);
                        double kth = near[allowed - want] - 1e-6;
                        int target = to;
                        long before = DistanceCount.soFar();
                        Hit[] hits = g.search(q, K, id -> {
                            Integer c = clusterOf.get(id);
                            return c != null && c == target;
                        });
                        long distances = DistanceCount.soFar() - before;
                        int good = 0;
                        for (Hit h : hits) {
                            Integer c = clusterOf.get(h.id());
                            if (c == null || c != target) throw new IllegalStateException("a hit that is not allowed: " + h.id());
                            if (dot(q, rows.get(h.id())) >= kth) good++;
                        }
                        out.write(checkpoint + "\t" + from + "\t" + to + "\t" + qi + "\t" + allowed + "\t" + want + "\t" + Math.min(good, want) + "\t"
                                + hits.length + "\t" + distances + "\n");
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
