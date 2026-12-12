package ai.humem.tiervec;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertTrue;

import java.lang.reflect.Field;
import java.util.ArrayList;
import java.util.List;
import java.util.SplittableRandom;
import org.junit.jupiter.api.Test;

/**
 * Regression tests for issue #229, on one thread. When every row is deleted and new rows are added before consolidate(), the walk of an add
 * starts at a tombstone and reaches no live node. The new row got no links, and once a later row became the entry point, a search no longer
 * reached the earlier ones.
 */
class GraphDeleteAllTest {

    static final int DIM = 16;

    static float[] vec(long id) {
        SplittableRandom r = new SplittableRandom(id * 0x9E3779B97F4A7C15L + 17);
        float[] v = new float[DIM];
        for (int i = 0; i < DIM; i++) v[i] = (float) (r.nextDouble() - 0.5);
        return v;
    }

    /**
     * The rows 0 to old-1 added and all deleted, then the rows old to end-1 added, with no consolidate() in between. The levels come from the
     * fixed default seed: row 5 is the first one above level 0, and row 172 the first one above level 1.
     */
    static GraphIndex emptiedAndRefilled(int old, int end) {
        GraphIndex g = new GraphIndex(DIM, Metric.COSINE);
        for (int i = 0; i < old; i++) g.add(i, vec(i));
        for (int i = 0; i < old; i++) assertTrue(g.delete(i));
        for (int i = old; i < end; i++) g.add(i, vec(i));
        return g;
    }

    /** the new rows that a search for their own vector with k = 1 does not return */
    static List<Integer> missed(GraphIndex g, int old, int end) {
        List<Integer> m = new ArrayList<>();
        for (int i = old; i < end; i++) {
            Hit[] h = g.search(vec(i), 1, null);
            if (h.length != 1 || h[0].id() != i) m.add(i);
        }
        return m;
    }

    /** a new row (row 5) takes the entry point after four others */
    @Test
    void everyRowAddedAfterAllRowsWereDeletedIsFound() {
        assertEquals(List.of(), missed(emptiedAndRefilled(1, 301), 1, 301));
    }

    /** no new row reaches above the level of the deleted entry point, so consolidate() picks the successor */
    @Test
    void theRefilledGraphStaysWithinItsDegreeCap() throws Exception {
        GraphIndex g = emptiedAndRefilled(6, 106);
        g.consolidate();
        assertEquals(List.of(), missed(g, 6, 106));
        Field edges = SealedGraph.class.getDeclaredField("off0");
        edges.setAccessible(true);
        int[] off0 = (int[]) edges.get(g.seal());
        int max = 0;
        for (int r = 0; r + 1 < off0.length; r++) max = Math.max(max, off0[r + 1] - off0[r]);
        assertTrue(max <= 2 * g.params().M(), "largest layer-0 list: " + max);
    }
}
