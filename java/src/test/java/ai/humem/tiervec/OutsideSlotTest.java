package ai.humem.tiervec;

import static ai.humem.tiervec.SegmentTestSupport.idOf;
import static ai.humem.tiervec.SegmentTestSupport.vectors;
import static org.junit.jupiter.api.Assertions.assertArrayEquals;
import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertNotEquals;
import static org.junit.jupiter.api.Assertions.assertThrows;
import static org.junit.jupiter.api.Assertions.assertTrue;

import java.io.IOException;
import java.nio.file.Path;
import java.util.Arrays;
import java.util.HashSet;
import java.util.Map;
import java.util.Random;
import java.util.Set;
import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.io.TempDir;

/**
 * The outside slot (issue #315), {@code graph.outsideDraws}: off by default and then the graph is the graph of before; above 0 each row holds one
 * layer-0 entry beyond the cap that pruning, reverse links, forced links and {@code consolidate()} keep while its target is live.
 */
class OutsideSlotTest {
    private static final int DIM = 16;

    private static GraphIndex.Params small(int draws) {
        return GraphIndex.Params.defaults().withM(4).withEfConstruction(32).withOutsideDraws(draws);
    }

    private static GraphIndex build(int n, int draws) {
        GraphIndex g = new GraphIndex(DIM, Metric.L2, small(draws));
        float[][] v = vectors(n, DIM, 11);
        for (int i = 0; i < n; i++) g.add(idOf(i), v[i]);
        return g;
    }

    private static boolean holds(long[] list, long id) {
        for (long x : list) if (x == id) return true;
        return false;
    }

    /** every live row that has an outside target holds it in its layer-0 list; returns how many rows have one */
    private static int checkHeld(GraphIndex g, int n) {
        int have = 0;
        for (int i = 0; i < n; i++) {
            long id = idOf(i);
            if (!g.containsForTest(id)) continue;
            long t = g.outsideTargetOf(id);
            if (t < 0) continue;
            have++;
            assertTrue(g.containsForTest(t), "the target of row " + i + " is live");
            assertTrue(holds(g.layer0Of(id), t), "row " + i + " holds its outside entry");
        }
        return have;
    }

    @Test
    void offByDefaultTheGraphIsTheGraphOfBefore() {
        assertEquals(0, GraphIndex.Params.defaults().outsideDraws());
        Random r = new Random(5);
        GraphIndex g = new GraphIndex(
                16, Metric.L2, GraphIndex.Params.defaults().withM(4).withEfConstruction(32));
        for (int i = 0; i < 1500; i++) {
            float[] v = new float[16];
            for (int j = 0; j < 16; j++) v[j] = (float) r.nextGaussian();
            g.add(i, v);
        }
        for (int i = 0; i < 1500; i += 3) g.delete(i);
        g.consolidate();
        SealedGraph s = g.seal();
        // these two hashes were taken from the graph that the code before this setting built for the same rows, M 4,
        // efConstruction 32 and 500 deletes
        assertEquals(1000, s.n);
        assertEquals(815648992, Arrays.hashCode(s.off0));
        assertEquals(1864335318, Arrays.hashCode(s.edges0));
        for (int i = 0; i < 1500; i++) assertEquals(-1L, g.outsideTargetOf(i));
    }

    @Test
    void everyRowGetsTheEntryAndPruningKeepsIt() {
        int n = 1500;
        GraphIndex g = build(n, 8);
        // M 4 prunes hard: the lists are full many times over, and the entry must still be there
        int have = checkHeld(g, n);
        assertTrue(have >= n * 0.95, "almost every row has an outside target: " + have + " of " + n);
        int beyond = 0;
        for (int i = 0; i < n; i++) if (g.layer0Of(idOf(i)).length > 8) beyond++;
        assertTrue(beyond > 0, "some list holds more than the cap of 2 * M, with the entry beyond it");
    }

