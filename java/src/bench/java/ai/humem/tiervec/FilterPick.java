package ai.humem.tiervec;

import java.util.function.LongPredicate;

/**
 * A plan per query for a filtered search of a sealed segment, for the filter pick screen (docs/SCREEN-IDEAS.md, idea S13, issue #162): the
 * exact scan, the shipped walk or a filter-aware walk, chosen from what two samples of the filter see. Benchmark code: the library does not
 * use it. The rule and its constants are those that the document registered before this class was written.
 *
 * <ol>
 * <li>The share {@code s} is the share of passing rows among the live rows of the sample that {@link FilterPlan} takes. When the filter is
 * expected to allow at most {@code 20 * ef} live rows, {@code s} times their number, the scan answers.</li>
 * <li>Else the upper layers are searched, and {@code l} is the share of passing rows among the first 256 live rows reached breadth first on
 * layer 0 from the node where they end. Only the predicate is asked about these rows, no distance is computed. {@code c = l / s}.</li>
 * <li>{@code c} below 0.5: the scan. {@code c} at most 1.5: the filter-aware walk. Else: the shipped walk.</li>
 * </ol>
 *
 * <p>One instance is for one thread. It reads an fp32 graph only.
 */
final class FilterPick {

    enum Plan {
        WALK,
        SCAN,
        AWARE
    }

    /** the scan answers when it is expected to compare at most this many rows for each entry of the beam */
    static final int SCAN_ROWS_PER_EF = 20;
    /** the rows of the second sample, the nearest to the query that the graph reaches without a distance on layer 0 */
    static final int LOCAL = 256;
    static final double SCAN_BELOW = 0.5,
        AWARE_UP_TO = 1.5;
    private static final double PHI = 0.6180339887498949;

    /**
     * The hits, the plan, whether an exact scan answered, the share of the first sample and that of the second (NaN when it was not taken),
     * and the distance computations of the upper layers that the chosen plan computes again, so that the caller counts them once.
     */
    record Result(Hit[] hits, Plan plan, boolean scanned, double share, double local, long repeated) {}

    private final SealedGraph g;
    private final FilterWalk aware; // null: the shipped walk takes its place
    private final float[] scratch;
    private final int[] seen, queue;
    private int gen;
    private float[] q;

    FilterPick(SealedGraph g, FilterWalk aware) {
        if (g.codes != null && g.params.sq8()) throw new IllegalArgumentException("the plan reads fp32 graphs only");
        this.g = g;
        this.aware = aware;
        this.scratch = g.vectors.newScratch();
        this.seen = new int[g.n];
        this.queue = new int[g.n];
    }

    Result search(float[] query, int k, LongPredicate filter, int beam) {
        if (filter == null) throw new IllegalArgumentException("a plan needs a filter");
        if (query.length != g.dim) throw new IllegalArgumentException("dim");
        if (k <= 0 || g.n == 0) return new Result(new Hit[0], Plan.SCAN, false, Double.NaN, Double.NaN, 0);
        int ef = Math.max(beam, k);
        if (FilterPlan.smallByHint(filter, ef)) return scan(query, k, filter, Double.NaN, Double.NaN);
        double share = sampledShare(filter);
        if (share * g.size() <= (double) SCAN_ROWS_PER_EF * ef) return scan(query, k, filter, share, Double.NaN);
        q = query.clone();
        if (g.metric == Metric.COSINE) normalize(q);
        long before = DistanceCount.soFar();
        int entry = descend();
        long upper = DistanceCount.soFar() - before;
        double local = localShare(entry, filter);
        double correlation = local / share;
        if (correlation < SCAN_BELOW) return scan(query, k, filter, share, local);
        if (correlation <= AWARE_UP_TO && aware != null) {
            FilterWalk.Result r = aware.search(query, k, filter, ef);
            return new Result(r.hits(), Plan.AWARE, r.scanned(), share, local, upper);
        }
        long[] calls = new long[1];
        Hit[] hits = g.search(
            query,
            k,
            id -> {
                calls[0]++;
                return filter.test(id);
            },
            ef,
            0.0
        );
        // only a scan asks the predicate about every row (FilterScreen checks that a walk of this size cannot)
        return new Result(hits, Plan.WALK, calls[0] >= g.size(), share, local, upper);
    }

    private Result scan(float[] query, int k, LongPredicate filter, double share, double local) {
        return new Result(g.scan(query, k, filter, null), Plan.SCAN, true, share, local, 0);
    }

    /** the share of passing rows in the sample that {@link FilterPlan} takes */
    private double sampledShare(LongPredicate filter) {
        int sample = Math.min(FilterPlan.SAMPLE, g.n);
        int live = 0,
            pass = 0;
        for (int j = 0; j < sample; j++) {
            int o = sample == g.n ? j : Math.min(g.n - 1, (int) ((((j + 0.5) * PHI) % 1.0) * g.n));
            if (g.isDead(o)) continue;
            live++;
            if (filter.test(g.ids[o])) pass++;
        }
        // no live row in the sample says nothing: the share is then taken as 1, and the second sample decides
        return live == 0 ? 1.0 : pass / (double) live;
    }

    /** the node on layer 0 where the greedy descent of the upper layers ends, as {@link SealedGraph} searches them */
    private int descend() {
        int cur = g.entryRow;
        float curD = distance(cur);
        for (int l = g.maxLevel; l >= 1; l--) {
            for (boolean moved = true; moved; ) {
                moved = false;
                int b = g.upIdx[cur];
                if (b < 0) break;
                for (int i = g.upOff[b + l - 1]; i < g.upOff[b + l]; i++) {
                    int x = g.upEdges[i];
                    float dx = distance(x);
                    if (dx < curD) {
                        curD = dx;
                        cur = x;
                        moved = true;
                    }
                }
            }
        }
        return cur;
    }

    /** the share of passing rows among the first {@link #LOCAL} live rows reached breadth first on layer 0 from {@code entry} */
    private double localShare(int entry, LongPredicate filter) {
        if (++gen == 0) {
            java.util.Arrays.fill(seen, 0);
            gen = 1;
        }
        int head = 0,
            tail = 0,
            live = 0,
            pass = 0;
        seen[entry] = gen;
        queue[tail++] = entry;
        while (head < tail && live < LOCAL) {
            int c = queue[head++];
            if (!g.isDead(c)) {
                live++;
                if (filter.test(g.ids[c])) pass++;
            }
            for (int i = g.off0[c], e = g.off0[c + 1]; i < e; i++) {
                int x = g.edges0[i];
                if (seen[x] != gen) {
                    seen[x] = gen;
                    queue[tail++] = x;
                }
            }
        }
        return live == 0 ? 0.0 : pass / (double) live;
    }

    private float distance(int r) {
        if (g.metric == Metric.L2) return g.vectors.l2(q, r, scratch);
        float dot = g.vectors.dot(q, r, scratch);
        return g.metric == Metric.COSINE ? 1f - dot : -dot;
    }

    private static void normalize(float[] v) {
        double n = 0;
        for (float x : v) n += (double) x * x;
        if (n > 0) {
            float inv = (float) (1 / Math.sqrt(n));
            for (int i = 0; i < v.length; i++) v[i] *= inv;
        }
    }
}
