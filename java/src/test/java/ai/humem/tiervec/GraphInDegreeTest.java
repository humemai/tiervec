package ai.humem.tiervec;

import static org.junit.jupiter.api.Assertions.assertEquals;

import java.util.HashMap;
import java.util.Map;
import java.util.SplittableRandom;
import org.junit.jupiter.api.Test;

/**
 * Issue #465: after consolidate() the in-degree of a live row counts only the edges of live rows. A deleted row kept its counts until the
 * recycle step, which comes after the orphan repair, so forceInto could cut the only live link into a row that looked as if it had two.
 */
class GraphInDegreeTest {

    static final int DIM = 8;

    static float[] vec(long serial) {
        SplittableRandom r = new SplittableRandom(serial * 0x9E3779B97F4A7C15L + 55);
        float[] v = new float[DIM];
        for (int i = 0; i < DIM; i++) v[i] = (float) (r.nextDouble() - 0.5);
        return v;
    }

    @Test
    void theInDegreeOfALiveRowCountsOnlyTheEdgesOfLiveRowsAfterConsolidate() {
        int n = 300;
        for (long seed = 0; seed < 10; seed++) {
            GraphIndex g = new GraphIndex(DIM, Metric.L2, new GraphIndex.Params(4, 24, 50, 1.0f, false, seed, 0, false, false));
            for (int id = 0; id < n; id++) g.add(id, vec(seed * 10_000 + id));
            for (int id = 0; id < n; id += 3) g.delete(id);
            g.hookBeforeOrphans = () -> check(g, n, "before the orphan repair");
            g.consolidate();
            check(g, n, "after consolidate");
        }
    }

    static void check(GraphIndex g, int n, String when) {
        Map<Long, Integer> count = new HashMap<>();
        for (long id = 0; id < n; id++) {
            long[] list = g.layer0Of(id);
            if (list == null) continue; // deleted: no longer in the graph by id
            for (long v : list) count.merge(v, 1, Integer::sum);
        }
        for (long id = 0; id < n; id++) {
            if (g.layer0Of(id) == null) continue;
            assertEquals(count.getOrDefault(id, 0), g.indegreeOf(id), when + ", row " + id);
        }
    }
}
