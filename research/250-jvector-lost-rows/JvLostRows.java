import io.github.jbellis.jvector.graph.GraphIndexBuilder;
import io.github.jbellis.jvector.graph.GraphSearcher;
import io.github.jbellis.jvector.graph.ImmutableGraphIndex;
import io.github.jbellis.jvector.graph.ImmutableGraphIndex.NodeAtLevel;
import io.github.jbellis.jvector.graph.RandomAccessVectorValues;
import io.github.jbellis.jvector.graph.SearchResult;
import io.github.jbellis.jvector.graph.similarity.BuildScoreProvider;
import io.github.jbellis.jvector.graph.similarity.DefaultSearchScoreProvider;
import io.github.jbellis.jvector.util.Bits;
import io.github.jbellis.jvector.vector.VectorSimilarityFunction;
import io.github.jbellis.jvector.vector.VectorizationProvider;
import io.github.jbellis.jvector.vector.types.VectorFloat;
import io.github.jbellis.jvector.vector.types.VectorTypeSupport;

import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.BitSet;
import java.util.Collections;
import java.util.HashMap;
import java.util.HashSet;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.SplittableRandom;
import java.util.concurrent.ForkJoinPool;

/**
 * Issue #250: the long churn of the agent-memory benchmark replayed into one JVector graph, on JVector's public API alone (no tiervec code).
 * The graph is used as the JVector arm uses it: addGraphNode under a new ordinal for every version of a row, markNodeDeleted for the old
 * version, removeDeletedNodes when the marked nodes are more than 0.2 times the live ones, no cleanup(), one worker for the builder's
 * executors, and a search with exact scores, k 10 and rerankK 100. Unlike the arm, vectors of removed nodes are kept.
 *
 * <p>The data has the shape of the screen: unit vectors in {@code --dim} dimensions around {@code --clusters} random unit centres, noise of
 * length 0.8, four clusters live at the start, and every round retires 1,000 row versions from one cluster and writes into another.
 *
 * <p>At every checkpoint it prints the live rows that a search with their own vector does not return (lost), the recall@10 of 100 queries,
 * the entry node, and, per level from the entry's level down, the nodes that the edges of that level reach from the entry and the clusters
 * they cover. When more than 20% of the rows are lost, it also moves the entry to a live node of another cluster on the entry's level
 * (setEntryPoint), counts the lost rows again, and puts the entry back.
 *
 * <p>With {@code --cleanup true} (datastax/jvector#805, which repairs unreachable nodes in cleanup()), every checkpoint also calls cleanup()
 * after its measures and prints the same measures again on a line that starts with CLEANUP; the churn then goes on from the cleaned graph.
 */
public final class JvLostRows {
    private static final VectorTypeSupport VTS = VectorizationProvider.getInstance().getVectorTypeSupport();
    private static final VectorSimilarityFunction DOT = VectorSimilarityFunction.DOT_PRODUCT;
    private static final double SPREAD = 0.8;

    private long seed = 1;
    private int dim = 768, rows = 10_000, clusters = 8, checkpoints = 15, queries = 100, efSearch = 100, k = 10;
    private double turnover = 15, removeAt = 0.2;
    private List<Integer> degrees = List.of(32, 16);
    private boolean cleanup;

    private SplittableRandom r;
    private float[][] centres;
    private Store store;
    private int[] clusterOf = new int[1 << 16];
    /** live rows: id to ordinal, in the order of their creation */
    private final LinkedHashMap<Long, Integer> live = new LinkedHashMap<>();
    private long nextId;
    private int marked, removals, entryReplacedByRemoval, entryRaisedByInsert, cleanups, lostMostAfterCleanup;
    private GraphIndexBuilder builder;
    private ImmutableGraphIndex graph;

