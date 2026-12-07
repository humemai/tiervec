package com.humemai.vec;

/**
 * L2: memory-latency tricks available in Java, on top of the L1 layout.
 *  (a) software prefetch emulation: the unvisited neighbors of the expanded node are gathered first, and one float (lines = 1) or several floats
 *      spread over the vector (lines > 1, rung L2w) of every gathered vector are loaded, plus two ints of the neighbor row of the next candidate,
 *      BEFORE any distance is computed. The loads are independent, so the out-of-order core overlaps the cache misses. The sum is kept in a field so the
 *      JIT cannot drop the loads.
 *  (b) one batched distance call per expanded node (LadK.batch*, four vectors per pass, the query chunk loaded once).
 */
final class LadSearch2 extends LadBase {
    private final LadK k;
    private final int lines;
    private final int[] todo;
    private final float[] dd;
    private final String label;

    LadSearch2(LadGraph g, boolean scalar, int lines) {
        super(g);
        this.k = LadK.of(scalar); this.lines = Math.max(1, lines);
        this.todo = new int[g.stride]; this.dd = new float[g.stride];
        this.label = (this.lines > 1 ? "L2w/" : "L2/") + k.name();
    }

    @Override float pair(int row) {
        final float raw = l2 ? k.l2(q, g.vec, row * dim, dim) : k.dot(q, g.vec, row * dim, dim);
        return g.off + g.sign * raw;
    }

    @Override void beam0(int entry, float entryD, int ef) {
        final Heap cand = this.cand, res = this.res;
        cand.clear(); res.clear();
        final int[] nbr = g.nbr, stamp = this.stamp, todo = this.todo;
        final float[] vec = g.vec, dd = this.dd, q = this.q;
        final int gen = this.gen, stride = this.stride, dim = this.dim, lines = this.lines;
        final float sign = g.sign, off = g.off;
        stamp[entry] = gen;
        cand.push(entryD, entry);
        res.push(-entryD, entry);
        float t = 0f;
        while (cand.n > 0) {
            final float cd = cand.topKey();
            final int c = cand.topVal();
            cand.pop();
            if (res.n >= ef && cd > -res.topKey()) break;
            final int base = c * stride;
            int m = 0;
            for (int i = base + 1, e = base + 1 + nbr[base]; i < e; i++) {
                final int x = nbr[i];
                if (stamp[x] == gen) continue;
                stamp[x] = gen;
                todo[m++] = x;
                final int vo = x * dim;
                t += vec[vo];
                for (int l = 1; l < lines; l++) t += vec[vo + (int) ((long) l * dim / lines)];
            }
            if (cand.n > 0) {
                final int nb = cand.topVal() * stride;
                t += nbr[nb] + nbr[nb + (stride >> 1)];
            }
            if (m == 0) continue;
            if (l2) k.batchL2(q, vec, todo, m, dim, dd); else k.batchDot(q, vec, todo, m, dim, dd);
            for (int j = 0; j < m; j++) {
                final float d = off + sign * dd[j];
                if (res.n < ef || d < -res.topKey()) {
                    final int x = todo[j];
                    cand.push(d, x);
                    res.push(-d, x);
                    if (res.n > ef) res.pop();
                }
            }
        }
        sink += t;
        drain();
    }

    @Override public String label() { return label; }
}
