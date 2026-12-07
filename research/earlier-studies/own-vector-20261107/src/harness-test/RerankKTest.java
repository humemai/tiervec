package com.humemai.vec.harness;

import com.humemai.vec.Hit;
import com.humemai.vec.Metric;

import java.util.HashSet;
import java.util.Map;
import java.util.Random;
import java.util.Set;

/**
 * RerankKTest (queue line ownvec-rerankk-test, script harness/test-rerankk.sh): the jvector BQ and PQ rerank knob. rerankFactor must change rerankK (rerankMode=k, rerankK = k * rf),
 * and the old behaviour (rerankK = max(k * rf, beam), identical recall for every rf with k * rf below the beam) must stay reproducible with rerankMode=legacy.
 * Pure checks on JvectorIndex.computeRerankK and searchParams, then a small real build (3000 vectors, 64 dims, BQ) comparing the recall of the two modes over a rerankFactor sweep.
 * Prints PASS or FAIL per check and a last line with the counts; exit code 1 on any failure or on fewer checks than expected.
 */
public final class RerankKTest {
    static final int EXPECTED_CHECKS = 25;
    static int checks = 0, failures = 0;

    static void check(String name, boolean ok, String detail) {
        checks++;
        if (ok) System.out.println("PASS " + name);
        else { failures++; System.out.println("FAIL " + name + " " + detail); }
    }

    static float[] rnd(Random r, int dim) {
        final float[] v = new float[dim];
        for (int j = 0; j < dim; j++) v[j] = (float) r.nextGaussian();
        return v;
    }

    static double recall(JvectorIndex idx, float[][] base, float[][] qs, int[][] truth) {
        int hit = 0;
        for (int q = 0; q < qs.length; q++) {
            final Set<Long> got = new HashSet<>();
            for (final Hit h : idx.search(qs[q], 10, null)) got.add(h.id());
            for (int j = 0; j < 10; j++) if (got.contains((long) truth[q][j])) hit++;
        }
        return hit / (10.0 * qs.length);
    }

    static int[][] exact(float[][] base, float[][] qs) {
        final int[][] t = new int[qs.length][10];
        for (int q = 0; q < qs.length; q++) {
            final double[] d = new double[base.length];
            final Integer[] ord = new Integer[base.length];
            for (int i = 0; i < base.length; i++) {
                double s = 0;
                for (int j = 0; j < base[i].length; j++) { final double x = base[i][j] - qs[q][j]; s += x * x; }
                d[i] = s; ord[i] = i;
            }
            java.util.Arrays.sort(ord, (a, b) -> Double.compare(d[a], d[b]));
            for (int j = 0; j < 10; j++) t[q][j] = ord[j];
        }
        return t;
    }

