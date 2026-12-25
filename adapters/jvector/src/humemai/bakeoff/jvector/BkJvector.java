/*
 * JVector 4.1.0-rc.2 behind the C interface of include/bakeoff.h (humemai/tiervec#752), through adapters/jvm-bridge. The choices are written in
 * research/752-core-bakeoff/README.md ("The JVector adapter"); in short: the in-memory graph (GraphIndexBuilder) walking the float32 vectors, PQ codes
 * or ASH codes with a float32 rerank, chosen by params; delete by markNodeDeleted, removed by cleanup() on the maintenance thread, which writes wait
 * for and searches do not; an update is a new ordinal and a delete; fixed heap in the bridge and JIT warm-up here.
 */
package humemai.bakeoff.jvector;

import java.nio.ByteBuffer;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.atomic.AtomicLong;

/** The shim: one static method per bk_* call (the contract of adapters/jvm-bridge/bridge.c). Every method returns BK_OK, a negative BK_E_*, or a count. */
public final class BkJvector {
    private static final ConcurrentHashMap<Long, JvectorIndex> TABLE = new ConcurrentHashMap<>();
    private static final AtomicLong NEXT = new AtomicLong(1);

    private BkJvector() { }

    private static int fail(JvectorIndex ix, Throwable t) {
        if (t instanceof JvectorIndex.Bk b) { ix.err = b.getMessage(); return b.code; }
        if (t instanceof IllegalArgumentException) { ix.err = String.valueOf(t.getMessage()); return -1; }
        ix.err = t.toString();
        return -8;
    }

    public static String lastError(long h) { JvectorIndex ix = TABLE.get(h); return ix == null ? "" : ix.err; }

    private static int make(String path, int dim, int metric, String params, int threads, long[] out, String[] err) {
        try {
            if (dim <= 0 || (metric != 0 && metric != 1)) { err[0] = "bad dim or metric"; return -1; }
            // read once by JVector's PhysicalCoreExecutor, for the pool it uses where no pool is passed
            if (System.getProperty("jvector.physical_core_count") == null) System.setProperty("jvector.physical_core_count", Integer.toString(threads));
            warmUp(dim, metric, params, threads);
            JvectorIndex ix = new JvectorIndex(dim, metric, params, threads);
            if (path != null) {
                try { ix.load(path); } catch (Throwable t) { ix.close(); throw t; }
            }
            long h = NEXT.getAndIncrement();
            TABLE.put(h, ix);
            out[0] = h;
            return 0;
        } catch (JvectorIndex.Bk e) { err[0] = e.getMessage(); return e.code;
        } catch (IllegalArgumentException e) { err[0] = String.valueOf(e.getMessage()); return -1;
        } catch (java.io.IOException e) { err[0] = e.toString(); return -6;
        } catch (Throwable t) { err[0] = t.toString(); return path == null ? -8 : -6; }
    }

    private static final java.util.Set<String> WARMED = ConcurrentHashMap.newKeySet();
    static volatile long warmupMs;
    static volatile String warmupError = "";

