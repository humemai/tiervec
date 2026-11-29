package ai.humem.tiervec;

/**
 * Single-thread search of a tier that receives no writes (study snap163, tiervec#163, PREREG.md). One JVM builds a tier in one of four states,
 * checks the layout, and measures the search on it. p.state: clean-empty, clean-tail, hidden-empty, hidden-tail.
 *
 * <p>Setup (not timed): p.segs segments of p.seg_rows rows, each sealed by sealNow with one build thread (so the graphs are the same in every
 * run); in the hidden states one row in p.hide_every of every segment is then deleted; in the tail states p.tail_rows new rows are then added and
 * stay in the tail. Automatic seals are off (tail limit far above the rows, no seal by age), and no merge is due (fewer segments than
 * maxSegments, and a hidden share below deadFraction). Both are checked through stats() before and after the searches.
 */
public final class TierSearch {
    public static void main(String[] args) throws Exception {
        String state = System.getProperty("p.state", "clean-empty");
        int segs = Integer.getInteger("p.segs", 5), segRows = Integer.getInteger("p.seg_rows", 2000);
        int hideEvery = Integer.getInteger("p.hide_every", 10), tailSetting = Integer.getInteger("p.tail_rows", 1999);
        int nq = Integer.getInteger("p.queries", 1000), warm = Integer.getInteger("p.warm_passes", 10), passes = Integer.getInteger("p.timed_passes", 10);
        int dim = 128, k = 10, ef = GraphIndex.Params.defaults().efSearch();
        if (!state.matches("(clean|hidden)-(empty|tail)")) throw new IllegalArgumentException("state " + state);
        boolean hide = state.startsWith("hidden");
        int tailRows = state.endsWith("-tail") ? tailSetting : 0;

        System.out.println(Common.ident(TieredIndex.class));
        System.out.println("PARAMS state=" + state + " segs=" + segs + " seg_rows=" + segRows + " hide_every=" + hideEvery + " tail_rows=" + tailSetting
            + " queries=" + nq + " warm_passes=" + warm + " timed_passes=" + passes + " k=" + k + " ef=" + ef + " dim=" + dim);

        Common.Gen g = new Common.Gen(dim, 23, 100);
        // tailLimit 1,000,000 and tailAgeMs 0: no seal but the calls below; the other values are the defaults, with one build thread
        TieredIndex.Config cfg = new TieredIndex.Config(1_000_000, 0L, 1000, 8, 4, 0.3, 50_000, 4, Quant.NONE, GraphIndex.Params.defaults(), 1);
        long sink = 0;
        try (TieredIndex t = new TieredIndex(dim, Metric.COSINE, cfg)) {
            long id = 0;
            for (int s = 0; s < segs; s++) {
                for (int i = 0; i < segRows; i++, id++) t.add(id, g.vec(id));
                t.sealNow();
            }
            int hidden = 0;
            if (hide) {
                for (int s = 0; s < segs; s++) {
                    for (int i = 3; i < segRows; i += hideEvery) {
                        if (!t.delete((long) s * segRows + i)) throw new IllegalStateException("delete found no row");
                        hidden++;
                    }
                }
            }
            for (int j = 0; j < tailRows; j++, id++) t.add(id, g.vec(id));
            if (!t.awaitIdle(60_000L)) throw new IllegalStateException("the tier did not become idle");
            state(t, "before");
            float[][] qs = new float[nq][];
            for (int i = 0; i < nq; i++) qs[i] = g.vec(Common.QUERY_BASE + i);
            System.gc();
            sink = Common.search(q -> t.search(q, k, null), qs, warm, passes);
            state(t, "after");
            if (t.lastError() != null) throw new IllegalStateException("the tier reports an error", t.lastError());
            System.out.println("INFO tier_bytes_held=" + t.stats().bytesHeld() + " hidden_deleted=" + hidden);
        }
        System.out.println("SINK " + sink);
        System.out.println("END ok");
    }

    private static void state(TieredIndex t, String when) {
        TieredIndex.Stats s = t.stats();
        StringBuilder sizes = new StringBuilder();
        for (int n : t.segmentSizes()) {
            if (sizes.length() > 0) sizes.append(',');
            sizes.append(n);
        }
        System.out.println("STATE when=" + when + " segments=" + s.segments() + " seg_sizes=" + sizes + " tail=" + s.tailSize() + " hidden=" + s.floorEntries()
            + " live=" + s.live() + " seals=" + s.seals() + " merges=" + s.merges() + " failures=" + s.failures());
    }
}