    public static void main(String[] args) throws Exception {
        JvLostRows run = new JvLostRows();
        for (int i = 0; i < args.length; i += 2) {
            String v = args[i + 1];
            switch (args[i]) {
                case "--seed" -> run.seed = Long.parseLong(v);
                case "--dim" -> run.dim = Integer.parseInt(v);
                case "--rows" -> run.rows = Integer.parseInt(v);
                case "--clusters" -> run.clusters = Integer.parseInt(v);
                case "--turnover" -> run.turnover = Double.parseDouble(v);
                case "--checkpoints" -> run.checkpoints = Integer.parseInt(v);
                case "--degrees" -> run.degrees = Arrays.stream(v.split(",")).map(Integer::valueOf).toList();
                case "--cleanup" -> run.cleanup = Boolean.parseBoolean(v);
                default -> throw new IllegalArgumentException("unknown option " + args[i]);
            }
        }
        run.run();
    }

    private void run() throws Exception {
        String jar = GraphIndexBuilder.class.getProtectionDomain().getCodeSource().getLocation().getPath();
        System.out.println("java=" + System.getProperty("java.version") + " library=" + jar.substring(jar.lastIndexOf('/') + 1) + " provider="
                + VectorizationProvider.getInstance().getClass().getSimpleName());
        System.out.println("seed=" + seed + " dim=" + dim + " rows=" + rows + " clusters=" + clusters + " turnover=" + turnover + " checkpoints="
                + checkpoints + " degrees=" + degrees + " beamWidth=200 alpha=1.2 neighborOverflow=1.2 efSearch=" + efSearch + " removeAt=" + removeAt
                + " cleanup=" + cleanup);
        store = new Store(dim);
        r = new SplittableRandom(seed);
        centres = new float[clusters][];
        for (int c = 0; c < clusters; c++) centres[c] = unit();
        ForkJoinPool pool = new ForkJoinPool(1);
        builder = GraphIndexBuilder.builder(BuildScoreProvider.randomAccessScoreProvider(store, DOT), dim, degrees).withBeamWidth(200)
                .withNeighborOverflow(1.2f).withAlpha(1.2f).withSimdExecutor(pool).withParallelExecutor(pool).build();
        graph = builder.getGraph();

        int half = Math.max(1, clusters / 2);
        for (int i = 0; i < rows; i++) put(nextId++, r.nextInt(half));
        int worst = checkpoint(0, -1);
        int retire = Math.max(4, rows / 10), rounds = (int) Math.ceil(turnover * rows / retire), points = Math.min(checkpoints, rounds), n = 1;
        for (int round = 0; round < rounds; round++) {
            round(retire, (half + round) % clusters, round % clusters);
            if ((long) (round + 1) * points / rounds > (long) round * points / rounds) worst = Math.max(worst, checkpoint(n++, round));
        }
        System.out.println("SUMMARY seed=" + seed + " degrees=" + degrees + " lostMost=" + worst + " removals=" + removals + " entryReplacedByRemoval="
                + entryReplacedByRemoval + " entryRaisedByInsert=" + entryRaisedByInsert
                + (cleanup ? " cleanups=" + cleanups + " lostMostAfterCleanup=" + lostMostAfterCleanup : ""));
        builder.close();
        pool.shutdown();
    }

    // ---- the writes ----

    private void put(long id, int cluster) {
        Integer old = live.get(id);
        if (old != null) mark(old);
        int ordinal = store.size();
        VectorFloat<?> v = VTS.createFloatVector(draw(cluster));
        store.add(v);
        if (ordinal >= clusterOf.length) clusterOf = Arrays.copyOf(clusterOf, 2 * clusterOf.length);
        clusterOf[ordinal] = cluster;
        NodeAtLevel before = graph.getView().entryNode();
        builder.addGraphNode(ordinal, v);
        if (before != null && graph.getView().entryNode().node != before.node) entryRaisedByInsert++;
        live.put(id, ordinal);
        maintain();
    }

    private void delete(long id) {
        Integer old = live.remove(id);
        if (old != null) mark(old);
        maintain();
    }

    private void mark(int ordinal) {
        builder.markNodeDeleted(ordinal);
        marked++;
    }

