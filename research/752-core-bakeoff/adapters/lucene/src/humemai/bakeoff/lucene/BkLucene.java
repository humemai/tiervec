/*
 * Lucene 10.6.1 behind the C interface of include/bakeoff.h (humemai/tiervec#752), through adapters/jvm-bridge. The choices are written in
 * research/752-core-bakeoff/README.md ("The Lucene adapter"); in short: HNSW float32 (Lucene99HnswVectorsFormat) or the scalar quantized format
 * (Lucene104HnswScalarQuantizedVectorsFormat, 8/4/2/1 bit, float32 rescore) chosen by params; delete and update by the id term; a near-real-time
 * refresh after every write (a write is visible when the call returns); merges by Lucene's own ConcurrentMergeScheduler, with bk_maintain asking
 * for merges on the second thread; fixed heap and JIT warm-up in the bridge and shim.
 */
package humemai.bakeoff.lucene;

import java.nio.ByteBuffer;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.atomic.AtomicLong;

/** The shim: one static method per bk_* call (the contract of adapters/jvm-bridge/bridge.c). Every method returns BK_OK, a negative BK_E_*, or a count. */
public final class BkLucene {
    private static final ConcurrentHashMap<Long, LuceneIndex> TABLE = new ConcurrentHashMap<>();
    private static final AtomicLong NEXT = new AtomicLong(1);

    private BkLucene() { }

    private static int fail(LuceneIndex ix, Throwable t) {
        if (t instanceof LuceneIndex.Bk b) { if (ix != null) ix.err = b.getMessage(); return b.code; }
        if (t instanceof IllegalArgumentException) { if (ix != null) ix.err = t.getMessage(); return -1; }
        if (ix != null) ix.err = t.toString();
        return -8;
    }

    public static String lastError(long h) { LuceneIndex ix = TABLE.get(h); return ix == null ? "" : ix.err; }

    private static int make(String path, int dim, int metric, String params, int threads, long[] out, String[] err) {
        try {
            if (dim <= 0 || (metric != 0 && metric != 1)) { err[0] = "bad dim or metric"; return -1; }
            warmUp(dim, metric, params, threads);
            LuceneIndex ix = new LuceneIndex(dim, metric, params, threads, path);
            long h = NEXT.getAndIncrement();
            TABLE.put(h, ix);
            out[0] = h;
            return 0;
        } catch (IllegalArgumentException e) { err[0] = e.getMessage(); return -1;
        } catch (java.nio.file.NoSuchFileException | org.apache.lucene.index.IndexNotFoundException | org.apache.lucene.index.CorruptIndexException e) { err[0] = e.toString(); return -6;
        } catch (java.io.IOException e) { err[0] = e.toString(); return -6;
        } catch (Throwable t) { err[0] = t.toString(); return -8; }
    }

    private static final java.util.Set<String> WARMED = java.util.concurrent.ConcurrentHashMap.newKeySet();

    /**
     * JIT warm-up, once per JVM and per (dimension, metric, params): a JVM runs cold code at a fraction of its speed, and the driver warms only the search
     * path (its effort sweep), not the write path, so the first seconds of the stream would measure the JIT compiler. This builds a throwaway index of
     * the same format in a temporary directory and runs writes with a refresh each, updates, deletes, merges and searches on random vectors; it is
     * deleted after. It runs inside bk_open of the first handle (before the load), and is reported in the stats as warmup_ms.
     */
    private static void warmUp(int dim, int metric, String params, int threads) {
        java.util.Map<String, Object> p = Json.parseObject(params);
        if (!LuceneIndex.bool(p, "warmup", true)) return;
        if (!WARMED.add(dim + "/" + metric + "/" + params)) return;
        long t0 = System.nanoTime();
        try {
            LuceneIndex ix = new LuceneIndex(dim, metric, params, threads, null);
            try {
                java.util.Random r = new java.util.Random(7);
                ByteBuffer q = ByteBuffer.allocateDirect(dim * 4).order(java.nio.ByteOrder.nativeOrder());
                ByteBuffer oi = ByteBuffer.allocateDirect(10 * 8), od = ByteBuffer.allocateDirect(10 * 4);
                long next = 0;
                for (int i = 0; i < (int) LuceneIndex.num(p, "warmup_ops", 2000); i++) {
                    for (int j = 0; j < dim; j++) q.putFloat(j * 4, (float) r.nextGaussian());
                    int op = i < 500 ? 0 : r.nextInt(10);
                    try {
                        if (op < 5) ix.add(next++, q);
                        else if (op < 8) ix.update(r.nextInt((int) next), q);
                        else if (op < 9) ix.remove(r.nextInt((int) next));
                        else ix.search(q, 10, 48, oi, od);
                    } catch (LuceneIndex.Bk e) { /* an id that was removed already */ }
                    if (i % 5 == 0) ix.maintain();
                    if (i % 4 == 0) ix.search(q, 10, 48, oi, od);
                }
            } finally { ix.close(); }
        } catch (Throwable t) { /* a failed warm-up only means a colder start */ }
        warmupMs += (System.nanoTime() - t0) / 1_000_000;
    }
    static volatile long warmupMs;

    public static int open(int dim, int metric, String params, int threads, long[] out, String[] err) { return make(null, dim, metric, params, threads, out, err); }
    public static int load(String path, int dim, int metric, String params, int threads, long[] out, String[] err) { return make(path, dim, metric, params, threads, out, err); }

    private interface Call { int run(LuceneIndex ix) throws Exception; }

    private static int on(long h, Call c) {
        LuceneIndex ix = TABLE.get(h);
        if (ix == null) return -5;
        try { return c.run(ix); } catch (Throwable t) { return fail(ix, t); }
    }

    public static int buildBegin(long h, long n) { return on(h, ix -> { ix.beginBuild(n); return 0; }); }
    public static int buildChunk(long h, int count, ByteBuffer ids, ByteBuffer vecs) { return on(h, ix -> { ix.buildChunk(count, ids, vecs); return 0; }); }
    public static int buildEnd(long h) { return on(h, ix -> { ix.endBuild(); return 0; }); }
    public static int add(long h, long id, ByteBuffer v) { return on(h, ix -> { ix.add(id, v); return 0; }); }
    public static int update(long h, long id, ByteBuffer v) { return on(h, ix -> { ix.update(id, v); return 0; }); }
    public static int remove(long h, long id) { return on(h, ix -> { ix.remove(id); return 0; }); }
    public static int search(long h, ByteBuffer q, int k, double effort, ByteBuffer ids, ByteBuffer dist) { return on(h, ix -> ix.search(q, k, effort, ids, dist)); }
    public static int maintain(long h, long budgetUs) { return on(h, LuceneIndex::maintain); }
    public static int save(long h, String path) { return on(h, ix -> { ix.save(path); return 0; }); }

    public static String stats(long h) {
        LuceneIndex ix = TABLE.get(h);
        try { return ix == null ? "{}" : ix.stats(); } catch (Throwable t) { return "{\"stats_error\":\"" + t.toString().replace('"', '\'') + "\"}"; }
    }

    public static int close(long h) {
        LuceneIndex ix = TABLE.remove(h);
        if (ix != null) ix.close();
        return 0;
    }
}
