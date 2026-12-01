package ai.humem.tiervec;

import java.util.Arrays;
import java.util.Locale;

/**
 * Single-thread search of the study vkern169 (tiervec#169, PREREG.md): one JVM builds a graph of s.n clustered vectors of dimension 128 (cosine, the
 * default parameters) with one thread, runs s.warm passes over s.nq queries and then s.passes timed passes, all at the default efSearch, k = 10. The value
 * of the run is the p50 of the timed searches in nanoseconds. Recall is checked against an exact scan. The data generator is the one of GraphTest.bench.
 */
public final class SearchP50 {
    public static void main(String[] args) throws Exception {
        int n = Integer.getInteger("s.n", 20_000), nq = Integer.getInteger("s.nq", 1000);
        int warm = Integer.getInteger("s.warm", 10), passes = Integer.getInteger("s.passes", 10);
        int dim = 128, k = 10, ef = GraphIndex.Params.defaults().efSearch();
        System.out.println(KernMicro.ident());
        System.out.println("PARAMS n=" + n + " dim=" + dim + " queries=" + nq + " warm_passes=" + warm + " timed_passes=" + passes + " k=" + k + " ef=" + ef);
        GraphT.Gen g = new GraphT.Gen(dim, 23, 100, 0.4f);
        float[][] d = new float[n][];
        for (int i = 0; i < n; i++) d[i] = g.vec(i);
        GraphIndex idx = new GraphIndex(dim, Metric.COSINE);
        long b0 = System.nanoTime();
        for (int i = 0; i < n; i++) idx.add(i, d[i]);
        double buildS = (System.nanoTime() - b0) / 1e9;
        GraphT.Gen qg = new GraphT.Gen(dim, 23, 100, 0.4f);
        float[][] qs = new float[nq][];
        long[][] truth = new long[nq][];
        for (int i = 0; i < nq; i++) {
            qs[i] = qg.vec(2_000_000L + i);
            truth[i] = GraphT.brute(d, null, qs[i], k, null, Metric.COSINE);
        }
        long sink = 0;
        for (int p = 0; p < warm; p++) {
            for (int i = 0; i < nq; i++) sink += idx.search(qs[i], k, null, ef).length;
        }
        long[] lat = new long[passes * nq];
        Hit[][] got = new Hit[nq][];
        for (int p = 0; p < passes; p++) {
            for (int i = 0; i < nq; i++) {
                long t0 = System.nanoTime();
                Hit[] h = idx.search(qs[i], k, null, ef);
                lat[p * nq + i] = System.nanoTime() - t0;
                got[i] = h;
                sink += h.length;
            }
        }
        double recall = 0, mean = 0;
        for (int i = 0; i < nq; i++) recall += GraphT.recall(got[i], truth[i]);
        recall /= nq;
        for (long t : lat) mean += t;
        mean /= lat.length;
        Arrays.sort(lat);
        System.out.println(String.format(Locale.ROOT, "SEARCH samples=%d p50_ns=%d p99_ns=%d mean_ns=%.1f recall=%.6f build_s=%.3f",
            lat.length, GraphT.pct(lat, 0.5), GraphT.pct(lat, 0.99), mean, recall, buildS));
        System.out.println("SINK " + sink);
        System.out.println("END ok");
    }
}
