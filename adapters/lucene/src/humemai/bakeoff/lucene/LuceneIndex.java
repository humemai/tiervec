package humemai.bakeoff.lucene;

import java.io.IOException;
import java.lang.management.GarbageCollectorMXBean;
import java.lang.management.ManagementFactory;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.nio.FloatBuffer;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.List;
import java.util.Map;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.Future;
import java.util.concurrent.atomic.AtomicLong;

import org.apache.lucene.codecs.KnnVectorsFormat;
import org.apache.lucene.codecs.lucene104.Lucene104Codec;
import org.apache.lucene.codecs.lucene104.Lucene104HnswScalarQuantizedVectorsFormat;
import org.apache.lucene.codecs.lucene99.Lucene99HnswVectorsFormat;
import org.apache.lucene.document.Document;
import org.apache.lucene.document.KnnFloatVectorField;
import org.apache.lucene.document.NumericDocValuesField;
import org.apache.lucene.document.StringField;
import org.apache.lucene.document.Field;
import org.apache.lucene.index.ConcurrentMergeScheduler;
import org.apache.lucene.index.DirectoryReader;
import org.apache.lucene.index.IndexCommit;
import org.apache.lucene.index.IndexWriter;
import org.apache.lucene.index.IndexWriterConfig;
import org.apache.lucene.index.KeepOnlyLastCommitDeletionPolicy;
import org.apache.lucene.index.LeafReaderContext;
import org.apache.lucene.index.MergePolicy;
import org.apache.lucene.index.MergeScheduler;
import org.apache.lucene.index.NumericDocValues;
import org.apache.lucene.index.SnapshotDeletionPolicy;
import org.apache.lucene.index.Term;
import org.apache.lucene.index.TieredMergePolicy;
import org.apache.lucene.index.VectorSimilarityFunction;
import org.apache.lucene.search.IndexSearcher;
import org.apache.lucene.search.KnnFloatVectorQuery;
import org.apache.lucene.search.Query;
import org.apache.lucene.search.RescoreTopNQuery;
import org.apache.lucene.search.ScoreDoc;
import org.apache.lucene.search.SearcherManager;
import org.apache.lucene.search.TopDocs;
import org.apache.lucene.store.Directory;
import org.apache.lucene.store.FSDirectory;
import org.apache.lucene.store.MMapDirectory;
import org.apache.lucene.store.NRTCachingDirectory;
import org.apache.lucene.util.quantization.QuantizedByteVectorValues.ScalarEncoding;

/** One Lucene index behind the bk_* interface. See the README of this folder for every choice. */
final class LuceneIndex {
    static final String VEC = "v", ID = "id", IDV = "idv";

    /** An error that carries a BK_E_* code. */
    static final class Bk extends Exception {
        final int code;
        Bk(int code, String m) { super(m); this.code = code; }
    }

    /** The merge scheduler of Lucene, with counters (the merge threads are the scheduler's own; they are counted against `threads`). */
    static final class CountingScheduler extends ConcurrentMergeScheduler {
        final AtomicLong started = new AtomicLong(), merges = new AtomicLong(), mergeNs = new AtomicLong(), maxMergeNs = new AtomicLong(), mergedDocs = new AtomicLong();
        @Override protected void doMerge(MergeScheduler.MergeSource src, MergePolicy.OneMerge m) throws IOException {
            long t0 = System.nanoTime();
            started.incrementAndGet();
            try { super.doMerge(src, m); } finally {
                long d = System.nanoTime() - t0;
                merges.incrementAndGet();
                mergeNs.addAndGet(d);
                maxMergeNs.accumulateAndGet(d, Math::max);
                mergedDocs.addAndGet(m.totalNumDocs());
            }
        }
    }

