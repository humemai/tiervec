package com.humemai.vec.harness;

import com.humemai.vec.Hit;
import com.humemai.vec.Metric;
import com.humemai.vec.VecIndex;
import io.github.jbellis.jvector.disk.ReaderSupplierFactory;
import io.github.jbellis.jvector.disk.SimpleWriter;
import io.github.jbellis.jvector.graph.*;
import io.github.jbellis.jvector.graph.disk.*;
import io.github.jbellis.jvector.graph.disk.feature.*;
import io.github.jbellis.jvector.graph.similarity.*;
import io.github.jbellis.jvector.quantization.*;
import io.github.jbellis.jvector.util.Bits;
import io.github.jbellis.jvector.vector.VectorSimilarityFunction;
import io.github.jbellis.jvector.vector.VectorizationProvider;
import io.github.jbellis.jvector.vector.types.VectorFloat;
import io.github.jbellis.jvector.vector.types.VectorTypeSupport;

import java.io.IOException;
import java.io.UncheckedIOException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.Paths;
import java.util.*;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.ForkJoinPool;
import java.util.concurrent.atomic.AtomicInteger;
import java.util.function.IntFunction;
import java.util.function.LongPredicate;
import java.util.stream.IntStream;

/**
 * Baseline adapter over jvector 4.0.2, shaped like the ArcadeDB engine (engine source a3a5d12457):
 * graph build parameters as LSMVectorIndexMetadata defaults and the GraphIndexBuilder call in LSMVectorIndex.buildGraphFromScratchExclusively:
 * M (maxConnections) 32, beamWidth 100, neighborOverflowFactor 1.2, alphaDiversityRelaxation 1.2, addHierarchy false, concurrent updates true, one ForkJoinPool
 * (width = cores - 1 as computeGraphBuildParallelism) for SIMD and parallel work; graph file written with InlineVectors(0) (topology only) and reopened for search.
 * Search beam default as searchBeam(): max(k,100) below 10000 vectors, else max(2k,100); efSearch overrides.
 *
 * LIFECYCLE (the engine's own behaviour, deliberately not improved): adds are batched and enter the graph only at build() (a full rebuild);
 * there is no incremental graph insert and no graph delete. After the first build, add() goes to an exact-scanned delta map merged into every search
 * (as the engine's delta list), delete() is a tombstone filtered from the walk and the delta; build() again folds delta and tombstones into a fresh graph.
 * build() holds the writer lock for its whole duration (writers wait, searches keep using the old graph until the swap).
 * Arms: fp32 (graph and walk on exact fp32 = ArcadeDB NONE), pq (PQ build and walk, rerank fp32), bq (exact build, BinaryQuantization walk, rerank fp32). jvector 4.0.2 has no
 * INT8 scalar quantizer (no class in the jar), so there is no INT8 arm here. pq and bq always re-rank (rerankFactor >= 1); the final scores are exact fp32 in the VecIndex convention.
 * rerankMode=k (default since the 2026-11-07 fairness fix): rerankK = k * rerankFactor; rerankMode=legacy: rerankK = max(k * rerankFactor, beam), the first digest's behaviour.
 */
public final class JvectorIndex implements VecIndex {
    static final VectorTypeSupport VTS = VectorizationProvider.getInstance().getVectorTypeSupport();
    private static final AtomicInteger SEQ = new AtomicInteger();

    // ---- parameters (constructor params; efSearch and rerankFactor also settable between runs)
    private final int dim;
    private final Metric metric;
    private final VectorSimilarityFunction vsf;
    private final String arm;
    private final int pqSub, maxConn, beamWidth, threads;
    private final float overflow, alpha;
    private final boolean onDisk;
    private final Path workDir;
    private volatile int efSearch = 0;
    private volatile int rerankFactor = 1;
    private final String rerankMode;

    // ---- state
    private final Object lock = new Object();
    private final LinkedHashMap<Long, float[]> pending = new LinkedHashMap<>();
    private final ConcurrentHashMap<Long, float[]> delta = new ConcurrentHashMap<>();
    private final Set<Long> tombstones = ConcurrentHashMap.newKeySet();
    private volatile State st;
    private volatile double lastBuildSeconds;

