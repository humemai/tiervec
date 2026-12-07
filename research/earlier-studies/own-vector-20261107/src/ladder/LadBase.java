package com.humemai.vec;

import java.util.Arrays;

/** One rung of the ladder as the measurement loop sees it. search returns the top k, best first; ef is the beam width of layer 0. */
interface LadSearcher {
    Hit[] search(float[] q, int k, int ef);
    String label();
    /** native downcalls made so far (0 for the pure Java rungs) */
    default long downcalls() { return 0L; }
    default void close() {}
}

/** L0 and L0b: the existing code, called through its own API (GraphIndex mutable form, SealedGraph immutable form). */
final class LadL0 implements LadSearcher {
    private final GraphIndex g;
    private final SealedGraph s;
    private final String label;
    LadL0(GraphIndex g) { this.g = g; this.s = null; this.label = "L0"; }
    LadL0(SealedGraph s) { this.g = null; this.s = s; this.label = "L0b"; }
    @Override public Hit[] search(float[] q, int k, int ef) { return g != null ? g.search(q, k, null, ef) : s.search(q, k, null, ef); }
    @Override public String label() { return label; }
}

/**
 * Shared skeleton of the rungs L1 to L4 over a LadGraph: query preparation, greedy descent through the upper layers, the layer-0 beam (the
 * subclasses override beam0 or use the pair-kernel beam below), result collection. The algorithm, the stop rules and the heap tie rules are those of
 * SealedGraph.search (no allow-list, no soft deletes), so every rung returns the same ids as L0 up to float rounding of the distances.
 */
abstract class LadBase implements LadSearcher {
    final LadGraph g;
    final int n, dim, stride;
    final boolean l2;
    final Heap cand = new Heap(), res = new Heap();
    final int[] stamp;
    int gen;
    /** the prepared query (normalized for COSINE) */
    final float[] q;
    int[] outN = new int[512];
    float[] outD = new float[512];
    int outCount;
    long calls;
    float sink;

    LadBase(LadGraph g) {
        this.g = g; this.n = g.n; this.dim = g.dim; this.stride = g.stride; this.l2 = g.mode == GraphIndex.L2;
        this.stamp = new int[g.n]; this.q = new float[g.dim];
    }

    /** distance (smaller is closer) from the prepared query to a row */
    abstract float pair(int row);

    /** called once per query after the query is prepared (native rungs copy it to native memory) */
    void onQuery() {}

    @Override public long downcalls() { return calls; }

    final void prep(float[] in) {
        if (in.length != dim) throw new IllegalArgumentException("dim");
        System.arraycopy(in, 0, q, 0, dim);
        if (g.mode == GraphIndex.COS) {
            double nn = 0;
            for (int i = 0; i < dim; i++) nn += (double) q[i] * q[i];
            if (nn > 0) { final float inv = (float) (1 / Math.sqrt(nn)); for (int i = 0; i < dim; i++) q[i] *= inv; }
        }
    }

    @Override public Hit[] search(float[] in, int k, int ef) {
        if (k <= 0 || n == 0) return new Hit[0];
        ef = Math.max(ef, k);
        prep(in);
        onQuery();
        int cur = g.entry;
        float curD = pair(cur);
        for (int l = g.maxLevel; l >= 1; l--) {
            for (boolean moved = true; moved; ) {
                moved = false;
                final int b = g.upIdx[cur];
                if (b < 0) break;
                for (int i = g.upOff[b + l - 1]; i < g.upOff[b + l]; i++) {
                    final int x = g.upEdges[i];
                    final float d = pair(x);
                    if (d < curD) { curD = d; cur = x; moved = true; }
                }
            }
        }
        if (++gen == 0) { Arrays.fill(stamp, 0); gen = 1; }
        beam0(cur, curD, ef);
        return collect(k);
    }

    /** layer-0 beam; the default is the pair-kernel loop of L1 (also used by L3p) */
    void beam0(int entry, float entryD, int ef) { beamPair(entry, entryD, ef); }

    final void beamPair(int entry, float entryD, int ef) {
        final Heap cand = this.cand, res = this.res;
        cand.clear(); res.clear();
        final int[] nbr = g.nbr, stamp = this.stamp;
        final int gen = this.gen, stride = this.stride;
        stamp[entry] = gen;
        cand.push(entryD, entry);
        res.push(-entryD, entry);
        while (cand.n > 0) {
            final float cd = cand.topKey();
            final int c = cand.topVal();
            cand.pop();
            if (res.n >= ef && cd > -res.topKey()) break;
            final int base = c * stride;
            for (int i = base + 1, e = base + 1 + nbr[base]; i < e; i++) {
                final int x = nbr[i];
                if (stamp[x] == gen) continue;
                stamp[x] = gen;
                final float d = pair(x);
                if (res.n < ef || d < -res.topKey()) {
                    cand.push(d, x);
                    res.push(-d, x);
                    if (res.n > ef) res.pop();
                }
            }
        }
        drain();
    }

    /** move the result heap into outN and outD, ascending distance */
    final void drain() {
        final int m = res.n;
        if (outN.length < m) { outN = new int[m * 2]; outD = new float[m * 2]; }
        outCount = m;
        for (int i = m - 1; i >= 0; i--) { outD[i] = -res.topKey(); outN[i] = res.topVal(); res.pop(); }
    }

    final Hit[] collect(int k) {
        final int m = Math.min(k, outCount);
        final Hit[] out = new Hit[m];
        for (int i = 0; i < m; i++) out[i] = new Hit(g.ids[outN[i]], g.mode == GraphIndex.COS ? 1f - outD[i] : -outD[i]);
        return out;
    }
}

/** L1: packed layout, Java pair kernels (vector or scalar twin), the L0 traversal. */
final class LadSearch1 extends LadBase {
    private final LadK k;
    private final String label;
    LadSearch1(LadGraph g, boolean scalar) { super(g); this.k = LadK.of(scalar); this.label = "L1/" + k.name(); }
    @Override float pair(int row) {
        final float raw = l2 ? k.l2(q, g.vec, row * dim, dim) : k.dot(q, g.vec, row * dim, dim);
        return g.off + g.sign * raw;
    }
    @Override public String label() { return label; }
}
