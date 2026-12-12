package ai.humem.tiervec;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertTrue;

import java.util.HashSet;
import java.util.Set;
import java.util.function.LongPredicate;
import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.Timeout;

/**
 * A search returns {@code k} hits while at least {@code k} rows qualify, also when the walk of a graph cannot reach them (issue #220). Many
 * copies of one vector make such a graph: here two vectors with 80 copies each, or one vector with 160, and the layer-0 lists lead to a part
 * of the rows only. A walk that ends with fewer than {@code k} hits without having seen every row is followed by the exact scan. The vectors
 * hold zeros and ones and the metric is L2, so every distance is exact in any kernel, and the graph is built by one thread.
 */
@Timeout(120)
class ShortWalkTest {

    private static final int COPIES = 80,
        ROWS = 2 * COPIES,
        DIM = 8,
        K = 10;

    private interface Search {
        Hit[] top(float[] q, int k, LongPredicate allow);
    }

    private interface Delete {
        boolean delete(long id);
    }

    @Test
    void aLiveGraphReturnsKHits() {
        check(() -> {
            GraphIndex graph = build();
            return new Index(graph::search, graph::delete);
        });
    }

    /** the smallest case: 160 copies of one vector, of which the walk of a live graph reaches ids 0 to 32 and 159 */
    @Test
    void aLiveGraphReturnsKHitsAmongCopiesOfOneVector() {
        GraphIndex graph = copiesOfOneVector();
        Hit[] hits = graph.search(vector(0), K, id -> id >= 100 && id < 140);
        assertEquals(K, hits.length, "filter on 40 of the rows");
        for (Hit h : hits) assertTrue(h.id() >= 100 && h.id() < 140, "id " + h.id());
        graph = copiesOfOneVector();
        for (int i = 0; i < ROWS; i++) {
            if (i < 40 || i == ROWS - 1) assertTrue(graph.delete(i), "delete " + i);
        }
        assertEquals(K, graph.search(vector(0), K, null).length, "no filter, 119 live rows");
    }

    @Test
    void aSealedGraphReturnsKHits() {
        check(() -> {
            SealedGraph graph = build().seal();
            return new Index(graph::search, graph::delete);
        });
    }

    @Test
    void aTierReturnsKHits() throws Exception {
        TieredIndex.Config config = TieredIndex.Config.defaults().withBuildThreads(1);
        for (int group = 0; group < 2; group++) {
            try (TieredIndex tier = sealedTier(config)) {
                filtered(tier::search, group);
            }
            try (TieredIndex tier = sealedTier(config)) {
                afterDeletes(new Index(tier::search, tier::delete), group);
            }
        }
        try (TieredIndex tier = sealedTier(config)) {
            everyRow(tier::search);
        }
    }

    private record Index(Search search, Delete delete) {}

    private interface Fresh {
        Index index();
    }

    private static void check(Fresh fresh) {
        for (int group = 0; group < 2; group++) {
            filtered(fresh.index().search(), group);
            afterDeletes(fresh.index(), group);
        }
        everyRow(fresh.index().search());
    }

    /** a filter that allows the copies of one vector, with the other vector as the query and then with the same one */
    private static void filtered(Search search, int group) {
        for (int query = 0; query < 2; query++) {
            Hit[] hits = search.top(vector(query), K, id -> id / COPIES == group);
            assertHits(hits, K, group, "filter on group " + group + ", query " + query);
        }
    }

    /** no filter: the copies of the other vector are deleted */
    private static void afterDeletes(Index index, int group) {
        for (int i = 0; i < ROWS; i++) {
            if (i / COPIES != group) assertTrue(index.delete().delete(i), "delete " + i);
        }
        Hit[] hits = index.search().top(vector(1 - group), K, null);
        assertHits(hits, K, group, "only group " + group + " is live");
    }

    /** no filter and no delete: a search for every row returns every row */
    private static void everyRow(Search search) {
        Hit[] hits = search.top(vector(0), ROWS, null);
        assertEquals(ROWS, hits.length, "hits of a search for every row");
    }

    private static void assertHits(Hit[] hits, int expected, int group, String what) {
        assertEquals(expected, hits.length, what);
        Set<Long> ids = new HashSet<>();
        for (Hit h : hits) {
            assertEquals(group, h.id() / COPIES, what + ": id " + h.id());
            assertTrue(ids.add(h.id()), what + ": id " + h.id() + " twice");
        }
    }

    private static float[] vector(int group) {
        float[] v = new float[DIM];
        v[group] = 1;
        return v;
    }

    private static GraphIndex build() {
        GraphIndex graph = new GraphIndex(DIM, Metric.L2);
        for (int i = 0; i < ROWS; i++) graph.add(i, vector(i / COPIES));
        return graph;
    }

    private static GraphIndex copiesOfOneVector() {
        GraphIndex graph = new GraphIndex(DIM, Metric.L2);
        for (int i = 0; i < ROWS; i++) graph.add(i, vector(0));
        return graph;
    }

    private static TieredIndex sealedTier(TieredIndex.Config config) throws InterruptedException {
        TieredIndex tier = new TieredIndex(DIM, Metric.L2, config);
        for (int i = 0; i < ROWS; i++) tier.add(i, vector(i / COPIES));
        tier.sealNow();
        assertTrue(tier.awaitIdle(60_000), "the seal ends");
        assertEquals(0, tier.pendingTail(), "rows in the tail");
        return tier;
    }
}