    /** one built graph, immutable */
    private static final class State {
        long[] ids; float[][] raw; List<VectorFloat<?>> vv; HashMap<Long, Integer> ord;
        ImmutableGraphIndex graph; GraphIndexBuilder builder; Path file;
        MutablePQVectors pqv; BQVectors bqv; long graphBytes, codesBytes;
        final ThreadLocal<GraphSearcher> searcher = new ThreadLocal<>();
        int n() { return ids.length; }
    }

    public JvectorIndex(int dim, Metric metric) { this(dim, metric, Map.of()); }

    public JvectorIndex(int dim, Metric metric, Map<String, String> p) {
        this.dim = dim; this.metric = metric;
        this.vsf = metric == Metric.L2 ? VectorSimilarityFunction.EUCLIDEAN : metric == Metric.DOT ? VectorSimilarityFunction.DOT_PRODUCT : VectorSimilarityFunction.COSINE;
        this.arm = p.getOrDefault("arm", "fp32");
        if (!arm.equals("fp32") && !arm.equals("pq") && !arm.equals("bq")) throw new IllegalArgumentException("arm fp32|pq|bq: " + arm);
        this.pqSub = Integer.parseInt(p.getOrDefault("pqSub", String.valueOf(Math.max(1, dim / 4))));
        this.maxConn = Integer.parseInt(p.getOrDefault("M", "32"));
        this.beamWidth = Integer.parseInt(p.getOrDefault("beamWidth", "100"));
        this.overflow = Float.parseFloat(p.getOrDefault("overflow", "1.2"));
        this.alpha = Float.parseFloat(p.getOrDefault("alpha", "1.2"));
        this.threads = Integer.parseInt(p.getOrDefault("threads", String.valueOf(Math.max(1, Runtime.getRuntime().availableProcessors() - 1))));
        this.onDisk = Boolean.parseBoolean(p.getOrDefault("onDisk", "true"));
        this.workDir = Paths.get(p.getOrDefault("workDir", "~/build-scratch/own-vector-20261107/work"));
        this.efSearch = Integer.parseInt(p.getOrDefault("efSearch", "0"));
        this.rerankFactor = Math.max(1, Integer.parseInt(p.getOrDefault("rerankFactor", "1")));
        this.rerankMode = p.getOrDefault("rerankMode", "k");
        if (!rerankMode.equals("k") && !rerankMode.equals("legacy")) throw new IllegalArgumentException("rerankMode k|legacy: " + rerankMode);
    }

    public void setEfSearch(int ef) { this.efSearch = ef; }
    public void setRerankFactor(int r) { this.rerankFactor = Math.max(1, r); }
    public double lastBuildSeconds() { return lastBuildSeconds; }

    /** rerankK of one search. fp32 walks with the beam only. pq and bq in mode k rerank k * rerankFactor candidates (jvector's rerankK is also the width of its approximate-candidate queue, so
     *  rerankFactor now moves the search width and the beam argument is not used for them); mode legacy is the first digest's max(k * rf, beam), identical for every rf with k * rf below the beam. */
    public static int computeRerankK(String arm, String mode, int k, int rf, int beam) {
        if (arm.equals("fp32")) return Math.max(k, beam);
        if (mode.equals("legacy")) return Math.max(k * rf, beam);
        return Math.max(k, k * rf);
    }

    /** the search parameters the next search at k will use, for the result rows */
    public String searchParams(int k) {
        final State s = st;
        final int bm = beam(k, s == null ? 0 : s.n());
        return "mode=" + rerankMode + " rf=" + rerankFactor + " rerankK=" + computeRerankK(arm, rerankMode, k, rerankFactor, bm) + " beam=" + bm;
    }
    public String describe() {
        return "jvector=4.0.2 arm=" + arm + (arm.equals("pq") ? " pqSub=" + pqSub : "") + " M=" + maxConn + " beamWidth=" + beamWidth + " overflow=" + overflow + " alpha=" + alpha
            + " addHierarchy=false threads=" + threads + " onDisk=" + onDisk + " rerankMode=" + rerankMode + " provider=" + VectorizationProvider.getInstance().getClass().getSimpleName();
    }