    final int dim, metric, threads;
    final VectorSimilarityFunction sim;
    final Map<String, Object> params;
    final Path dir;
    final boolean ownsDir;
    final String format, encoding;
    final boolean rescore, refreshPerWrite;
    final int m, beam, buildThreads;
    final MMapDirectory fs;
    final Directory d;
    final IndexWriter w;
    final SnapshotDeletionPolicy sdp;
    final CountingScheduler cms;
    final SearcherManager sm;
    final LongSet live = new LongSet();
    final int buildMerge; // 0 none, 1 wait for the scheduler, 2 force merge to one segment
    final java.util.ArrayList<String> slowRefreshes = new java.util.ArrayList<>();
    final long bornNs = System.nanoTime();
    String err = "";
    volatile boolean dirty;
    boolean built;
    long refreshes, refreshNs, maxRefreshNs, adds, updates, removes, searches;
    long buildNs;
    final String paramsJson;

    static String str(Map<String, Object> p, String k, String dflt) { Object v = p.get(k); return v == null ? dflt : v.toString(); }
    static double num(Map<String, Object> p, String k, double dflt) {
        Object v = p.get(k);
        if (v == null) return dflt;
        if (!(v instanceof Number)) throw new IllegalArgumentException("params." + k + " is not a number");
        return ((Number) v).doubleValue();
    }
    static boolean bool(Map<String, Object> p, String k, boolean dflt) {
        Object v = p.get(k);
        if (v == null) return dflt;
        if (!(v instanceof Boolean)) throw new IllegalArgumentException("params." + k + " is not a boolean");
        return (Boolean) v;
    }