    public static void main(String[] args) throws Exception {
        // pure function
        check("fp32 ignores rf in mode k", JvectorIndex.computeRerankK("fp32", "k", 10, 50, 100) == 100, "");
        check("fp32 ignores rf in mode legacy", JvectorIndex.computeRerankK("fp32", "legacy", 10, 50, 100) == 100, "");
        final int[] rfs = {1, 5, 10, 50, 100};
        final int[] legacy = {100, 100, 100, 500, 1000};
        final int[] kmode = {10, 50, 100, 500, 1000};
        for (int i = 0; i < rfs.length; i++) {
            check("bq legacy rf=" + rfs[i] + " -> " + legacy[i], JvectorIndex.computeRerankK("bq", "legacy", 10, rfs[i], 100) == legacy[i], "got " + JvectorIndex.computeRerankK("bq", "legacy", 10, rfs[i], 100));
            check("bq k rf=" + rfs[i] + " -> " + kmode[i], JvectorIndex.computeRerankK("bq", "k", 10, rfs[i], 100) == kmode[i], "got " + JvectorIndex.computeRerankK("bq", "k", 10, rfs[i], 100));
        }
        check("pq k rf=5 -> 50", JvectorIndex.computeRerankK("pq", "k", 10, 5, 100) == 50, "");
        check("k mode never goes below k", JvectorIndex.computeRerankK("bq", "k", 10, 1, 500) == 10, "");

        // constructor and reporting
        boolean threw = false;
        try { new JvectorIndex(8, Metric.L2, Map.of("arm", "bq", "rerankMode", "nope")); } catch (IllegalArgumentException e) { threw = true; }
        check("unknown rerankMode throws", threw, "");
        final JvectorIndex dflt = new JvectorIndex(8, Metric.L2, Map.of("arm", "bq"));
        check("default rerankMode is k", dflt.searchParams(10).contains("mode=k"), dflt.searchParams(10));
        dflt.setRerankFactor(5);
        check("searchParams reports rerankK=50 and beam=100 in mode k", dflt.searchParams(10).contains("rerankK=50") && dflt.searchParams(10).contains("beam=100"), dflt.searchParams(10));
        final JvectorIndex leg = new JvectorIndex(8, Metric.L2, Map.of("arm", "bq", "rerankMode", "legacy"));
        leg.setRerankFactor(5);
        check("searchParams reports rerankK=100 in mode legacy", leg.searchParams(10).contains("mode=legacy") && leg.searchParams(10).contains("rerankK=100"), leg.searchParams(10));
        check("describe names the mode", dflt.describe().contains("rerankMode=k") && leg.describe().contains("rerankMode=legacy"), dflt.describe());

        // real build: the recall of the two modes over the rerankFactor sweep
        final int n = 3000, dim = 64, nq = 50;
        final Random r = new Random(11);
        final float[][] base = new float[n][], qs = new float[nq][];
        for (int i = 0; i < n; i++) base[i] = rnd(r, dim);
        for (int i = 0; i < nq; i++) qs[i] = rnd(r, dim);
        final int[][] truth = exact(base, qs);
        final double[] rk = new double[rfs.length], rl = new double[rfs.length];
        for (final String mode : new String[] {"k", "legacy"}) {
            final JvectorIndex idx = new JvectorIndex(dim, Metric.L2, Map.of("arm", "bq", "rerankMode", mode, "threads", "1"));
            for (int i = 0; i < n; i++) idx.add(i, base[i]);
            idx.build();
            for (int i = 0; i < rfs.length; i++) {
                idx.setRerankFactor(rfs[i]);
                final double rc = recall(idx, base, qs, truth);
                if (mode.equals("k")) rk[i] = rc; else rl[i] = rc;
                System.out.println("INFO mode=" + mode + " rf=" + rfs[i] + " " + idx.searchParams(10) + " recall=" + rc);
            }
            idx.close();
        }
        check("legacy: rf 1, 5, 10 give identical recall (rerankK stays at the beam)", rl[0] == rl[1] && rl[1] == rl[2], rl[0] + " " + rl[1] + " " + rl[2]);
        check("legacy: rf 50 differs from rf 10", rl[3] > rl[2], rl[3] + " vs " + rl[2]);
        check("k: rf 1 has lower recall than rf 5", rk[0] < rk[1], rk[0] + " vs " + rk[1]);
        check("k: rf 5 has lower recall than rf 50", rk[1] < rk[3], rk[1] + " vs " + rk[3]);
        check("k: recall never falls as rf grows", rk[0] <= rk[1] && rk[1] <= rk[2] && rk[2] <= rk[3] && rk[3] <= rk[4], java.util.Arrays.toString(rk));
        check("k: rf 100 reaches recall 0.7 on this small set", rk[4] >= 0.7, "recall " + rk[4]);

        System.out.println("RERANKK TEST DONE checks=" + checks + " failures=" + failures + " expected_checks=" + EXPECTED_CHECKS);
        System.exit(failures == 0 && checks >= EXPECTED_CHECKS ? 0 : 1);
    }
}
