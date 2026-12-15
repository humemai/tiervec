package ai.humem.tiervec;

import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertTrue;

import org.junit.jupiter.api.Test;

/** The line that AUTO draws between fp32 on the heap and the compact layout: half of the room (issue #321). Arithmetic only, no index is built. */
class AutoThresholdTest {

    /** the arithmetic at the published sizes of the release gates (issue #321): a host of 61 GiB gives the library 48 GiB, room 51,539,607,552 bytes */
    @Test
    void autoGoesCompactAboveHalfOfTheRoomAtThePublishedSizes() {
        TieredIndex.Config cfg = TieredIndex.Config.defaults();
        long room = 51_539_607_552L;
        assertTrue(TieredIndex.wantsCompact(cfg, 1536, 7_414_023L, 0L, room, false), "7.4M x 1,536 takes 50 GB in fp32 with one build");
        assertTrue(
            TieredIndex.wantsCompact(cfg, 768, 10_000_000L, 0L, room, false),
            "10M x 768 takes 34.8 GB in fp32 with one build, more than half of the room"
        );
        assertFalse(TieredIndex.wantsCompact(cfg, 768, 1_000_000L, 0L, room, false), "1M x 768 is 4.5 GB with one build");
        assertFalse(TieredIndex.wantsCompact(cfg, 1536, 1_000_000L, 0L, room, false), "1M x 1,536 is 8.7 GB with one build");
        // the two sides of the line, and the way back: a compact tier returns to the heap only at three quarters of the half
        long need = new Layout(false, false, false).tierBytes(1_000_000L, 100_000L, 1536, TieredIndex.Config.defaults().graph().M());
        assertFalse(TieredIndex.wantsCompact(cfg, 1536, 1_000_000L, 0L, 2 * need, false));
        assertTrue(TieredIndex.wantsCompact(cfg, 1536, 1_000_000L, 0L, 2 * need - 2, false));
        assertTrue(TieredIndex.wantsCompact(cfg, 1536, 1_000_000L, 0L, 2 * need, true));
        assertFalse(TieredIndex.wantsCompact(cfg, 1536, 1_000_000L, 0L, 2 * ((need / 3) * 4 + 8), true));
    }

    /** the compact layout never retains more vector heap than the heap layout, for any precision, SQ8 setting, dimension and M (#573) */
    @Test
    void compactNeverRetainsMoreHeapThanTheHeapLayout() {
        for (boolean fp16 : new boolean[] { false, true }) {
            for (boolean sq8 : new boolean[] { false, true }) {
                GraphIndex.Params g = GraphIndex.Params.defaults().withSq8(sq8).withFp16(fp16);
                for (int dim : new int[] { 16, 128, 768, 1536 }) {
                    Layout heap = new Layout(sq8, false, fp16);
                    Layout compact = Layout.compact(g);
                    assertTrue(compact.rowBytes(dim, g.M()) <= heap.rowBytes(dim, g.M()), "fp16=" + fp16 + " sq8=" + sq8 + " dim=" + dim);
                }
            }
        }
        // a dimension so small that the codes cost more than the mapped vectors save: compact is not chosen, whatever the room
        assertFalse(TieredIndex.wantsCompact(TieredIndex.Config.defaults(), 2, 10_000_000L, 0L, 1L << 20, false));
        // an fp16 tier has nothing to relieve whatever the room, so AUTO stays on the heap layout; fp32 still goes compact
        TieredIndex.Config half = TieredIndex.Config.defaults().withGraph(GraphIndex.Params.defaults().withFp16(true));
        assertFalse(TieredIndex.wantsCompact(half, 1536, 10_000_000L, 0L, 1L << 30, false));
        assertTrue(TieredIndex.wantsCompact(TieredIndex.Config.defaults(), 1536, 10_000_000L, 0L, 1L << 30, false));
    }

    /** rows that record fp32 under graph.fp16=true are priced at 4 bytes an element: a tier that fits at 2 bytes does not fit with them (#573) */
    @Test
    void fp32SegmentsUnderFp16AreNotPricedAtTwoBytes() {
        TieredIndex.Config half = TieredIndex.Config.defaults().withGraph(GraphIndex.Params.defaults().withFp16(true));
        int dim = 768;
        long rows = 1_000_000L;
        long need = new Layout(false, false, true).tierBytes(rows, 100_000L, dim, half.graph().M());
        long room = 2 * need; // exactly the line at 2 bytes
        assertFalse(TieredIndex.wantsCompact(half, dim, rows, 0L, room, false));
        assertTrue(TieredIndex.wantsCompact(half, dim, rows, rows, room, false));
        // the other way: fp16 rows under an fp32 configuration are priced at 2 bytes
        long needWide = new Layout(false, false, false).tierBytes(rows, 100_000L, dim, TieredIndex.Config.defaults().graph().M());
        assertTrue(TieredIndex.wantsCompact(TieredIndex.Config.defaults(), dim, rows, 0L, 2 * needWide - 2, false));
        assertFalse(TieredIndex.wantsCompact(TieredIndex.Config.defaults(), dim, rows, rows, 2 * needWide - 2, false));
    }
}