    /**
     * JIT warm-up, once per JVM and per (dimension, metric, params), as in the Lucene adapter: the driver warms only the search path, so without it the
     * first seconds of the stream would measure the JIT compiler on the write path. A throwaway index on random vectors is built, written to, cleaned up
     * and searched. It runs inside bk_open of the first handle, before the load.
     */
    private static void warmUp(int dim, int metric, String params, int threads) {
        java.util.Map<String, Object> p = Json.parseObject(params);
        if (!JvectorIndex.bool(p, "warmup", true)) return;
        if (!WARMED.add(dim + "/" + metric + "/" + params)) return;
        long t0 = System.nanoTime();
        try {
            JvectorIndex ix = new JvectorIndex(dim, metric, params, threads);
            try {
                java.util.Random r = new java.util.Random(7);
                ByteBuffer q = ByteBuffer.allocateDirect(dim * 4).order(java.nio.ByteOrder.nativeOrder());
                ByteBuffer oi = ByteBuffer.allocateDirect(10 * 8), od = ByteBuffer.allocateDirect(10 * 4);
                int rows = 1000;
                ByteBuffer ids = ByteBuffer.allocateDirect(rows * 8).order(java.nio.ByteOrder.nativeOrder());
                ByteBuffer vecs = ByteBuffer.allocateDirect(rows * dim * 4).order(java.nio.ByteOrder.nativeOrder());
                for (int i = 0; i < rows; i++) ids.putLong(i * 8, i);
                for (int i = 0; i < rows * dim; i++) vecs.putFloat(i * 4, (float) r.nextGaussian());
                ix.beginBuild(rows);
                ix.buildChunk(rows, ids, vecs);
                ix.endBuild();
                long next = rows;
                for (int i = 0; i < (int) JvectorIndex.num(p, "warmup_ops", 2000); i++) {
                    for (int j = 0; j < dim; j++) q.putFloat(j * 4, (float) r.nextGaussian());
                    int op = r.nextInt(10);
                    try {
                        if (op < 5) ix.add(next++, q);
                        else if (op < 7) ix.remove(r.nextInt((int) next));
                        else ix.search(q, 10, 48, oi, od);
                    } catch (JvectorIndex.Bk e) { /* an id that was removed already */ }
                    if (i % 500 == 499) ix.cleanup();
                }
            } finally { ix.close(); }
        } catch (Throwable t) { warmupError = t.toString().replace('"', '\'').replace('\\', '/'); }
        warmupMs += (System.nanoTime() - t0) / 1_000_000;
    }

    public static int open(int dim, int metric, String params, int threads, long[] out, String[] err) { return make(null, dim, metric, params, threads, out, err); }
    public static int load(String path, int dim, int metric, String params, int threads, long[] out, String[] err) { return make(path, dim, metric, params, threads, out, err); }

    private interface Call { int run(JvectorIndex ix) throws Exception; }

    private static int on(long h, Call c) {
        JvectorIndex ix = TABLE.get(h);
        if (ix == null) return -5;
        try { return c.run(ix); } catch (Throwable t) { return fail(ix, t); }
    }

    public static int buildBegin(long h, long n) { return on(h, ix -> { ix.beginBuild(n); return 0; }); }
    public static int buildChunk(long h, int count, ByteBuffer ids, ByteBuffer vecs) { return on(h, ix -> { ix.buildChunk(count, ids, vecs); return 0; }); }
    public static int buildEnd(long h) { return on(h, ix -> { ix.endBuild(); return 0; }); }
    public static int add(long h, long id, ByteBuffer v) { return on(h, ix -> { ix.add(id, v); return 0; }); }
    /** JVector has no update: an ordinal is added once. The driver then removes and adds. */
    public static int update(long h, long id, ByteBuffer v) { return on(h, ix -> { throw new JvectorIndex.Bk(-4, "JVector has no update: remove and add"); }); }
    public static int remove(long h, long id) { return on(h, ix -> { ix.remove(id); return 0; }); }
    public static int search(long h, ByteBuffer q, int k, double effort, ByteBuffer ids, ByteBuffer dist) { return on(h, ix -> ix.search(q, k, effort, ids, dist)); }
    public static int maintain(long h, long budgetUs) { return on(h, JvectorIndex::maintain); }
    public static int save(long h, String path) { return on(h, ix -> { ix.save(path); return 0; }); }

    public static String stats(long h) {
        JvectorIndex ix = TABLE.get(h);
        try { return ix == null ? "{}" : ix.stats(); } catch (Throwable t) { return "{\"stats_error\":\"" + t.toString().replace('"', '\'').replace('\\', '/') + "\"}"; }
    }

    public static int close(long h) {
        JvectorIndex ix = TABLE.remove(h);
        if (ix != null) ix.close();
        return 0;
    }
}
