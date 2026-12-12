package ai.humem.tiervec;

import java.util.Arrays;
import java.util.function.LongPredicate;

/**
 * The filtered search of a sealed segment with the fallback rule that the library had before idea S15 (docs/SCREEN-IDEAS.md, issue #209), the
 * arm {@code walk-ef} of the filter screen: when the budget stops the walk, the exact scan follows only if the walk has collected fewer than
 * {@code ef} rows, and otherwise the rows that the walk holds are returned. Benchmark code: a copy of the search of {@link SealedGraph} with
 * {@code filterScanBelow} 0, so that the rule stays measurable beside the library. One instance is for one thread. It reads an fp32 graph only.
 */
final class FilterWalkEf {

    /** the hits, whether an exact scan answered, and whether the budget stopped the walk */
    record Result(Hit[] hits, boolean scanned, boolean pastBudget) {}

    private final SealedGraph g;
    private final float[] scratch;
    private final Heap cand = new Heap(),
        res = new Heap();
    private final int[] seen;
    private int gen;
    private float[] q;

    FilterWalkEf(SealedGraph g) {
        if (g.codes != null && g.params.sq8()) throw new IllegalArgumentException("the walk of before reads fp32 graphs only");
        this.g = g;
        this.scratch = g.vectors.newScratch();
        this.seen = new int[g.n];
    }

    Result search(float[] query, int k, LongPredicate filter, int beam) {
        if (filter == null) throw new IllegalArgumentException("a filtered walk needs a filter");
        if (query.length != g.dim) throw new IllegalArgumentException("dim");
        if (k <= 0 || g.n == 0) return new Result(new Hit[0], false, false);
        int ef = Math.max(beam, k);
        if (FilterPlan.smallByHint(filter, ef)) return new Result(g.scan(query, k, filter, null), true, false);
        q = query.clone();
        if (g.metric == Metric.COSINE) normalize(q);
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
        boolean past = walk(cur, curD, ef, filter);
        if (past && res.n < ef) return new Result(g.scan(query, k, filter, null), true, true);
        return new Result(nearest(k), false, past);
    }

    /** the walk of layer 0 into {@link #res}; true when the budget stopped it */
    private boolean walk(int entry, float entryDist, int ef, LongPredicate filter) {
        if (++gen == 0) {
            Arrays.fill(seen, 0);
            gen = 1;
        }
        cand.clear();
        res.clear();
        int budget = Math.max(50 * ef, g.n / 20),
            visited = 0;
        seen[entry] = gen;
        cand.push(entryDist, entry);
        if (!g.isDead(entry) && filter.test(g.ids[entry])) res.push(-entryDist, entry);
        while (cand.n > 0) {
            float cd = cand.topKey();
            int c = cand.topVal();
            cand.pop();
            if (res.n >= ef && cd > -res.topKey()) break;
            if (visited > budget) return true;
            for (int i = g.off0[c], e = g.off0[c + 1]; i < e; i++) {
                int x = g.edges0[i];
                if (seen[x] == gen) continue;
                seen[x] = gen;
                visited++;
                float d = distance(x);
                if (res.n < ef || d < -res.topKey()) {
                    cand.push(d, x);
                    if (!g.isDead(x) && filter.test(g.ids[x])) {
                        res.push(-d, x);
                        if (res.n > ef) res.pop();
                    }
                }
            }
        }
        return false;
    }

    /** the {@code k} nearest of the collected rows, best first; empties {@link #res} */
    private Hit[] nearest(int k) {
        int m = res.n;
        int[] rows = new int[m];
        float[] d = new float[m];
        for (int i = m - 1; i >= 0; i--) {
            d[i] = -res.topKey();
            rows[i] = res.topVal();
            res.pop();
        }
        Hit[] out = new Hit[Math.min(k, m)];
        int c = 0;
        for (int i = 0; i < m && c < k; i++) {
            if (g.isDead(rows[i])) continue;
            out[c++] = new Hit(g.ids[rows[i]], g.metric == Metric.COSINE ? 1f - d[i] : -d[i]);
        }
        return c == out.length ? out : Arrays.copyOf(out, c);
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
