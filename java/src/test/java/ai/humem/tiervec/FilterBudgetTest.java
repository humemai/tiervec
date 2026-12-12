package ai.humem.tiervec;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertTrue;

import java.util.Arrays;
import java.util.HashSet;
import java.util.Set;
import java.util.SplittableRandom;
import java.util.function.BiFunction;
import java.util.function.LongPredicate;
import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.Timeout;

/**
 * A filtered walk that passes its visit budget is followed by the exact scan, whatever it has collected (issue #209). The filter here is as
 * negatively correlated with the query as a filter can be: it allows the half of the rows that is farthest from the query. Every row that it
 * rejects is therefore nearer than every row that it allows, so the walk cannot end by its own stop rule before it has expanded far more rows
 * than its budget, and on the way it meets more than {@code ef} allowed rows, which are mostly not the nearest allowed ones.
 */
@Timeout(120)
class FilterBudgetTest {

    /** with {@code EF} 10 the budget is max(50 * ef, rows / 20) = 500 rows, and the filter rejects the 3,000 nearest ones */
    private static final int ROWS = 6000,
        DIM = 32,
        K = 10,
        EF = 10,
        QUERIES = 20;

    @Test
    void aLiveGraphScansAfterAWalkPastItsBudget() {
        float[][] data = data();
        GraphIndex graph = build(data);
        check(data, (q, allow) -> graph.search(q, K, allow, EF));
    }

    @Test
    void aSealedGraphScansAfterAWalkPastItsBudget() {
        float[][] data = data();
        SealedGraph graph = build(data).seal();
        check(data, (q, allow) -> graph.search(q, K, allow, EF));
    }

    private static void check(float[][] data, BiFunction<float[], LongPredicate, Hit[]> search) {
        SplittableRandom r = new SplittableRandom(2090);
        for (int query = 0; query < QUERIES; query++) {
            float[] q = gaussian(r);
            double[] similarity = new double[ROWS];
            for (int i = 0; i < ROWS; i++) similarity[i] = cosine(q, data[i]);
            double[] ascending = similarity.clone();
            Arrays.sort(ascending);
            double median = ascending[ROWS / 2];
            // the nearest allowed rows are those just below the median; a hit counts when it is as near as the K-th of them, up to rounding
            double kth = ascending[ROWS / 2 - K];
            int[] calls = new int[1];
            Hit[] hits = search.apply(q, id -> {
                calls[0]++;
                return similarity[(int) id] < median;
            });
            Set<Long> nearest = new HashSet<>();
            for (Hit h : hits) {
                assertTrue(similarity[(int) h.id()] < median, "query " + query + ": a row that the filter does not allow");
                if (similarity[(int) h.id()] >= kth - 1e-6) nearest.add(h.id());
            }
            assertEquals(K, nearest.size(), "query " + query + ": hits among the " + K + " nearest allowed rows");
            assertTrue(calls[0] >= ROWS, "query " + query + ": no scan, the filter was asked " + calls[0] + " times");
        }
    }

    private static float[][] data() {
        SplittableRandom r = new SplittableRandom(209);
        float[][] data = new float[ROWS][];
        for (int i = 0; i < ROWS; i++) data[i] = gaussian(r);
        return data;
    }

    private static GraphIndex build(float[][] data) {
        GraphIndex graph = new GraphIndex(DIM, Metric.COSINE);
        for (int i = 0; i < data.length; i++) graph.add(i, data[i]);
        return graph;
    }

    /** a direction drawn uniformly: independent normal components, by the polar method */
    private static float[] gaussian(SplittableRandom r) {
        float[] v = new float[DIM];
        for (int i = 0; i < DIM; i++) {
            double u, s;
            do {
                u = 2 * r.nextDouble() - 1;
                double w = 2 * r.nextDouble() - 1;
                s = u * u + w * w;
            } while (s >= 1 || s == 0);
            v[i] = (float) (u * Math.sqrt((-2 * Math.log(s)) / s));
        }
        return v;
    }

    private static double cosine(float[] a, float[] b) {
        double dot = 0,
            aa = 0,
            bb = 0;
        for (int i = 0; i < a.length; i++) {
            dot += (double) a[i] * b[i];
            aa += (double) a[i] * a[i];
            bb += (double) b[i] * b[i];
        }
        return dot / Math.sqrt(aa * bb);
    }
}
