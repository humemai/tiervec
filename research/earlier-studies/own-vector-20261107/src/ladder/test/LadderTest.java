package com.humemai.vec;

import java.lang.foreign.Arena;
import java.lang.foreign.MemorySegment;
import java.lang.foreign.ValueLayout;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.HashSet;
import java.util.List;
import java.util.Random;
import java.util.Set;

/**
 * Tests of the ladder (queue line ownvec-ladder-test, test.sh). Modes:
 *   java     kernel twins against a double reference, pack round trip, build determinism, the Java rungs (L0b, L1, L2, L2w, vector and scalar) against L0
 *            and against brute force on a synthetic clustered set, L2 and cosine.
 *   native   needs -Dladder.lib (and optionally -Dladder.expect=vec|scalar, -Dladder.critical=false): the C kernels against the double reference, the
 *            empty functions, the native rungs (L3p, L3b, L4) against L0 and brute force.
 * Rule of comparability (README): a rung whose recall differs from L0 by more than 0.002 is not comparable; here that is a failure. Every rung must also
 * return the same top-10 id set as L0 for at least 98 percent of the queries (float rounding of near ties may flip a few).
 */
public final class LadderTest {
    static int checks, fails;

    static void check(boolean ok, String what) {
        checks++;
        if (!ok) { fails++; System.out.println("FAIL: " + what); }
    }

    public static void main(String[] argv) throws Throwable {
        final String mode = argv.length > 0 ? argv[0] : "java";
        if (mode.equals("java")) {
            kernelTests();
            packAndDeterminismTests();
            rungTests(false);
        } else if (mode.equals("native")) {
            nativeKernelTests();
            rungTests(true);
        } else {
            System.out.println("usage: LadderTest java|native");
            System.exit(2);
        }
        System.out.println("LadderTest " + mode + ": " + checks + " checks, " + fails + " failures");
        System.exit(fails == 0 ? 0 : 1);
    }

    // ------------------------------------------------------------------ data
    static float[][] clustered(int count, int dim, long seed, int centers) {
        final Random r = new Random(seed);
        final float[][] c = new float[centers][dim];
        for (final float[] row : c) for (int j = 0; j < dim; j++) row[j] = (float) r.nextGaussian();
        final float[][] x = new float[count][dim];
        for (int i = 0; i < count; i++) {
            final float[] cc = c[r.nextInt(centers)];
            for (int j = 0; j < dim; j++) x[i][j] = cc[j] + 0.5f * (float) r.nextGaussian();
        }
        return x;
    }

    /** exact top-k ids in double precision; L2 = smallest squared distance, COSINE = largest cosine */
    static int[][] exact(float[][] base, float[][] queries, boolean cos, int k) {
        final int[][] out = new int[queries.length][k];
        for (int qi = 0; qi < queries.length; qi++) {
            final double[] sc = new double[base.length];
            double qn = 0;
            for (final float v : queries[qi]) qn += (double) v * v;
            qn = Math.sqrt(qn);
            for (int i = 0; i < base.length; i++) {
                double dot = 0, bn = 0, l2 = 0;
                for (int j = 0; j < base[i].length; j++) {
                    final double b = base[i][j], q = queries[qi][j];
                    dot += b * q; bn += b * b; l2 += (b - q) * (b - q);
                }
                sc[i] = cos ? dot / (Math.sqrt(bn) * qn) : -l2;
            }
            final Integer[] idx = new Integer[base.length];
            for (int i = 0; i < idx.length; i++) idx[i] = i;
            Arrays.sort(idx, (x, y) -> Double.compare(sc[y], sc[x]));
            for (int j = 0; j < k; j++) out[qi][j] = idx[j];
        }
        return out;
    }

    static GraphIndex buildGraph(float[][] base, Metric m) {
        final GraphIndex g = new GraphIndex(base[0].length, m, new GraphIndex.Params(12, 100, 50, 1.0f, false, 42L));
        for (int i = 0; i < base.length; i++) g.add(i, base[i]);
        return g;
    }

    static boolean close(double got, double ref) { return Math.abs(got - ref) <= 1e-4 * (1.0 + Math.abs(ref)); }

