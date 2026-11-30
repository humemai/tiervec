import org.apache.lucene.codecs.Codec;
import org.apache.lucene.codecs.FilterCodec;
import org.apache.lucene.codecs.KnnVectorsFormat;
import org.apache.lucene.codecs.lucene99.Lucene99HnswVectorsFormat;
import org.apache.lucene.document.Document;
import org.apache.lucene.document.Field;
import org.apache.lucene.document.KnnFloatVectorField;
import org.apache.lucene.document.NumericDocValuesField;
import org.apache.lucene.document.StringField;
import org.apache.lucene.index.IndexWriter;
import org.apache.lucene.index.IndexWriterConfig;
import org.apache.lucene.index.LeafReaderContext;
import org.apache.lucene.index.NumericDocValues;
import org.apache.lucene.index.ReaderUtil;
import org.apache.lucene.index.SerialMergeScheduler;
import org.apache.lucene.index.Term;
import org.apache.lucene.index.VectorSimilarityFunction;
import org.apache.lucene.search.DocIdSetIterator;
import org.apache.lucene.search.IndexSearcher;
import org.apache.lucene.search.KnnFloatVectorQuery;
import org.apache.lucene.search.ScoreDoc;
import org.apache.lucene.search.SearcherFactory;
import org.apache.lucene.search.SearcherManager;
import org.apache.lucene.store.ByteBuffersDirectory;
import org.apache.lucene.util.Bits;
import org.apache.lucene.util.Version;

import java.io.IOException;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.Collections;
import java.util.Comparator;
import java.util.HashMap;
import java.util.HashSet;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.SplittableRandom;
import java.util.TreeMap;

/**
 * Issue #250: the long churn of JvLostRows.java (the same data and plan of writes) replayed into a Lucene index on Lucene's public API alone
 * (no tiervec code), used as the Lucene arm uses it: updateDocument and deleteDocuments by the term of the id, a near-real-time reader
 * refreshed after every 8 writes (the write mix: one search per 8 written rows), SerialMergeScheduler and the default merge policy, the HNSW
 * format with maxConn 16 and beamWidth 200, and KnnFloatVectorQuery with k 100 of which the first 10 are kept.
 *
 * <p>At every checkpoint it prints the lost rows, the recall@10 of 100 queries, and the segments. For each query with recall 0 (at most 3 per
 * checkpoint) it searches every segment that holds one of the true top 10 on its own (k 100) and prints how many of them that segment's
 * search returns, and the clusters of what it returns.
 */
public final class LuLostRows {
    private static final double SPREAD = 0.8;
    private static final String ID = "id", NUMBER = "n", VECTOR = "v";

    private long seed = 1;
    private int dim = 768, rows = 10_000, clusters = 8, checkpoints = 15, queries = 100, efSearch = 100, k = 10, refreshEvery = 8;
    private double turnover = 15;

    private SplittableRandom r;
    private float[][] centres;
    /** live rows: id to vector and cluster, in the order of their creation */
    private final LinkedHashMap<Long, float[]> live = new LinkedHashMap<>();
    private final Map<Long, Integer> clusterOf = new HashMap<>();
    private long nextId, written;
    private IndexWriter writer;
    private SearcherManager searchers;

    public static void main(String[] args) throws Exception {
        LuLostRows run = new LuLostRows();
        for (int i = 0; i < args.length; i += 2) {
            String v = args[i + 1];
            switch (args[i]) {
                case "--seed" -> run.seed = Long.parseLong(v);
                case "--dim" -> run.dim = Integer.parseInt(v);
                case "--rows" -> run.rows = Integer.parseInt(v);
                case "--turnover" -> run.turnover = Double.parseDouble(v);
                case "--checkpoints" -> run.checkpoints = Integer.parseInt(v);
                default -> throw new IllegalArgumentException("unknown option " + args[i]);
            }
        }
        run.run();
    }

