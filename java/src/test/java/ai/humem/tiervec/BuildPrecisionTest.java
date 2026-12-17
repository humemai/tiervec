package ai.humem.tiervec;

import static ai.humem.tiervec.SegmentTestSupport.exactTopK;
import static ai.humem.tiervec.SegmentTestSupport.idOf;
import static ai.humem.tiervec.SegmentTestSupport.recall;
import static ai.humem.tiervec.SegmentTestSupport.vectors;
import static org.junit.jupiter.api.Assertions.assertArrayEquals;
import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertThrows;
import static org.junit.jupiter.api.Assertions.assertTrue;

import org.junit.jupiter.api.Test;
import org.junit.jupiter.params.ParameterizedTest;
import org.junit.jupiter.params.provider.EnumSource;

/** The precision that graph construction reads (#642): the default is the build of before, the others build valid graphs of the same layout. */
class BuildPrecisionTest {

    private static final int N = 1500,
        DIM = 32;

    private static GraphIndex.Params params() {
        return GraphIndex.Params.defaults().withEfConstruction(64).withSq8(true);
    }

    private static SealedGraph build(float[][] v, Metric metric, BuildPrecision bp, boolean explicit) {
        GraphIndex gi = explicit ? new GraphIndex(DIM, metric, params(), bp) : new GraphIndex(DIM, metric, params());
        for (int i = 0; i < v.length; i++) gi.add(idOf(i), v[i]);
        return gi.seal();
    }

    @Test
    void defaultPathIsTheBuildOfBefore() {
        float[][] v = vectors(N, DIM, 5);
        SealedGraph a = build(v, Metric.COSINE, null, false),
            b = build(v, Metric.COSINE, BuildPrecision.FP32, true);
        assertArrayEquals(a.ids, b.ids);
        assertArrayEquals(a.off0, b.off0);
        assertArrayEquals(a.edges0, b.edges0);
        assertArrayEquals(a.upEdges, b.upEdges);
        assertArrayEquals(a.codes, b.codes);
        assertEquals(a.entryRow, b.entryRow);
    }

    @ParameterizedTest
    @EnumSource(BuildPrecision.class)
    void everyPrecisionBuildsAValidGraph(BuildPrecision bp) {
        for (Metric m : new Metric[] { Metric.COSINE, Metric.L2, Metric.DOT }) {
            float[][] v = vectors(N, DIM, 7);
            SealedGraph g = build(v, m, bp, true);
            assertEquals(N, g.rowCount());
            // every row is reachable at layer 0 and has a neighbour
            for (int r = 0; r < N; r++) assertTrue(g.off0[r + 1] > g.off0[r], "row " + r + " has no neighbour: " + bp + " " + m);
            // the sealed layout is the one of the default: same vectors and codes length
            assertEquals(build(v, m, BuildPrecision.FP32, true).codes.length, g.codes.length);
            float[][] q = vectors(30, DIM, 99);
            double sum = 0;
            for (float[] x : q) sum += recall(g.search(x, 10, null, 100), exactTopK(v, x, 10, m));
            assertTrue(sum / q.length > 0.9, bp + " " + m + " recall " + sum / q.length);
        }
    }

    @Test
    void sq8NeedsCodes() {
        assertThrows(IllegalArgumentException.class, () -> new GraphIndex(DIM, Metric.COSINE, GraphIndex.Params.defaults(), BuildPrecision.SQ8));
    }
}