    // ------------------------------------------------------------------ kernels
    static void kernelTests() {
        final Random r = new Random(3);
        final LadK vec = LadK.of(false), sca = LadK.of(true);
        for (final int dim : new int[] {1, 3, 7, 8, 9, 15, 16, 17, 31, 32, 40, 128, 129}) {
            final int rows = 40;
            final float[] q = new float[dim], m = new float[rows * dim];
            for (int i = 0; i < dim; i++) q[i] = 2f * r.nextFloat() - 1f;
            for (int i = 0; i < m.length; i++) m[i] = 2f * r.nextFloat() - 1f;
            for (int row = 0; row < rows; row += 9) {
                double dot = 0, l2 = 0;
                for (int i = 0; i < dim; i++) { dot += (double) q[i] * m[row * dim + i]; final double d = (double) q[i] - m[row * dim + i]; l2 += d * d; }
                check(close(vec.dot(q, m, row * dim, dim), dot), "vec dot dim " + dim);
                check(close(sca.dot(q, m, row * dim, dim), dot), "scalar dot dim " + dim);
                check(close(vec.l2(q, m, row * dim, dim), l2), "vec l2 dim " + dim);
                check(close(sca.l2(q, m, row * dim, dim), l2), "scalar l2 dim " + dim);
            }
            for (final int cnt : new int[] {0, 1, 3, 4, 5, 7, 9, 13}) {
                final int[] ids = new int[cnt];
                for (int j = 0; j < cnt; j++) ids[j] = r.nextInt(rows);
                final float[][] o = new float[4][16];
                vec.batchDot(q, m, ids, cnt, dim, o[0]); sca.batchDot(q, m, ids, cnt, dim, o[1]);
                vec.batchL2(q, m, ids, cnt, dim, o[2]); sca.batchL2(q, m, ids, cnt, dim, o[3]);
                for (int j = 0; j < cnt; j++) {
                    double dot = 0, l2 = 0;
                    for (int i = 0; i < dim; i++) { dot += (double) q[i] * m[ids[j] * dim + i]; final double d = (double) q[i] - m[ids[j] * dim + i]; l2 += d * d; }
                    check(close(o[0][j], dot), "vec batchDot dim " + dim + " cnt " + cnt + " j " + j);
                    check(close(o[1][j], dot), "scalar batchDot dim " + dim + " cnt " + cnt + " j " + j);
                    check(close(o[2][j], l2), "vec batchL2 dim " + dim + " cnt " + cnt + " j " + j);
                    check(close(o[3][j], l2), "scalar batchL2 dim " + dim + " cnt " + cnt + " j " + j);
                }
            }
        }
        System.out.println("kernel twins done, " + checks + " checks so far");
    }

    // ------------------------------------------------------------------ pack and determinism
    static void packAndDeterminismTests() throws Exception {
        final float[][] all = clustered(2150, 40, 11L, 12);
        final float[][] base = Arrays.copyOfRange(all, 0, 2000);
        for (final Metric m : new Metric[] {Metric.L2, Metric.COSINE}) {
            final GraphIndex g1 = buildGraph(base, m), g2 = buildGraph(base, m);
            final SealedGraph sg = g1.seal();
            final LadGraph lg = LadGraph.from(sg);
            final long fp1 = lg.fingerprint(), fp2 = LadGraph.from(g2.seal()).fingerprint();
            check(fp1 == fp2, "two native builds of " + m + " give the same graph (fingerprints " + Long.toHexString(fp1) + " " + Long.toHexString(fp2) + ")");
            final Path p = Files.createTempFile("ladder-test-", ".pack");
            try {
                lg.write(p);
                final LadGraph back = LadGraph.read(p);
                check(lg.sameAs(back), "pack round trip " + m);
                check(back.fingerprint() == fp1, "fingerprint after the round trip " + m);
            } finally { Files.deleteIfExists(p); }
            boolean listsOk = lg.n == sg.n;
            for (int r = 0; r < sg.n && listsOk; r++) {
                final int cnt = lg.nbr[r * lg.stride];
                listsOk = cnt == sg.off0[r + 1] - sg.off0[r];
                for (int i = 0; i < cnt && listsOk; i++) listsOk = lg.nbr[r * lg.stride + 1 + i] == sg.edges0[sg.off0[r] + i];
            }
            check(listsOk, "packed layer-0 rows equal the sealed CSR lists " + m);
            System.out.println("pack " + m + ": n=" + lg.n + " deg0=" + lg.deg0 + " maxLevel=" + lg.maxLevel + " entry=" + lg.entry + " fp=" + Long.toHexString(fp1));
        }
    }