    LuceneIndex(int dim, int metric, String paramsJson, int threads, String loadFrom) throws Exception {
        this.dim = dim; this.metric = metric; this.threads = threads; this.paramsJson = paramsJson;
        params = Json.parseObject(paramsJson);
        sim = metric == 0 ? VectorSimilarityFunction.EUCLIDEAN : VectorSimilarityFunction.COSINE;
        format = str(params, "format", "hnsw");           // "hnsw" float32 | "sq" scalar quantized
        encoding = str(params, "encoding", "UNSIGNED_BYTE"); // ScalarEncoding, used when format = sq
        m = (int) num(params, "M", Lucene99HnswVectorsFormat.DEFAULT_MAX_CONN);
        beam = (int) num(params, "beam_width", Lucene99HnswVectorsFormat.DEFAULT_BEAM_WIDTH);
        int mergeWorkers = (int) num(params, "merge_workers", 1);
        rescore = bool(params, "rescore", !format.equals("hnsw"));
        refreshPerWrite = str(params, "refresh", "write").equals("write");
        buildThreads = Math.max(1, (int) num(params, "build_threads", threads));
        double ram = num(params, "ram_buffer_mb", 256);
        String bm = str(params, "build_merge", "wait");
        buildMerge = bm.equals("none") ? 0 : bm.equals("force") ? 2 : 1;
        if (!format.equals("hnsw") && !format.equals("sq")) throw new IllegalArgumentException("params.format is hnsw or sq");
        if (dim > 1024) throw new IllegalArgumentException("Lucene's vector formats take at most 1024 dimensions");
        KnnVectorsFormat kf;
        if (format.equals("hnsw")) kf = new Lucene99HnswVectorsFormat(m, beam, mergeWorkers, null);
        else kf = new Lucene104HnswScalarQuantizedVectorsFormat(ScalarEncoding.valueOf(encoding), m, beam, mergeWorkers, null);
        final KnnVectorsFormat kvf = kf;
        Path p;
        if (loadFrom != null) { p = Path.of(loadFrom); ownsDir = false; }
        else {
            String base = str(params, "dir", System.getenv("TMPDIR") != null ? System.getenv("TMPDIR") : System.getProperty("java.io.tmpdir"));
            Files.createDirectories(Path.of(base));
            p = Files.createTempDirectory(Path.of(base), "bk-lucene-");
            ownsDir = true;
        }
        dir = p;
        fs = new MMapDirectory(dir);
        // NRTCachingDirectory (a Lucene recommendation for near-real-time use): small flushed and merged segments stay in RAM, so a refresh per write
        // does not create a dozen files on disk each time. Segments above maxMergeSizeMB go to the mapped directory.
        d = new NRTCachingDirectory(fs, num(params, "nrt_cache_merge_mb", 4), num(params, "nrt_cache_mb", 64));
        IndexWriterConfig c = new IndexWriterConfig(null);
        c.setCodec(new Lucene104Codec() {
            @Override public KnnVectorsFormat getKnnVectorsFormatForField(String field) { return kvf; }
        });
        c.setRAMBufferSizeMB(ram);
        // "Merge on refresh": by default getReader (our refresh) waits up to 500 ms (IndexWriterConfig.DEFAULT_MAX_FULL_FLUSH_MERGE_WAIT_MILLIS) for merges
        // that the merge policy picks at the full flush. Measured at 100,000 rows: every slow refresh stack was in MergeSpecification.await, so the
        // write latency had a 500 ms ceiling and the stream fell behind; that was with a refresh after every write. 0 means a refresh never waits for a merge
        // (the merge still runs, beside).
        c.setMaxFullFlushMergeWaitMillis((long) num(params, "full_flush_merge_wait_ms", 0));
        c.setOpenMode(loadFrom != null ? IndexWriterConfig.OpenMode.APPEND : IndexWriterConfig.OpenMode.CREATE);
        cms = new CountingScheduler();
        int mt = (int) num(params, "merge_threads", threads);
        cms.setMaxMergesAndThreads(mt + 5, mt);
        if (!bool(params, "io_throttle", false)) cms.disableAutoIOThrottle();
        c.setMergeScheduler(cms);
        TieredMergePolicy tmp = new TieredMergePolicy();
        tmp.setDeletesPctAllowed(num(params, "deletes_pct_allowed", 20));
        c.setMergePolicy(tmp);
        sdp = new SnapshotDeletionPolicy(new KeepOnlyLastCommitDeletionPolicy());
        c.setIndexDeletionPolicy(sdp);
        w = new IndexWriter(d, c);
        sm = new SearcherManager(w, null);
        if (loadFrom != null) {
            built = true;
            try (DirectoryReader r = DirectoryReader.open(w)) {
                for (LeafReaderContext lc : r.leaves()) {
                    org.apache.lucene.index.FieldInfo fi = lc.reader().getFieldInfos().fieldInfo(VEC);
                    if (fi != null && (fi.getVectorDimension() != dim || fi.getVectorSimilarityFunction() != sim)) {
                        w.rollback();
                        throw new IllegalArgumentException("the saved index has dimension " + fi.getVectorDimension() + " and " + fi.getVectorSimilarityFunction() + ", not " + dim + " and " + sim);
                    }
                    NumericDocValues dv = lc.reader().getNumericDocValues(IDV);
                    org.apache.lucene.util.Bits lb = lc.reader().getLiveDocs();
                    if (dv == null) continue;
                    for (int doc = dv.nextDoc(); doc != NumericDocValues.NO_MORE_DOCS; doc = dv.nextDoc()) if (lb == null || lb.get(doc)) live.add(dv.longValue());
                }
            }
        }
    }

    // ---- writes ----

    private float[] vec(ByteBuffer b) throws Bk {
        FloatBuffer fb = b.order(ByteOrder.nativeOrder()).asFloatBuffer();
        float[] v = new float[dim];
        fb.get(v);
        double n2 = 0;
        for (float x : v) {
            if (!Float.isFinite(x)) throw new Bk(-1, "vector has a non-finite component");
            n2 += (double) x * x;
        }
        if (metric == 1 && n2 == 0) throw new Bk(-1, "zero vector under cosine");
        return v;
    }

    private static Document doc(long id, float[] v, VectorSimilarityFunction sim) {
        Document dc = new Document();
        dc.add(new StringField(ID, Long.toString(id), Field.Store.NO));
        dc.add(new NumericDocValuesField(IDV, id));
        dc.add(new KnnFloatVectorField(VEC, v, sim));
        return dc;
    }