    private void maintain() {
        if (marked == 0 || marked <= removeAt * live.size()) return;
        NodeAtLevel before = graph.getView().entryNode();
        builder.removeDeletedNodes();
        marked = 0;
        removals++;
        NodeAtLevel after = graph.getView().entryNode();
        if (after.node != before.node) {
            entryReplacedByRemoval++;
            var view = graph.getView();
            System.out.println("REMOVAL " + removals + " entry " + before.node + " (level " + before.level + ", cluster " + clusterOf[before.node]
                    + ") -> " + after.node + " (level " + after.level + ", cluster " + clusterOf[after.node] + ", degree on its level "
                    + view.getNeighborsIterator(after.level, after.node).size() + ") maxLevel=" + graph.getMaxLevel() + " levelSizes=" + levelSizes());
        }
    }

    /** one round of the churn, as the runbook plans it: 30% expire (oldest first), 30% drop from the shrinking cluster, 30% update, 10% reuse */
    private void round(int retire, int grows, int shrinks) {
        int expire = retire * 3 / 10, drop = retire * 3 / 10, update = retire * 3 / 10, reuse = retire - expire - drop - update;
        List<Long> ids = new ArrayList<>(live.keySet());
        Set<Long> chosen = new HashSet<>();
        List<long[]> plan = new ArrayList<>(); // {kind, id}: 0 delete, 1 put into grows, 2 reuse (delete, then put), 3 create
        for (Long id : ids) {
            if (chosen.size() == expire) break;
            chosen.add(id);
            plan.add(new long[] {0, id});
        }
        List<Long> ofCluster = new ArrayList<>();
        for (Long id : ids) if (clusterOf[live.get(id)] == shrinks && !chosen.contains(id)) ofCluster.add(id);
        for (int i = 0; i < drop; i++) {
            long id;
            if (i < ofCluster.size()) {
                Collections.swap(ofCluster, i, i + r.nextInt(ofCluster.size() - i));
                id = ofCluster.get(i);
                chosen.add(id);
            } else {
                id = pickOther(ids, chosen);
            }
            plan.add(new long[] {0, id});
        }
        for (int i = 0; i < update; i++) plan.add(new long[] {1, pickOther(ids, chosen)});
        for (int i = 0; i < reuse; i++) {
            long id = pickOther(ids, chosen);
            plan.add(new long[] {2, id});
            plan.add(new long[] {2, id});
        }
        for (int i = 0; i < expire + drop; i++) plan.add(new long[] {3, 0});
        for (int i = plan.size() - 1; i > 0; i--) Collections.swap(plan, i, r.nextInt(i + 1));
        Set<Long> deletedForReuse = new HashSet<>();
        for (long[] x : plan) {
            if (x[0] == 0) delete(x[1]);
            else if (x[0] == 1) put(x[1], grows);
            else if (x[0] == 2) {
                if (deletedForReuse.add(x[1])) delete(x[1]);
                else put(x[1], grows);
            } else put(nextId++, grows);
        }
    }

    private long pickOther(List<Long> ids, Set<Long> chosen) {
        while (true) {
            long id = ids.get(r.nextInt(ids.size()));
            if (chosen.add(id)) return id;
        }
    }

    // ---- the measures of a checkpoint ----

    private int checkpoint(int n, int round) {
        maintain();
        int lost = measure("CHECKPOINT", n, round);
        if (cleanup) {
            builder.cleanup();
            marked = 0; // cleanup() removes every marked node
            cleanups++;
            lostMostAfterCleanup = Math.max(lostMostAfterCleanup, measure("CLEANUP", n, round));
        }
        return lost;
    }

    private int measure(String label, int n, int round) {
        var view = graph.getView();
        NodeAtLevel entry = view.entryNode();
        int[] liveBy = new int[clusters];
        for (int o : live.values()) liveBy[clusterOf[o]]++;
        int[] lostBy = lostRows();
        int lost = Arrays.stream(lostBy).sum();
        double[] recall = recall(new SplittableRandom(seed * 1_000_003L + n));
        double mean = Arrays.stream(recall).average().orElse(1), min = Arrays.stream(recall).min().orElse(1);
        long below = Arrays.stream(recall).filter(x -> x < 0.9).count();
        StringBuilder s = new StringBuilder();
        s.append(label).append(' ').append(n).append(" round=").append(round + 1).append(" live=").append(live.size()).append(" marked=").append(marked)
                .append(" lost=").append(lost).append(" lostShare=").append(String.format("%.4f", lost / (double) live.size()))
                .append(" recallMean=").append(String.format("%.4f", mean)).append(" recallMin=").append(String.format("%.2f", min))
                .append(" below0.9=").append(below).append('/').append(recall.length)
                .append(" entry=").append(entry.node).append(" entryLevel=").append(entry.level).append(" entryCluster=").append(clusterOf[entry.node])
                .append(" entryLive=").append(view.liveNodes().get(entry.node)).append(" maxLevel=").append(graph.getMaxLevel())
                .append(" levelSizes=").append(levelSizes());
        s.append(" liveByCluster=").append(Arrays.toString(liveBy)).append(" lostByCluster=").append(Arrays.toString(lostBy));
        for (int level = entry.level; level >= 0; level--) s.append(' ').append(reach(view, entry, level));
        System.out.println(s);
        if (label.equals("CHECKPOINT") && lost > 0.2 * live.size()) moveEntry(entry, lost);
        return lost;
    }