    // ------------------------------------------------------------------ native kernels
    static void nativeKernelTests() throws Throwable {
        System.out.println("native lib " + LadNative.LIB + " flavor code " + LadNative.FLAVOR_CODE + " critical requested " + LadNative.CRITICAL_REQUESTED
            + " critical used " + LadNative.CRITICAL_USED);
        final String expect = System.getProperty("ladder.expect");
        if (expect != null) check(LadNative.FLAVOR_CODE == (expect.equals("vec") ? 1 : 0), "library flavor is " + expect);
        check(!("false".equals(System.getProperty("ladder.critical")) && LadNative.CRITICAL_USED), "ordinary downcalls requested but critical was applied");
        final Random r = new Random(5);
        try (Arena ar = Arena.ofShared()) {
            for (final int dim : new int[] {1, 3, 8, 15, 16, 17, 40, 128, 129}) {
                final int rows = 50;
                final float[] q = new float[dim], m = new float[rows * dim];
                for (int i = 0; i < dim; i++) q[i] = 2f * r.nextFloat() - 1f;
                for (int i = 0; i < m.length; i++) m[i] = 2f * r.nextFloat() - 1f;
                final MemorySegment qs = ar.allocate(4L * dim, 64L), ms = ar.allocate(4L * dim * rows, 64L), ids = ar.allocate(4L * 16, 64L), outs = ar.allocate(4L * 16, 64L);
                MemorySegment.copy(q, 0, qs, ValueLayout.JAVA_FLOAT, 0L, dim);
                MemorySegment.copy(m, 0, ms, ValueLayout.JAVA_FLOAT, 0L, m.length);
                for (int row = 0; row < rows; row += 7) {
                    double dot = 0, l2 = 0;
                    for (int i = 0; i < dim; i++) { dot += (double) q[i] * m[row * dim + i]; final double d = (double) q[i] - m[row * dim + i]; l2 += d * d; }
                    final float gl = (float) LadNative.L2P.invokeExact(qs, ms, (long) row, dim);
                    final float gd = (float) LadNative.DOTP.invokeExact(qs, ms, (long) row, dim);
                    check(close(gl, l2), "native l2 pair dim " + dim);
                    check(close(gd, dot), "native dot pair dim " + dim);
                }
                for (final int cnt : new int[] {0, 1, 2, 5, 16}) {
                    final int[] sel = new int[cnt];
                    for (int j = 0; j < cnt; j++) { sel[j] = r.nextInt(rows); ids.setAtIndex(ValueLayout.JAVA_INT, (long) j, sel[j]); }
                    LadNative.L2B.invokeExact(qs, ms, ids, cnt, dim, outs);
                    final float[] gotL2 = new float[cnt];
                    for (int j = 0; j < cnt; j++) gotL2[j] = outs.getAtIndex(ValueLayout.JAVA_FLOAT, (long) j);
                    LadNative.DOTB.invokeExact(qs, ms, ids, cnt, dim, outs);
                    for (int j = 0; j < cnt; j++) {
                        double dot = 0, l2 = 0;
                        for (int i = 0; i < dim; i++) { dot += (double) q[i] * m[sel[j] * dim + i]; final double d = (double) q[i] - m[sel[j] * dim + i]; l2 += d * d; }
                        check(close(gotL2[j], l2), "native l2 batch dim " + dim + " cnt " + cnt);
                        check(close(outs.getAtIndex(ValueLayout.JAVA_FLOAT, (long) j), dot), "native dot batch dim " + dim + " cnt " + cnt);
                    }
                }
                LadNative.NOOP0.invokeExact();
                final float e = (float) LadNative.EPAIR.invokeExact(qs, ms, 0L, dim);
                check(e == 0f, "empty pair returns 0");
            }
        }
        System.out.println("native kernels done, " + checks + " checks so far");
    }