    /** Makes the writes so far visible to the next search: a near-real-time reader from the writer (flushes the buffered rows and applies the deletes). */
    void refresh() throws IOException {
        long t0 = System.nanoTime();
        sm.maybeRefreshBlocking();
        long dt = System.nanoTime() - t0;
        refreshes++; refreshNs += dt; if (dt > maxRefreshNs) maxRefreshNs = dt;
        if (dt > 100_000_000L && slowRefreshes.size() < 20) slowRefreshes.add((dt / 1_000_000) + "ms@" + (System.nanoTime() - bornNs) / 1_000_000_000L + "s merging=" + w.getMergingSegments().size());
        dirty = false;
    }

    private void after() throws IOException { if (refreshPerWrite) refresh(); else dirty = true; }

    void beginBuild(long n) throws Bk {
        if (built || live.size() > 0) throw new Bk(-5, "bk_build on a non-empty index");
        built = true;
        buildNs = System.nanoTime();
    }

    void buildChunk(int count, ByteBuffer ids, ByteBuffer vecs) throws Exception {
        ids.order(ByteOrder.nativeOrder());
        vecs.order(ByteOrder.nativeOrder());
        long[] idv = new long[count];
        float[][] vv = new float[count][];
        FloatBuffer fb = vecs.asFloatBuffer();
        for (int i = 0; i < count; i++) {
            idv[i] = ids.getLong(i * 8);
            float[] v = new float[dim];
            fb.get(v);
            double n2 = 0;
            for (float x : v) { if (!Float.isFinite(x)) throw new Bk(-1, "vector has a non-finite component"); n2 += (double) x * x; }
            if (metric == 1 && n2 == 0) throw new Bk(-1, "zero vector under cosine");
            vv[i] = v;
        }
        for (int i = 0; i < count; i++) if (idv[i] < 0 || live.contains(idv[i])) throw new Bk(idv[i] < 0 ? -1 : -3, "bad or duplicate id " + idv[i]);
        for (int i = 0; i < count; i++) if (!live.add(idv[i])) throw new Bk(-3, "duplicate id " + idv[i] + " in the build"); // also catches repeats inside the chunk
        pendingIds.add(idv);
        pendingVecs.add(vv);
        if (pendingIds.size() >= 64) flushBuild();
    }

    private final java.util.ArrayList<long[]> pendingIds = new java.util.ArrayList<>();
    private final java.util.ArrayList<float[][]> pendingVecs = new java.util.ArrayList<>();
    private ExecutorService pool;
    private final java.util.ArrayList<Future<?>> futures = new java.util.ArrayList<>();

    /** Hands the buffered chunks to the build threads: each one adds its rows to the same IndexWriter, which builds one graph per thread buffer. */
    private void flushBuild() throws Exception {
        if (pool == null) pool = Executors.newFixedThreadPool(buildThreads, r -> { Thread t = new Thread(r, "bk-lucene-build"); t.setDaemon(true); return t; });
        final List<long[]> ids = new java.util.ArrayList<>(pendingIds);
        final List<float[][]> vecs = new java.util.ArrayList<>(pendingVecs);
        pendingIds.clear(); pendingVecs.clear();
        futures.add(pool.submit(() -> {
            for (int c = 0; c < ids.size(); c++) {
                long[] a = ids.get(c);
                float[][] vv = vecs.get(c);
                for (int i = 0; i < a.length; i++) w.addDocument(doc(a[i], vv[i], sim));
            }
            return null;
        }));
        // bound the rows held outside the writer: wait when many chunks are queued
        while (futures.size() > buildThreads * 2) futures.remove(0).get();
    }

    void endBuild() throws Exception {
        if (!pendingIds.isEmpty()) flushBuild();
        for (Future<?> f : futures) f.get();
        futures.clear();
        if (pool != null) { pool.shutdown(); pool = null; }
        w.flush();
        if (buildMerge == 2) w.forceMerge(1);
        else if (buildMerge == 1) { w.maybeMerge(); cms.sync(); }
        refresh();
        buildNs = System.nanoTime() - buildNs;
    }

    void add(long id, ByteBuffer b) throws Exception {
        float[] v = vec(b);
        if (live.contains(id)) throw new Bk(-3, "id " + id + " is live");
        w.addDocument(doc(id, v, sim));
        live.add(id);
        adds++;
        after();
    }