    @Override public int dim() { return dim; }
    @Override public Metric metric() { return metric; }

    @Override public void add(long id, float[] v) {
        if (v.length != dim) throw new IllegalArgumentException("dim " + v.length + " != " + dim);
        synchronized (lock) {
            final float[] c = v.clone();
            if (st == null) { pending.put(id, c); return; }
            if (st.ord.containsKey(id)) tombstones.add(id); // replaced: the graph copy must not be returned
            delta.put(id, c);
        }
    }

    @Override public boolean delete(long id) {
        synchronized (lock) {
            if (st == null) return pending.remove(id) != null;
            boolean existed = delta.remove(id) != null;
            if (st.ord.containsKey(id) && tombstones.add(id)) existed = true;
            return existed;
        }
    }

    @Override public int size() {
        synchronized (lock) {
            if (st == null) return pending.size();
            int live = st.n() - (int) tombstones.stream().filter(st.ord::containsKey).count();
            return live + delta.size();
        }
    }

    @Override public long bytesHeld() {
        final State s = st;
        long b = (long) pending.size() * (dim * 4L + 64);
        b += delta.size() * (dim * 4L + 64);
        if (s != null) b += (long) s.n() * (dim * 4L + 8 + 48) + s.graphBytes + s.codesBytes;
        return b;
    }

    /** Full rebuild from pending (first call) or from the live graph vectors plus delta (later calls). */
    public void build() {
        synchronized (lock) {
            final State old = st;
            final LinkedHashMap<Long, float[]> all = new LinkedHashMap<>();
            if (old != null) for (int i = 0; i < old.n(); i++) if (!tombstones.contains(old.ids[i])) all.put(old.ids[i], old.raw[i]);
            all.putAll(pending); all.putAll(delta);
            final long t0 = System.nanoTime();
            final State s = construct(all);
            lastBuildSeconds = (System.nanoTime() - t0) / 1e9;
            st = s; pending.clear(); delta.clear(); tombstones.clear();
            if (old != null) release(old);
        }
    }

    private State construct(LinkedHashMap<Long, float[]> all) {
        final int n = all.size();
        final State s = new State();
        s.ids = new long[n]; s.raw = new float[n][]; s.vv = new ArrayList<>(n); s.ord = new HashMap<>(n * 2);
        int i = 0;
        for (final Map.Entry<Long, float[]> e : all.entrySet()) { s.ids[i] = e.getKey(); s.raw[i] = e.getValue(); s.vv.add(VTS.createFloatVector(e.getValue())); s.ord.put(e.getKey(), i); i++; }
        if (n == 0) throw new IllegalStateException("build() on an empty index");
        final RandomAccessVectorValues ravv = new ListRandomAccessVectorValues(s.vv, dim);
        final ForkJoinPool pool = new ForkJoinPool(threads);
        try {
            BuildScoreProvider bsp;
            if (arm.equals("pq")) {
                if (dim % pqSub != 0) throw new IllegalArgumentException("pqSub must divide dim: " + pqSub + " " + dim);
                final int sample = Math.min(n, 128000); final List<VectorFloat<?>> train;
                if (sample >= n) train = s.vv; else { final int[] o = new Random(42).ints(0, n).distinct().limit(sample).toArray(); train = new ArrayList<>(sample); for (final int x : o) train.add(s.vv.get(x)); }
                final ProductQuantization pq = ProductQuantization.compute(new ListRandomAccessVectorValues(train, dim), pqSub, 256, true);
                s.pqv = new MutablePQVectors(pq);
                for (int j = 0; j < n; j++) s.pqv.encodeAndSet(j, s.vv.get(j));
                s.codesBytes = (long) n * pqSub;
                bsp = BuildScoreProvider.pqBuildScoreProvider(vsf, s.pqv);
            } else {
                bsp = BuildScoreProvider.randomAccessScoreProvider(ravv, vsf);
                if (arm.equals("bq")) { s.bqv = (BQVectors) BinaryQuantization.compute(ravv, pool).encodeAll(ravv, pool); s.codesBytes = (long) n * ((dim + 63) / 64) * 8; }
            }
            s.builder = new GraphIndexBuilder(bsp, dim, maxConn, beamWidth, overflow, alpha, false, true, pool, pool);
            final GraphIndexBuilder b = s.builder; final List<VectorFloat<?>> vv = s.vv;
            pool.submit(() -> IntStream.range(0, n).parallel().forEach(j -> b.addGraphNode(j, vv.get(j)))).join();
            pool.submit(b::cleanup).join();
            if (onDisk) {
                Files.createDirectories(workDir);
                s.file = workDir.resolve("jv-" + ProcessHandle.current().pid() + "-" + SEQ.incrementAndGet() + ".vecgraph");
                final ImmutableGraphIndex g = b.getGraph();
                try (SimpleWriter w = new SimpleWriter(s.file)) {
                    final OnDiskSequentialGraphIndexWriter.Builder wb = new OnDiskSequentialGraphIndexWriter.Builder(g, w);
                    final VectorFloat<?> empty = VTS.createFloatVector(0);
                    wb.with(new InlineVectors(0));
                    final Map<FeatureId, IntFunction<Feature.State>> fs = new HashMap<>();
                    fs.put(FeatureId.INLINE_VECTORS, o -> new InlineVectors.State(empty));
                    try (OnDiskSequentialGraphIndexWriter iw = wb.build()) { iw.write(fs); }
                }
                s.graphBytes = Files.size(s.file);
                s.graph = OnDiskGraphIndex.load(ReaderSupplierFactory.open(s.file));
            } else {
                s.graph = b.getGraph();
                s.graphBytes = (long) n * (4L * (maxConn + 1) + 16);
            }
        } catch (IOException e) { throw new UncheckedIOException(e); }
        finally { pool.shutdown(); }
        return s;
    }