    @Test
    void consolidateKeepsTheEntryWhileItsTargetIsLiveAndDrawsAgainWhenNot() {
        int n = 1500;
        GraphIndex g = build(n, 8);
        long[] before = new long[n];
        for (int i = 0; i < n; i++) before[i] = g.outsideTargetOf(idOf(i));
        Set<Long> dead = new HashSet<>();
        for (int i = 0; i < n; i += 3) {
            assertTrue(g.delete(idOf(i)));
            dead.add(idOf(i));
        }
        g.consolidate();
        int kept = 0, redrawn = 0;
        for (int i = 0; i < n; i++) {
            if (dead.contains(idOf(i))) continue;
            long now = g.outsideTargetOf(idOf(i));
            boolean targetDied = before[i] >= 0 && dead.contains(before[i]);
            if (!targetDied && before[i] >= 0) {
                assertEquals(before[i], now, "row " + i + " keeps its entry, its target is live");
                kept++;
            } else if (targetDied) {
                assertNotEquals(before[i], now, "row " + i + " lost its target");
                if (now >= 0) redrawn++;
            }
        }
        assertTrue(kept > 0 && redrawn > 0, "kept " + kept + ", redrawn " + redrawn);
        checkHeld(g, n);
        assertEquals(n - dead.size(), g.seal().n);
    }

    @Test
    void theEntryIsAnOrdinaryNeighborOfTheSealedGraph() {
        int n = 800;
        GraphIndex g = build(n, 8);
        SealedGraph s = g.seal();
        // the same rows, sealed and inflated again: the lists are the lists, and a row's outside entry is among them
        GraphIndex back = GraphIndex.fromSealed(s);
        for (int i = 0; i < n; i++) {
            long[] a = g.layer0Of(idOf(i)), b = back.layer0Of(idOf(i));
            assertEquals(
                    new HashSet<>(Arrays.stream(a).boxed().toList()),
                    new HashSet<>(Arrays.stream(b).boxed().toList()));
        }
        // a graph that is grown from a sealed one with the setting gives the new rows the entry; a segment file does
        // not record the setting
        GraphIndex grown = GraphIndex.fromSealed(s, small(8));
        float[][] more = vectors(50, DIM, 12);
        for (int i = 0; i < 50; i++) grown.add(idOf(n + i), more[i]);
        for (int i = 0; i < 50; i++) assertTrue(grown.outsideTargetOf(idOf(n + i)) >= 0, "new row " + i);
        assertEquals(
                -1L, grown.outsideTargetOf(idOf(0)), "a row that came in sealed has none until a repair draws one");
    }

    @Test
    void searchesStillFindTheNearestRows() {
        int n = 1500;
        GraphIndex on = build(n, 8), off = build(n, 0);
        float[][] v = vectors(n, DIM, 11);
        for (int i = 0; i < 100; i += 7) {
            assertEquals(idOf(i), on.search(v[i], 1, null)[0].id());
            assertEquals(idOf(i), off.search(v[i], 1, null)[0].id());
        }
    }

    @Test
    void theSettingHasABoundAndOneEntryPerRowCostsFourBytes() {
        assertThrows(
                IllegalArgumentException.class,
                () -> GraphIndex.Params.defaults().withOutsideDraws(-1));
        assertThrows(
                IllegalArgumentException.class,
                () -> GraphIndex.Params.defaults().withOutsideDraws(GraphIndex.Params.MAX_OUTSIDE_DRAWS + 1));
        GraphIndex.Params.defaults().withOutsideDraws(GraphIndex.Params.MAX_OUTSIDE_DRAWS);
        assertTrue(build(300, 8).bytesHeld() > build(300, 0).bytesHeld());
    }

    // ---- the configuration ----