    void update(long id, ByteBuffer b) throws Exception {
        float[] v = vec(b);
        if (!live.contains(id)) throw new Bk(-2, "id " + id + " is not live");
        w.updateDocument(new Term(ID, Long.toString(id)), doc(id, v, sim));
        updates++;
        after();
    }

    void remove(long id) throws Exception {
        if (!live.contains(id)) throw new Bk(-2, "id " + id + " is not live");
        w.deleteDocuments(new Term(ID, Long.toString(id)));
        live.remove(id);
        removes++;
        after();
    }

    // ---- search ----

    int search(ByteBuffer q, int k, double effort, ByteBuffer outIds, ByteBuffer outDist) throws Exception {
        float[] qv = vec(q);
        if (effort <= 0) throw new Bk(-1, "effort <= 0: this adapter has no default effort");
        if (dirty) refresh();
        int ef = (int) Math.min(Math.max(Math.ceil(effort), k), 1 << 20);
        outIds.order(ByteOrder.nativeOrder());
        outDist.order(ByteOrder.nativeOrder());
        IndexSearcher s = sm.acquire();
        try {
            if (s.getIndexReader().numDocs() == 0) return 0; // the rescorer fails on an index without rows
            Query query = new KnnFloatVectorQuery(VEC, qv, ef);
            if (rescore) query = RescoreTopNQuery.createFullPrecisionRescorerQuery(query, qv, VEC, ef);
            TopDocs td = s.search(query, k);
            List<LeafReaderContext> leaves = s.getIndexReader().leaves();
            int n = 0;
            for (ScoreDoc sd : td.scoreDocs) {
                LeafReaderContext lc = leaves.get(org.apache.lucene.index.ReaderUtil.subIndex(sd.doc, leaves));
                NumericDocValues dv = lc.reader().getNumericDocValues(IDV);
                if (dv == null || !dv.advanceExact(sd.doc - lc.docBase)) continue;
                double sc = sd.score;
                float dist = metric == 0 ? (float) Math.max(0.0, 1.0 / sc - 1.0) : (float) Math.max(0.0, 2.0 - 2.0 * sc);
                outIds.putLong(n * 8, dv.longValue());
                outDist.putFloat(n * 4, dist);
                n++;
            }
            searches++;
            return n;
        } finally { sm.release(s); }
    }

    // ---- maintenance, stats, save, close ----

    /**
     * Merging is Lucene's own: the ConcurrentMergeScheduler runs each merge on its merge threads, started by the IndexWriter after every flush, and
     * the IndexWriter is thread safe (its javadoc: "multiple threads can call any of its methods, concurrently"). So bk_maintain may run on a second
     * thread: it asks the merge policy for merges (maybeMerge, cheap, returns when the merges are scheduled) and reports whether merges are pending or
     * running. It never waits for a merge, so a search is never blocked by it.
     */
    int maintain() throws Exception {
        long before = cms.started.get();
        w.maybeMerge();
        // did_work is 1 only when this call started a merge: merges that are still running are not "work found", and a 1 for them would make the driver
        // call again at once, in a loop that fights the writer for its monitor
        return cms.started.get() != before ? 1 : 0;
    }