    /** the live rows that a search with their own vector does not return, by cluster */
    private int[] lostRows() {
        int[] lostBy = new int[clusters];
        try (GraphSearcher searcher = new GraphSearcher(graph)) {
            for (int o : live.values()) {
                searcher.setView(graph.getView());
                SearchResult found = searcher.search(DefaultSearchScoreProvider.exact(store.getVector(o), DOT, store), k, efSearch,
                        Float.NEGATIVE_INFINITY, 0.0f, Bits.ALL);
                boolean hit = false;
                for (SearchResult.NodeScore x : found.getNodes()) hit |= x.node == o;
                if (!hit) lostBy[clusterOf[o]]++;
            }
        } catch (java.io.IOException e) {
            throw new java.io.UncheckedIOException(e);
        }
        return lostBy;
    }

    /** recall@10 of queries drawn as new rows of the cluster of a random live row, against the exact top 10 of the live rows */
    private double[] recall(SplittableRandom qr) {
        List<Integer> ordinals = new ArrayList<>(live.values());
        double[] out = new double[queries];
        try (GraphSearcher searcher = new GraphSearcher(graph)) {
            for (int i = 0; i < queries; i++) {
                float[] q = near(centres[clusterOf[ordinals.get(qr.nextInt(ordinals.size()))]], SPREAD, qr);
                VectorFloat<?> qv = VTS.createFloatVector(q);
                float[] best = new float[k];
                int[] bestNode = new int[k];
                Arrays.fill(best, Float.NEGATIVE_INFINITY);
                for (int o : ordinals) {
                    float score = DOT.compare(qv, store.getVector(o));
                    if (score <= best[k - 1]) continue;
                    int j = k - 1;
                    while (j > 0 && best[j - 1] < score) {
                        best[j] = best[j - 1];
                        bestNode[j] = bestNode[j - 1];
                        j--;
                    }
                    best[j] = score;
                    bestNode[j] = o;
                }
                searcher.setView(graph.getView());
                SearchResult found = searcher.search(DefaultSearchScoreProvider.exact(qv, DOT, store), k, efSearch, Float.NEGATIVE_INFINITY, 0.0f,
                        Bits.ALL);
                Set<Integer> truth = new HashSet<>();
                for (int b : bestNode) truth.add(b);
                int hits = 0;
                for (SearchResult.NodeScore x : found.getNodes()) if (truth.contains(x.node)) hits++;
                out[i] = hits / (double) k;
            }
        } catch (java.io.IOException e) {
            throw new java.io.UncheckedIOException(e);
        }
        return out;
    }

