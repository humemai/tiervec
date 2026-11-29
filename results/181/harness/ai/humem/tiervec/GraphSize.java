package ai.humem.tiervec;

import java.lang.reflect.Field;
import java.util.Locale;

/**
 * Write and search of a live graph at one size (study chunk181, tiervec#181, PREREG.md). One JVM generates the vectors, builds one warm-up
 * graph of p.warm_rows rows, then builds p.builds graphs of p.rows rows with one thread (cosine, default parameters), each from an empty graph,
 * with a collection before each, and then searches the last one.
 *
 * <p>The write value is the time of the add loops of the timed builds divided by the rows added (collections inside the loops count). The search
 * value is the p50 of the timed searches (Common.search). The chunk length in the STATE line is read from the graph object, so it is the one
 * the JVM runs with and not a constant that a compiler copied.
 */
public final class GraphSize {
    private static long tailNs;

    public static void main(String[] args) throws Exception {
        int rows = Integer.getInteger("p.rows", 10_000), warmRows = Integer.getInteger("p.warm_rows", 10_000), builds = Integer.getInteger("p.builds", 2);
        int nq = Integer.getInteger("p.queries", 1000), warm = Integer.getInteger("p.warm_passes", 10), passes = Integer.getInteger("p.timed_passes", 10);
        int dim = Integer.getInteger("p.dim", 768), k = 10, ef = GraphIndex.Params.defaults().efSearch();

        System.out.println(Common.ident(GraphIndex.Chunk.class));
        System.out.println("PARAMS rows=" + rows + " warm_rows=" + warmRows + " builds=" + builds + " queries=" + nq + " warm_passes=" + warm
            + " timed_passes=" + passes + " k=" + k + " ef=" + ef + " dim=" + dim);

        Common.Gen g = new Common.Gen(dim, 23, 100);
        float[][] d = new float[Math.max(rows, warmRows)][];
        for (int i = 0; i < d.length; i++) d[i] = g.vec(i);

        GraphIndex idx = new GraphIndex(dim, Metric.COSINE);
        build(idx, d, warmRows);
        long total = 0, tail = 0, collections = 0, collectionMs = 0;
        for (int b = 0; b < builds; b++) {
            idx = null; // the graph before goes, so that the collection below starts every timed build from the same heap
            System.gc();
            GraphIndex x = new GraphIndex(dim, Metric.COSINE);
            long c0 = Common.gcCount(), m0 = Common.gcMillis();
            total += build(x, d, rows);
            collections += Common.gcCount() - c0;
            collectionMs += Common.gcMillis() - m0;
            tail += tailNs;
            idx = x;
        }
        System.out.println("STATE rows=" + rows + " size=" + idx.size() + " chunk=" + chunkLength(idx) + " tombstones=" + idx.tombstoneCount());
        System.out.println(String.format(Locale.ROOT, "INFO bytes_per_row=%.1f", (double) idx.bytesHeld() / rows));
        if (!Common.CHECK) {
            System.out.println(String.format(Locale.ROOT, "VALUE name=write_ns_per_row v=%.1f", (double) total / ((long) builds * rows)));
            System.out.println(String.format(Locale.ROOT, "INFO write_last_tenth_ns_per_row=%.1f build_gc_collections=%d build_gc_ms=%d",
                (double) tail / ((long) builds * (rows / 10)), collections, collectionMs));
        }

        float[][] qs = new float[nq][];
        for (int i = 0; i < nq; i++) qs[i] = g.vec(Common.QUERY_BASE + i);
        System.gc();
        GraphIndex built = idx;
        long sink = Common.search(q -> built.search(q, k, null, ef), qs, warm, passes);
        System.out.println("SINK " + sink);
        System.out.println("END ok");
    }

    /** adds rows 0 to n-1 into an empty graph; returns the nanoseconds of the whole loop and leaves those of the last tenth in tailNs */
    private static long build(GraphIndex idx, float[][] d, int n) {
        int cut = n - n / 10;
        long t0 = System.nanoTime();
        for (int i = 0; i < cut; i++) idx.add(i, d[i]);
        long t1 = System.nanoTime();
        for (int i = cut; i < n; i++) idx.add(i, d[i]);
        long t2 = System.nanoTime();
        tailNs = t2 - t1;
        if (idx.size() != n) throw new IllegalStateException("the graph holds " + idx.size() + " rows, not " + n);
        return t2 - t0;
    }

    /** the slots of the first chunk, from the object */
    private static int chunkLength(GraphIndex idx) throws Exception {
        Field chunks = GraphIndex.class.getDeclaredField("chunks");
        chunks.setAccessible(true);
        Object first = ((Object[]) chunks.get(idx))[0];
        Field ids = first.getClass().getDeclaredField("ids");
        ids.setAccessible(true);
        return ((long[]) ids.get(first)).length;
    }
}