    private void run() throws Exception {
        System.out.println("java=" + System.getProperty("java.version") + " lucene=" + Version.LATEST);
        System.out.println("seed=" + seed + " dim=" + dim + " rows=" + rows + " clusters=" + clusters + " turnover=" + turnover + " checkpoints="
                + checkpoints + " maxConn=16 beamWidth=200 k=" + efSearch + " refreshEvery=" + refreshEvery);
        r = new SplittableRandom(seed);
        centres = new float[clusters][];
        for (int c = 0; c < clusters; c++) centres[c] = unit();
        KnnVectorsFormat hnsw = new Lucene99HnswVectorsFormat(16, 200);
        IndexWriterConfig config = new IndexWriterConfig();
        config.setCodec(new FilterCodec("LuLostRows", Codec.getDefault()) {
            @Override public KnnVectorsFormat knnVectorsFormat() { return hnsw; }
        });
        config.setMergeScheduler(new SerialMergeScheduler());
        config.setCommitOnClose(false);
        writer = new IndexWriter(new ByteBuffersDirectory(), config);
        searchers = new SearcherManager(writer, new SearcherFactory());

        int half = Math.max(1, clusters / 2);
        for (int i = 0; i < rows; i++) put(nextId++, r.nextInt(half));
        int worst = checkpoint(0, -1);
        int retire = Math.max(4, rows / 10), rounds = (int) Math.ceil(turnover * rows / retire), points = Math.min(checkpoints, rounds), n = 1;
        for (int round = 0; round < rounds; round++) {
            round(retire, (half + round) % clusters, round % clusters);
            if ((long) (round + 1) * points / rounds > (long) round * points / rounds) worst = Math.max(worst, checkpoint(n++, round));
        }
        System.out.println("SUMMARY seed=" + seed + " lostMost=" + worst);
        searchers.close();
        writer.close();
    }

    // ---- the writes ----

    private void put(long id, int cluster) throws IOException {
        float[] v = draw(cluster);
        Document d = new Document();
        d.add(new StringField(ID, Long.toString(id), Field.Store.NO));
        d.add(new NumericDocValuesField(NUMBER, id));
        d.add(new KnnFloatVectorField(VECTOR, v, VectorSimilarityFunction.DOT_PRODUCT));
        writer.updateDocument(new Term(ID, Long.toString(id)), d);
        live.put(id, v);
        clusterOf.put(id, cluster);
        wrote();
    }

    private void delete(long id) throws IOException {
        writer.deleteDocuments(new Term(ID, Long.toString(id)));
        live.remove(id);
        wrote();
    }

    private void wrote() throws IOException {
        if (++written % refreshEvery == 0) searchers.maybeRefreshBlocking();
    }