    /** level L: the nodes of that level that its edges reach from the entry, the clusters they cover, and the edges between clusters */
    private String reach(ImmutableGraphIndex.View view, NodeAtLevel entry, int level) {
        Bits liveBits = view.liveNodes();
        BitSet seen = new BitSet();
        ArrayDeque<Integer> next = new ArrayDeque<>();
        seen.set(entry.node);
        next.add(entry.node);
        int liveReached = 0;
        Set<Integer> covered = new java.util.TreeSet<>();
        while (!next.isEmpty()) {
            int node = next.poll();
            if (liveBits.get(node)) {
                liveReached++;
                covered.add(clusterOf[node]);
            }
            for (var it = view.getNeighborsIterator(level, node); it.hasNext(); ) {
                int m = it.nextInt();
                if (!seen.get(m)) {
                    seen.set(m);
                    next.add(m);
                }
            }
        }
        int liveAtLevel = 0;
        long edges = 0, cross = 0;
        for (var it = graph.getNodes(level); it.hasNext(); ) {
            int node = it.nextInt();
            if (!liveBits.get(node)) continue;
            liveAtLevel++;
            for (var nb = view.getNeighborsIterator(level, node); nb.hasNext(); ) {
                int m = nb.nextInt();
                edges++;
                if (clusterOf[m] != clusterOf[node]) cross++;
            }
        }
        return "L" + level + "{reachedLive=" + liveReached + "/" + liveAtLevel + " clusters=" + covered + " entryDegree="
                + view.getNeighborsIterator(level, entry.node).size() + " crossClusterEdges=" + cross + "/" + edges + "}";
    }

    /** the lost rows again with the entry moved to the first live node of each other cluster on the entry's level; the entry is put back */
    private void moveEntry(NodeAtLevel entry, int lost) {
        Bits liveBits = graph.getView().liveNodes();
        Map<Integer, Integer> firstOf = new HashMap<>();
        for (var it = graph.getNodes(entry.level); it.hasNext(); ) {
            int node = it.nextInt();
            if (liveBits.get(node) && node != entry.node) firstOf.putIfAbsent(clusterOf[node], node);
        }
        StringBuilder s = new StringBuilder("  MOVED ENTRY (level " + entry.level + "): entry " + entry.node + " cluster " + clusterOf[entry.node]
                + " lost=" + lost);
        for (var e : new java.util.TreeMap<>(firstOf).entrySet()) {
            builder.setEntryPoint(entry.level, e.getValue());
            int moved = Arrays.stream(lostRows()).sum();
            s.append("; entry ").append(e.getValue()).append(" cluster ").append(e.getKey()).append(" lost=").append(moved);
        }
        builder.setEntryPoint(entry.level, entry.node);
        if (firstOf.isEmpty()) s.append("; no other live node on that level");
        System.out.println(s);
    }

    private String levelSizes() {
        int[] sizes = new int[graph.getMaxLevel() + 1];
        for (int level = 0; level < sizes.length; level++) sizes[level] = graph.size(level);
        return Arrays.toString(sizes).replace(" ", "");
    }

    // ---- the data ----

    private float[] unit() {
        float[] v = new float[dim];
        for (int i = 0; i < dim; i++) v[i] = (float) gauss(r);
        norm(v);
        return v;
    }

    private float[] draw(int cluster) { return near(centres[cluster], SPREAD, r); }

    private float[] near(float[] v, double noise, SplittableRandom rnd) {
        float scale = (float) (noise / Math.sqrt(v.length));
        float[] w = new float[v.length];
        for (int i = 0; i < v.length; i++) w[i] = v[i] + scale * (float) gauss(rnd);
        norm(w);
        return w;
    }

    private static double gauss(SplittableRandom rnd) {
        double u = 1 - rnd.nextDouble(), v = rnd.nextDouble();
        return Math.sqrt(-2 * Math.log(u)) * Math.cos(2 * Math.PI * v);
    }

    private static void norm(float[] v) {
        double n = 0;
        for (float x : v) n += (double) x * x;
        float inv = (float) (1 / Math.sqrt(n));
        for (int i = 0; i < v.length; i++) v[i] *= inv;
    }

    /** the vectors by ordinal; one writer, and the builder reads them on the writer's thread or on its one worker after a join */
    private static final class Store implements RandomAccessVectorValues {
        private final List<VectorFloat<?>> vectors = new ArrayList<>();
        private final int dim;

        Store(int dim) { this.dim = dim; }

        void add(VectorFloat<?> v) { vectors.add(v); }

        @Override public int size() { return vectors.size(); }
        @Override public int dimension() { return dim; }
        @Override public VectorFloat<?> getVector(int node) { return vectors.get(node); }
        @Override public boolean isValueShared() { return false; }
        @Override public RandomAccessVectorValues copy() { return this; }
    }
}