    private void release(State s) { try { if (s.file != null) Files.deleteIfExists(s.file); } catch (IOException ignored) { } }

    @Override public void close() { final State s = st; if (s != null) release(s); }

    private int beam(int k, int n) {
        final int ef = efSearch;
        if (ef > 0) return Math.max(k, ef);
        return n < 10_000 ? Math.max(k, 100) : Math.max(k * 2, 100);
    }

    @Override public Hit[] search(float[] q, int k, LongPredicate allow) {
        State s = st;
        if (s == null) { build(); s = st; }
        final TopK top = new TopK(k);
        final VectorFloat<?> qv = VTS.createFloatVector(q);
        final int rf = rerankFactor, bm = beam(k, s.n());
        final int rerankK = computeRerankK(arm, rerankMode, k, rf, bm);
        final State fs = s;
        final boolean anyTomb = !tombstones.isEmpty();
        final Bits mask = (!anyTomb && allow == null) ? Bits.ALL : ord -> { final long id = fs.ids[ord]; return !tombstones.contains(id) && (allow == null || allow.test(id)); };
        final SearchScoreProvider ssp;
        final ScoreFunction.ExactScoreFunction exact = o -> vsf.compare(qv, fs.vv.get(o));
        if (arm.equals("fp32")) ssp = new DefaultSearchScoreProvider(exact);
        else ssp = new DefaultSearchScoreProvider(arm.equals("pq") ? fs.pqv.precomputedScoreFunctionFor(qv, vsf) : fs.bqv.precomputedScoreFunctionFor(qv, vsf), exact);
        GraphSearcher gs = s.searcher.get();
        if (gs == null) { gs = new GraphSearcher(s.graph); s.searcher.set(gs); }
        final SearchResult r = gs.search(ssp, k, rerankK, 0.0f, 0.0f, mask);
        for (final SearchResult.NodeScore ns : r.getNodes()) top.offer(s.ids[ns.node], Vec.score(metric, q, s.raw[ns.node]));
        if (!delta.isEmpty()) for (final Map.Entry<Long, float[]> e : delta.entrySet()) { if (allow == null || allow.test(e.getKey())) top.offer(e.getKey(), Vec.score(metric, q, e.getValue())); }
        return top.drain();
    }
}