    /** the plan of JvLostRows.round */
    private void round(int retire, int grows, int shrinks) throws IOException {
        int expire = retire * 3 / 10, drop = retire * 3 / 10, update = retire * 3 / 10, reuse = retire - expire - drop - update;
        List<Long> ids = new ArrayList<>(live.keySet());
        Set<Long> chosen = new HashSet<>();
        List<long[]> plan = new ArrayList<>();
        for (Long id : ids) {
            if (chosen.size() == expire) break;
            chosen.add(id);
            plan.add(new long[] {0, id});
        }
        List<Long> ofCluster = new ArrayList<>();
        for (Long id : ids) if (clusterOf.get(id) == shrinks && !chosen.contains(id)) ofCluster.add(id);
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

    private int checkpoint(int n, int round) throws IOException {
        searchers.maybeRefreshBlocking();
        IndexSearcher searcher = searchers.acquire();
        try {
            List<LeafReaderContext> leaves = searcher.getIndexReader().leaves();
            int lost = 0;
            for (Map.Entry<Long, float[]> e : live.entrySet()) {
                if (!top(searcher, leaves, e.getValue(), efSearch, k).contains(e.getKey())) lost++;
            }
            SplittableRandom qr = new SplittableRandom(seed * 1_000_003L + n);
            List<Long> ids = new ArrayList<>(live.keySet());
            double sum = 0, min = 1;
            int below = 0, zeros = 0;
            List<String> details = new ArrayList<>();
            for (int i = 0; i < queries; i++) {
                int cluster = clusterOf.get(ids.get(qr.nextInt(ids.size())));
                float[] q = near(centres[cluster], SPREAD, qr);
                List<Long> truth = exact(q);
                List<Long> found = top(searcher, leaves, q, efSearch, k);
                int hits = 0;
                for (long id : found) if (truth.contains(id)) hits++;
                double recall = hits / (double) k;
                sum += recall;
                min = Math.min(min, recall);
                if (recall < 0.9) below++;
                if (recall == 0) {
                    zeros++;
                    if (details.size() < 3) details.add(zero(leaves, q, cluster, truth, found));
                }
            }
            StringBuilder segs = new StringBuilder();
            for (LeafReaderContext leaf : leaves) segs.append(leaf.reader().numDocs()).append('/').append(leaf.reader().maxDoc()).append(',');
            System.out.println("CHECKPOINT " + n + " round=" + (round + 1) + " live=" + live.size() + " lost=" + lost + " lostShare="
                    + String.format("%.4f", lost / (double) live.size()) + " recallMean=" + String.format("%.4f", sum / queries) + " recallMin="
                    + String.format("%.2f", min) + " below0.9=" + below + "/" + queries + " recall0=" + zeros + " segments(live/maxDoc)=" + segs);
            for (String d : details) System.out.println(d);
            return lost;
        } finally {
            searchers.release(searcher);
        }
    }

    /** the ids of the first {@code keep} hits of a KnnFloatVectorQuery with k {@code width} */
    private static List<Long> top(IndexSearcher searcher, List<LeafReaderContext> leaves, float[] q, int width, int keep) throws IOException {
        ScoreDoc[] docs = searcher.search(new KnnFloatVectorQuery(VECTOR, q, width), keep).scoreDocs;
        List<Long> ids = new ArrayList<>();
        for (ScoreDoc d : docs) {
            LeafReaderContext leaf = leaves.get(ReaderUtil.subIndex(d.doc, leaves));
            NumericDocValues number = leaf.reader().getNumericDocValues(NUMBER);
            if (!number.advanceExact(d.doc - leaf.docBase)) throw new IllegalStateException("a hit without an id");
            ids.add(number.longValue());
        }
        return ids;
    }

    private List<Long> exact(float[] q) {
        List<Map.Entry<Long, Float>> all = new ArrayList<>();
        for (Map.Entry<Long, float[]> e : live.entrySet()) all.add(Map.entry(e.getKey(), dot(q, e.getValue())));
        all.sort(Map.Entry.<Long, Float>comparingByValue(Comparator.reverseOrder()));
        List<Long> ids = new ArrayList<>();
        for (int i = 0; i < k && i < all.size(); i++) ids.add(all.get(i).getKey());
        return ids;
    }

    /** a query with recall 0: every segment that holds one of its true top 10, searched on its own with k 100 */
    private String zero(List<LeafReaderContext> leaves, float[] q, int cluster, List<Long> truth, List<Long> found) throws IOException {
        Map<Long, Integer> clusterFound = new TreeMap<>();
        for (long id : found) clusterFound.merge((long) clusterOf.get(id), 1, Integer::sum);
        StringBuilder s = new StringBuilder("  RECALL0 queryCluster=" + cluster + " clustersReturned=" + clusterFound);
        for (int i = 0; i < leaves.size(); i++) {
            LeafReaderContext leaf = leaves.get(i);
            Set<Long> here = new HashSet<>();
            Bits liveDocs = leaf.reader().getLiveDocs();
            NumericDocValues number = leaf.reader().getNumericDocValues(NUMBER);
            for (int d = number.nextDoc(); d != DocIdSetIterator.NO_MORE_DOCS; d = number.nextDoc()) {
                if ((liveDocs == null || liveDocs.get(d)) && truth.contains(number.longValue())) here.add(number.longValue());
            }
            if (here.isEmpty()) continue;
            IndexSearcher alone = new IndexSearcher(leaf.reader());
            List<LeafReaderContext> one = alone.getIndexReader().leaves();
            List<Long> leafTop = top(alone, one, q, efSearch, efSearch);
            int got = 0;
            for (long id : here) if (leafTop.contains(id)) got++;
            Map<Long, Integer> leafClusters = new TreeMap<>();
            for (long id : leafTop.subList(0, Math.min(k, leafTop.size()))) leafClusters.merge((long) clusterOf.get(id), 1, Integer::sum);
            int ofCluster = 0;
            Bits ld = leaf.reader().getLiveDocs();
            NumericDocValues nv = leaf.reader().getNumericDocValues(NUMBER);
            for (int d = nv.nextDoc(); d != DocIdSetIterator.NO_MORE_DOCS; d = nv.nextDoc()) {
                if ((ld == null || ld.get(d)) && live.containsKey(nv.longValue()) && clusterOf.get(nv.longValue()) == cluster) ofCluster++;
            }
            s.append("; segment ").append(i).append(" (").append(leaf.reader().numDocs()).append(" live of ").append(leaf.reader().maxDoc())
                    .append(", ").append(ofCluster).append(" of the query's cluster) holds ").append(here.size()).append(" of the top 10, its own k=100 search returns ")
                    .append(got).append(", its first 10 are of clusters ").append(leafClusters);
        }
        return s.toString();
    }

    // ---- the data (as in JvLostRows) ----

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

    private static float dot(float[] a, float[] b) {
        float s = 0;
        for (int i = 0; i < a.length; i++) s += a[i] * b[i];
        return s;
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
}
