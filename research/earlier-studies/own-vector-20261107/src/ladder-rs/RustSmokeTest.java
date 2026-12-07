package com.humemai.vec;

import java.util.ArrayList;
import java.util.Arrays;
import java.util.List;

/**
 * Test of the Rust build against L0 (queue line ownvec-rust-test, rust-test.sh; README "Rust smoke: rule T22", part T22a). Needs -Dladder.lib=<Rust
 * library> and optionally -Dladder.expect=vec|scalar and -Dladder.critical=false. It reuses the helpers and the rules of LadderTest:
 *   - the library is the Rust build (exports lad_rust_marker),
 *   - on a synthetic clustered graph (3000 vectors, 150 queries, L2 and cosine, dimension 40 and dimension 37 so that the 16-wide loop, the 8-wide loop
 *     and the scalar tail of the kernels are all used) L4r, L3br and L3pr return the same top-10 id set as L0 for at least 98 percent of the queries and
 *     their recall differs from L0 by at most 0.002, and every query returns 10 hits.
 * The arm names here are the launcher's: L4r = LadSearch4 on the Rust library, L3br = LadSearch3 batch form, L3pr = LadSearch3 pair form.
 */
public final class RustSmokeTest {
    private RustSmokeTest() {}

    public static void main(String[] argv) throws Throwable {
        final int impl = LadderRs.libraryImpl();
        LadderTest.check(impl == 2, "the library " + LadNative.LIB + " is the Rust build (lad_rust_marker, impl code " + impl + ")");
        final String expect = System.getProperty("ladder.expect");
        System.out.println("rust lib " + LadNative.LIB + " flavor code " + LadNative.FLAVOR_CODE + " critical requested " + LadNative.CRITICAL_REQUESTED
            + " critical used " + LadNative.CRITICAL_USED);
        if (expect != null) LadderTest.check(LadNative.FLAVOR_CODE == (expect.equals("vec") ? 1 : 0), "library flavor is " + expect);
        if (impl == 2) {
            for (final int dim : new int[] {40, 37}) rungs(dim);
        }
        System.out.println("RustSmokeTest: " + LadderTest.checks + " checks, " + LadderTest.fails + " failures");
        System.exit(LadderTest.fails == 0 ? 0 : 1);
    }

    static void rungs(int dim) {
        final int nBase = 3000, nq = 150;
        final float[][] all = LadderTest.clustered(nBase + nq, dim, 21L, 12);
        final float[][] base = Arrays.copyOfRange(all, 0, nBase), queries = Arrays.copyOfRange(all, nBase, nBase + nq);
        for (final Metric m : new Metric[] {Metric.L2, Metric.COSINE}) {
            final int[][] truth = LadderTest.exact(base, queries, m == Metric.COSINE, 10);
            final GraphIndex g = LadderTest.buildGraph(base, m);
            final int[] efs = {10, 50};
            final Hit[][][] ref = new Hit[efs.length][][];
            final LadSearcher l0 = new LadL0(g);
            for (int e = 0; e < efs.length; e++) ref[e] = LadderTest.runAll(l0, queries, efs[e]);
            final LadGraph lg = LadGraph.from(g.seal());
            final List<LadSearcher> arms = new ArrayList<>();
            final List<String> names = new ArrayList<>();
            arms.add(new LadSearch4(lg, 64)); names.add("L4r");
            arms.add(new LadSearch3(lg, true)); names.add("L3br");
            arms.add(new LadSearch3(lg, false)); names.add("L3pr");
            for (int e = 0; e < efs.length; e++) {
                final double r0 = LadderTest.recall(ref[e], truth);
                System.out.println("dim " + dim + " " + m + " ef " + efs[e] + " L0 recall " + r0);
                for (int i = 0; i < arms.size(); i++) {
                    final LadSearcher s = arms.get(i);
                    final String what = names.get(i) + " dim " + dim + " " + m + " ef " + efs[e];
                    final Hit[][] res = LadderTest.runAll(s, queries, efs[e]);
                    final double r = LadderTest.recall(res, truth), same = LadderTest.sameSets(ref[e], res);
                    System.out.println("  " + names.get(i) + " (" + s.label() + ") recall " + r + " same-set fraction vs L0 " + same + " downcalls " + s.downcalls());
                    LadderTest.check(Math.abs(r - r0) <= 0.002, what + " recall " + r + " differs from L0 " + r0 + " by more than 0.002");
                    LadderTest.check(same >= 0.98, what + " same-set fraction " + same + " below 0.98");
                    for (final Hit[] h : res) LadderTest.check(h.length == 10, what + " returns 10 hits");
                }
            }
            for (final LadSearcher s : arms) s.close();
        }
    }
}