    // ------------------------------------------------------------------ rungs against L0 and brute force
    static Hit[][] runAll(LadSearcher s, float[][] queries, int ef) {
        final Hit[][] out = new Hit[queries.length][];
        for (int i = 0; i < queries.length; i++) out[i] = s.search(queries[i], 10, ef);
        return out;
    }

    static double recall(Hit[][] res, int[][] truth) {
        long hit = 0;
        for (int i = 0; i < res.length; i++) {
            final Set<Long> got = new HashSet<>();
            for (final Hit h : res[i]) got.add(h.id());
            for (int j = 0; j < 10; j++) if (got.contains((long) truth[i][j])) hit++;
        }
        return hit / (double) (res.length * 10L);
    }

    static double sameSets(Hit[][] a, Hit[][] b) {
        int same = 0;
        for (int i = 0; i < a.length; i++) {
            final Set<Long> x = new HashSet<>(), y = new HashSet<>();
            for (final Hit h : a[i]) x.add(h.id());
            for (final Hit h : b[i]) y.add(h.id());
            if (x.equals(y)) same++;
        }
        return same / (double) a.length;
    }

    static void rungTests(boolean natives) {
        final int nBase = 3000, nq = 150, dim = 40;
        final float[][] all = clustered(nBase + nq, dim, 21L, 12);
        final float[][] base = Arrays.copyOfRange(all, 0, nBase), queries = Arrays.copyOfRange(all, nBase, nBase + nq);
        for (final Metric m : new Metric[] {Metric.L2, Metric.COSINE}) {
            final int[][] truth = exact(base, queries, m == Metric.COSINE, 10);
            final GraphIndex g = buildGraph(base, m);
            final int[] efs = {10, 50};
            final Hit[][][] ref = new Hit[efs.length][][];
            final LadSearcher l0 = new LadL0(g);
            for (int e = 0; e < efs.length; e++) ref[e] = runAll(l0, queries, efs[e]);
            final SealedGraph sg = g.seal();
            final LadGraph lg = LadGraph.from(sg);
            final List<LadSearcher> arms = new ArrayList<>();
            if (!natives) {
                arms.add(new LadL0(sg));
                arms.add(new LadSearch1(lg, false)); arms.add(new LadSearch1(lg, true));
                arms.add(new LadSearch2(lg, false, 1)); arms.add(new LadSearch2(lg, true, 1));
                arms.add(new LadSearch2(lg, false, 4));
            } else {
                arms.add(new LadSearch3(lg, false)); arms.add(new LadSearch3(lg, true)); arms.add(new LadSearch4(lg, 64));
            }
            for (int e = 0; e < efs.length; e++) {
                final double r0 = recall(ref[e], truth);
                check(r0 >= (efs[e] >= 50 ? 0.95 : 0.5), "L0 recall sane " + m + " ef " + efs[e] + " = " + r0);
                System.out.println(m + " ef " + efs[e] + " L0 recall " + r0);
                for (final LadSearcher s : arms) {
                    final Hit[][] res = runAll(s, queries, efs[e]);
                    final double r = recall(res, truth), same = sameSets(ref[e], res);
                    System.out.println("  " + s.label() + " recall " + r + " same-set fraction vs L0 " + same + " downcalls " + s.downcalls());
                    check(Math.abs(r - r0) <= 0.002, s.label() + " " + m + " ef " + efs[e] + " recall " + r + " differs from L0 " + r0 + " by more than 0.002");
                    check(same >= 0.98, s.label() + " " + m + " ef " + efs[e] + " same-set fraction " + same + " below 0.98");
                    for (final Hit[] h : res) check(h.length == 10, s.label() + " returns 10 hits");
                }
            }
            for (final LadSearcher s : arms) s.close();
        }
    }
}