    String stats() throws Exception {
        if (dirty) refresh();
        Runtime rt = Runtime.getRuntime();
        long gcMs = 0, gcN = 0;
        for (GarbageCollectorMXBean g : ManagementFactory.getGarbageCollectorMXBeans()) { gcMs += Math.max(0, g.getCollectionTime()); gcN += Math.max(0, g.getCollectionCount()); }
        long disk = 0;
        for (String f : fs.listAll()) { try { disk += fs.fileLength(f); } catch (IOException ignored) { } }
        IndexSearcher s = sm.acquire();
        int segs, maxDoc, numDocs;
        try { segs = s.getIndexReader().leaves().size(); maxDoc = s.getIndexReader().maxDoc(); numDocs = s.getIndexReader().numDocs(); } finally { sm.release(s); }
        StringBuilder b = new StringBuilder("{");
        b.append("\"library\":\"lucene ").append(org.apache.lucene.util.Version.LATEST).append("\",\"codec\":\"Lucene104Codec\",\"format\":\"").append(format)
         .append("\",\"encoding\":\"").append(format.equals("sq") ? encoding : "FLOAT32").append("\",\"M\":").append(m).append(",\"beam_width\":").append(beam)
         .append(",\"rescore\":").append(rescore).append(",\"refresh\":\"").append(refreshPerWrite ? "write" : "search").append('"');
        b.append(",\"heap_used_mb\":").append((rt.totalMemory() - rt.freeMemory()) >> 20).append(",\"heap_max_mb\":").append(rt.maxMemory() >> 20)
         .append(",\"heap_committed_mb\":").append(rt.totalMemory() >> 20).append(",\"gc_time_ms\":").append(gcMs).append(",\"gc_count\":").append(gcN);
        b.append(",\"jvm\":\"").append(System.getProperty("java.vendor.version", System.getProperty("java.version"))).append("\",\"jvm_args\":\"")
         .append(String.join(" ", ManagementFactory.getRuntimeMXBean().getInputArguments()).replace("\"", "'")).append("\",\"vector_provider\":\"").append(provider()).append('"');
        b.append(",\"segments\":").append(segs).append(",\"max_doc\":").append(maxDoc).append(",\"num_docs\":").append(numDocs).append(",\"live_ids\":").append(live.size())
         .append(",\"bytes_on_disk\":").append(disk).append(",\"bytes_held\":").append(rt.totalMemory() - rt.freeMemory());
        b.append(",\"merge_threads\":").append(cms.getMaxThreadCount()).append(",\"merges\":").append(cms.merges.get()).append(",\"merge_ms\":").append(cms.mergeNs.get() / 1_000_000)
         .append(",\"merge_max_ms\":").append(cms.maxMergeNs.get() / 1_000_000).append(",\"merged_docs\":").append(cms.mergedDocs.get());
        b.append(",\"refreshes\":").append(refreshes).append(",\"refresh_ms\":").append(refreshNs / 1_000_000).append(",\"refresh_max_ms\":").append(maxRefreshNs / 1_000_000)
         .append(",\"warmup_ms\":").append(BkLucene.warmupMs).append(",\"slow_refreshes\":\"").append(String.join(" ", slowRefreshes)).append("\",\"build_s\":").append(buildNs / 1e9).append(",\"adds\":").append(adds).append(",\"updates\":").append(updates).append(",\"removes\":").append(removes)
         .append(",\"searches\":").append(searches).append(",\"build_threads\":").append(buildThreads).append(",\"search_threads\":1,\"dir\":\"").append(dir.toString().replace("\\", "\\\\").replace("\"", "'")).append("\"}");
        return b.toString();
    }

    private static String provider() {
        try {
            Class<?> c = Class.forName("org.apache.lucene.internal.vectorization.VectorizationProvider");
            Object p = c.getMethod("getInstance").invoke(null);
            return p.getClass().getSimpleName();
        } catch (Throwable t) { return "unknown (" + t.getClass().getSimpleName() + ")"; }
    }

    void save(String path) throws Exception {
        Path dst = Path.of(path);
        if (Files.exists(dst)) throw new Bk(-6, "path exists: " + path);
        w.commit();
        IndexCommit ic = sdp.snapshot();
        try {
            Files.createDirectories(dst);
            for (String f : ic.getFileNames()) Files.copy(dir.resolve(f), dst.resolve(f));
        } finally { sdp.release(ic); w.deleteUnusedFiles(); }
    }

    void close() {
        try { if (pool != null) pool.shutdownNow(); } catch (Throwable ignored) { }
        try { sm.close(); } catch (Throwable ignored) { }
        try { w.rollback(); } catch (Throwable ignored) { }
        try { d.close(); } catch (Throwable ignored) { }
        if (ownsDir) {
            try (var st = Files.walk(dir)) { st.sorted(java.util.Comparator.reverseOrder()).forEach(p -> p.toFile().delete()); } catch (Throwable ignored) { }
        }
    }
}
