package ai.humem.tiervec;

import java.lang.reflect.Field;
import java.util.ArrayList;
import java.util.HashSet;
import java.util.List;
import java.util.Random;
import java.util.Set;
import java.util.concurrent.atomic.AtomicInteger;

/** Smoke of the research switch of screen S22: invariants of the layer-0 lists after every consolidate of a small churn. */
final class OutsideSmoke {
    private static Object read(Object owner, String name) throws Exception {
        Field f = owner.getClass().getDeclaredField(name);
        f.setAccessible(true);
        return f.get(owner);
    }

    public static void main(String[] args) throws Exception {
        for (int draws : new int[] {0, 1, 8}) {
            GraphIndex g = new GraphIndex(16, Metric.COSINE);
            g.outsideDraws = draws;
            Random r = new Random(7);
            List<Long> ids = new ArrayList<>();
            long next = 0;
            int rounds = 0;
            for (int round = 0; round < 60; round++) {
                for (int i = 0; i < 200; i++) {
                    float[] v = new float[16];
                    int cluster = (round / 3) % 8;
                    for (int d = 0; d < 16; d++) v[d] = (float) (r.nextGaussian() * 0.2 + (d == cluster ? 2 : 0));
                    g.add(next, v);
                    ids.add(next++);
                }
                while (ids.size() > 1500) g.delete(ids.remove(r.nextInt(ids.size() / 2)));
                if (g.tombstoneCount() > 0.2 * g.size()) {
                    g.consolidate();
                    check(g, draws, round);
                    rounds++;
                }
            }
            if (g.size() != ids.size()) throw new AssertionError("size");
            for (int q = 0; q < 50; q++) {
                float[] v = new float[16];
                for (int d = 0; d < 16; d++) v[d] = (float) r.nextGaussian();
                if (g.search(v, 10, null).length != 10) throw new AssertionError("short");
                if (g.search(v, 10, id -> id % 3 == 0).length != 10) throw new AssertionError("short filtered");
            }
            SealedGraph sealed = g.seal();
            System.out.println("draws=" + draws + " ok after " + rounds + " consolidate checks, live=" + g.size() + " bytesPerRow=" + g.bytesHeld() / g.size()
                    + " sealed=" + (sealed != null));
        }
    }

    private static void check(GraphIndex g, int draws, int round) throws Exception {
        GraphIndex.Chunk[] cs = (GraphIndex.Chunk[]) read(g, "chunks");
        int n = ((AtomicInteger) read(g, "nextOrd")).get();
        int[] indeg = new int[n];
        long slots = 0, live = 0, over = 0, max = 0;
        for (int o = 0; o < n; o++) {
            GraphIndex.Chunk c = cs[o >>> GraphIndex.CHUNK_SHIFT];
            int off = o & GraphIndex.MASK;
            if (c.state[off] != GraphIndex.LIVE) continue;
            live++;
            int[] list = c.links[off][0];
            Set<Integer> seen = new HashSet<>();
            for (int v : list) {
                if (v == o) throw new AssertionError("self loop at " + o + " round " + round);
                if (!seen.add(v)) throw new AssertionError("duplicate in list of " + o + " round " + round);
                if (cs[v >>> GraphIndex.CHUNK_SHIFT].state[v & GraphIndex.MASK] != GraphIndex.LIVE) throw new AssertionError("entry that is not live, round " + round);
                indeg[v]++;
            }
            int out = c.outside == null ? -1 : c.outside[off];
            if ((draws > 0) != (c.outside != null)) throw new AssertionError("outside array");
            if (out >= 0) {
                slots++;
                if (!seen.contains(out)) throw new AssertionError("outside entry " + out + " not in the list of " + o + " round " + round);
            }
            int regular = list.length - (out >= 0 ? 1 : 0);
            if (regular > 32) over++;
            max = Math.max(max, list.length);
        }
        for (int o = 0; o < n; o++) {
            GraphIndex.Chunk c = cs[o >>> GraphIndex.CHUNK_SHIFT];
            int off = o & GraphIndex.MASK;
            if (c.state[off] == GraphIndex.LIVE && c.indeg[off] != indeg[o]) {
                throw new AssertionError("in-degree of " + o + " is " + c.indeg[off] + ", lists say " + indeg[o] + ", round " + round);
            }
        }
        // with 1 draw, a row whose drawn row is already a neighbor gets no entry (about one in a hundred here); with 8, next to none does
        long need = draws == 1 ? live * 95 / 100 : live - 2;
        if (draws > 0 && slots < need) throw new AssertionError("live " + live + " but only " + slots + " outside entries, round " + round);
        if (round % 15 == 0 || round > 56) System.out.println("  draws=" + draws + " round=" + round + " live=" + live + " slots=" + slots + " listsAboveCap=" + over + " longest=" + max);
    }
}
