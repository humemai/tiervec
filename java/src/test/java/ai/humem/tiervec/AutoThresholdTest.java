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
        assertTrue(
                TieredIndex.wantsCompact(cfg, 1536, 7_414_023L, room, false),
                "7.4M x 1,536 takes 50 GB in fp32 with one build");
        assertTrue(
                TieredIndex.wantsCompact(cfg, 768, 10_000_000L, room, false),
                "10M x 768 takes 34.8 GB in fp32 with one build, more than half of the room");
        assertFalse(TieredIndex.wantsCompact(cfg, 768, 1_000_000L, room, false), "1M x 768 is 4.5 GB with one build");
        assertFalse(
                TieredIndex.wantsCompact(cfg, 1536, 1_000_000L, room, false), "1M x 1,536 is 8.7 GB with one build");
        // the two sides of the line, and the way back: a compact tier returns to the heap only at three quarters of the
        // half
        long need = new Layout(false, false)
                .tierBytes(
                        1_000_000L,
                        100_000L,
                        1536,
                        TieredIndex.Config.defaults().graph().M());
        assertFalse(TieredIndex.wantsCompact(cfg, 1536, 1_000_000L, 2 * need, false));
        assertTrue(TieredIndex.wantsCompact(cfg, 1536, 1_000_000L, 2 * need - 2, false));
        assertTrue(TieredIndex.wantsCompact(cfg, 1536, 1_000_000L, 2 * need, true));
        assertFalse(TieredIndex.wantsCompact(cfg, 1536, 1_000_000L, 2 * (need / 3 * 4 + 8), true));
    }
}