    @Test
    void theFingerprintHasTheSettingOnlyWhenItIsNotZero() {
        TieredIndex.Config base = TieredIndex.Config.defaults();
        // the text of a configuration without the setting is the text it had before the setting existed
        assertEquals(
                "tiervec-fingerprint=1;dim=8;metric=L2;idBytes=8;graph.M=16;graph.efConstruction=200;graph.alpha=1.0;graph.sq8=false;layer0=csr",
                base.fingerprint(8, Metric.L2).text());
        assertEquals(
                base.fingerprint(8, Metric.L2),
                base.withGraph(base.graph().withOutsideDraws(0)).fingerprint(8, Metric.L2));
        TieredIndex.Fingerprint on =
                base.withGraph(base.graph().withOutsideDraws(8)).fingerprint(8, Metric.L2);
        assertTrue(on.text().endsWith(";graph.sq8=false;graph.outsideDraws=8;layer0=csr"), on.text());
        assertNotEquals(base.fingerprint(8, Metric.L2), on);
        assertNotEquals(on, base.withGraph(base.graph().withOutsideDraws(4)).fingerprint(8, Metric.L2));
    }

    @Test
    void theSettingRoundTripsThroughTheMapForms() {
        TieredIndex.Config base = TieredIndex.Config.defaults();
        assertEquals("0", base.toMap().get("graph.outsideDraws"));
        TieredIndex.Config c = TieredIndex.Config.fromMap(Map.of("graph.outsideDraws", "8"));
        assertEquals(8, c.graph().outsideDraws());
        assertEquals("8", c.toMap().get("graph.outsideDraws"));
        assertEquals(c, TieredIndex.Config.fromMap(c.toMap()));
        assertEquals(c, TieredIndex.Config.fromStoredMap(c.toMap(), w -> {}));
        // a stored map of an older version has no such key: the default
        Map<String, String> old = new java.util.LinkedHashMap<>(c.toMap());
        old.remove("graph.outsideDraws");
        assertEquals(0, TieredIndex.Config.fromStoredMap(old, w -> {}).graph().outsideDraws());
        for (String bad : new String[] {"-1", "65", "eight", "1.5", ""}) {
            IllegalArgumentException e = assertThrows(
                    IllegalArgumentException.class,
                    () -> TieredIndex.Config.fromMap(Map.of("graph.outsideDraws", bad)),
                    bad);
            assertTrue(e.getMessage().contains("graph.outsideDraws"), e.getMessage());
        }
        // a search-time knob that changes in an open index keeps the setting
        assertEquals(
                8, ConfigMap.reconfigured(c, ConfigMap.EF_SEARCH, "50").graph().outsideDraws());
    }

    // ---- the tier ----

    private static TieredIndex.Config tierCfg(int draws) {
        return TierReopenTest.cfg()
                .withGraph(GraphIndex.Params.defaults().withEfConstruction(64).withOutsideDraws(draws));
    }

    @Test
    void aTierBuiltWithTheSettingSealsSearchesAndReopens(@TempDir Path dir) throws IOException {
        float[][] data = vectors(1200, DIM, 21);
        float[][] qs = vectors(50, DIM, 22);
        try (TieredIndex t = new TieredIndex(DIM, Metric.L2, tierCfg(8))) {
            for (int b = 0; b < 2; b++) {
                for (int i = b * 600; i < (b + 1) * 600; i++) t.add(idOf(i), data[i]);
                t.sealNow();
            }
            assertTrue(t.awaitIdle(60_000));
            assertEquals(2, t.segmentCount());
            t.checkpoint(dir);
            // the reopen takes the segments as they are: the setting is no part of a segment, and the results are the
            // same
            try (TieredIndex u = TieredIndex.open(dir, tierCfg(8));
                    TieredIndex w = TieredIndex.open(dir, tierCfg(0))) {
                assertEquals(t.size(), u.size());
                for (float[] q : qs) {
                    assertArrayEquals(t.search(q, 10, null), u.search(q, 10, null));
                    assertArrayEquals(t.search(q, 10, null), w.search(q, 10, null));
                }
                assertFalse(u.size() == 0);
            }
        }
    }
}
