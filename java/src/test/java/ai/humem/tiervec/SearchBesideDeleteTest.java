package ai.humem.tiervec;

import static org.junit.jupiter.api.Assertions.assertArrayEquals;

import java.util.Arrays;
import java.util.function.LongPredicate;
import org.junit.jupiter.api.Test;

/**
 * Regression tests for issue #230, without threads: a delete that lands while a search runs, after the search has picked the row and before it
 * returns, must not leave the search with fewer than k hits while another row is live. The filter of the search places the delete: both the walk
 * and the scan ask it about a row after they have seen that the row is live and before they collect the hits.
 */
class SearchBesideDeleteTest {

    static final float[][] ROWS = {
        { 1, 0 },
        { 0.6f, 0.8f },
        { 0, 1 }
    }; // ids 1, 2 and 3, in this order of nearness to the query of the last

    static GraphIndex graph(int rows) {
        GraphIndex g = new GraphIndex(2, Metric.COSINE);
        for (int i = 0; i < rows; i++) g.add(i + 1, ROWS[i]);
        return g;
    }

    /** lets every row through, and deletes {@code victim} from {@code index} when it is asked about it */
    static LongPredicate deleting(VecIndex index, long victim) {
        return id -> {
            if (id == victim) index.delete(victim);
            return true;
        };
    }

    /** the same with a size that sends a search straight to the exact scan */
    static SizedIdFilter deletingSmall(VecIndex index, long victim) {
        LongPredicate p = deleting(index, victim);
        return new SizedIdFilter() {
            @Override
            public long allowedCount() {
                return 2;
            }

            @Override
            public boolean test(long id) {
                return p.test(id);
            }
        };
    }

    static long[] ids(Hit[] hits) {
        return Arrays.stream(hits).mapToLong(Hit::id).toArray();
    }

    @Test
    void sealedWalkThatSawEveryRow() {
        SealedGraph s = graph(2).seal();
        assertArrayEquals(new long[] { 1 }, ids(s.search(ROWS[1], 1, deleting(s, 2), 1)));
    }

    @Test
    void sealedScan() {
        SealedGraph s = graph(2).seal();
        assertArrayEquals(new long[] { 1 }, ids(s.search(ROWS[1], 1, deletingSmall(s, 2), 2)));
    }

    @Test
    void liveScan() {
        GraphIndex g = graph(2);
        assertArrayEquals(new long[] { 1 }, ids(g.search(ROWS[1], 1, deletingSmall(g, 2), 2)));
    }

    /** one delete lands in the walk, a second one in the scan that follows it */
    @Test
    void liveScanAfterAShortWalk() {
        GraphIndex g = graph(3);
        int[] asked = { 0 };
        LongPredicate p = id -> {
            if (id == 3) g.delete(3);
            if (id == 2 && ++asked[0] == 2) g.delete(2);
            return true;
        };
        assertArrayEquals(new long[] { 1 }, ids(g.search(ROWS[2], 1, p, 1)));
    }
}
