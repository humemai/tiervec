package com.humemai.vec;

import java.lang.foreign.Arena;
import java.lang.foreign.MemorySegment;
import java.lang.foreign.ValueLayout;

/**
 * L3: our own Java traversal, the distance kernel is C through the Java FFM API (java.lang.foreign).
 *  - batch == false (L3p, L3pn): the L1 loop; one downcall per distance (pair form: query, vector block, row, dim).
 *  - batch == true (L3b, L3bn): the L2 gather loop without the Java touches; one downcall per expanded node (N ids in, N distances out); the C batch
 *    prefetches the vectors itself.
 * The vector block is copied once to native memory in the constructor (not timed). The query is copied to native memory in onQuery (timed, it is
 * part of what the engine would pay). The neighbor rows stay in the Java int[]. Needs -Dladder.lib (see LadNative); ordinary or critical downcalls per
 * -Dladder.critical.
 */
final class LadSearch3 extends LadBase {
    private final boolean batch;
    private final Arena arena = Arena.ofShared();
    private final MemorySegment vecSeg, qSeg, idsSeg, outSeg;
    private final int[] todo;
    private final String label;

    LadSearch3(LadGraph g, boolean batch) {
        super(g);
        this.batch = batch;
        this.vecSeg = arena.allocate((long) g.vec.length * 4L, 64L);
        MemorySegment.copy(g.vec, 0, vecSeg, ValueLayout.JAVA_FLOAT, 0L, g.vec.length);
        this.qSeg = arena.allocate((long) g.dim * 4L, 64L);
        this.idsSeg = arena.allocate(4L * g.stride, 64L);
        this.outSeg = arena.allocate(4L * g.stride, 64L);
        this.todo = new int[g.stride];
        this.label = (batch ? "L3b/" : "L3p/") + (LadNative.FLAVOR_CODE == 1 ? "avx2" : "scalar") + (LadNative.CRITICAL_USED ? "/critical" : "/ordinary");
    }

    @Override void onQuery() { MemorySegment.copy(q, 0, qSeg, ValueLayout.JAVA_FLOAT, 0L, dim); }

    @Override float pair(int row) {
        calls++;
        try {
            final float raw = l2 ? (float) LadNative.L2P.invokeExact(qSeg, vecSeg, (long) row, dim)
                                 : (float) LadNative.DOTP.invokeExact(qSeg, vecSeg, (long) row, dim);
            return g.off + g.sign * raw;
        } catch (Throwable t) {
            throw new AssertionError(t);
        }
    }

    @Override void beam0(int entry, float entryD, int ef) {
        if (!batch) { beamPair(entry, entryD, ef); return; }
        final Heap cand = this.cand, res = this.res;
        cand.clear(); res.clear();
        final int[] nbr = g.nbr, stamp = this.stamp, todo = this.todo;
        final int gen = this.gen, stride = this.stride, dim = this.dim;
        final float sign = g.sign, off = g.off;
        stamp[entry] = gen;
        cand.push(entryD, entry);
        res.push(-entryD, entry);
        try {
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
                    idsSeg.setAtIndex(ValueLayout.JAVA_INT, (long) m, x);
                    todo[m++] = x;
                }
                if (m == 0) continue;
                calls++;
                if (l2) LadNative.L2B.invokeExact(qSeg, vecSeg, idsSeg, m, dim, outSeg);
                else LadNative.DOTB.invokeExact(qSeg, vecSeg, idsSeg, m, dim, outSeg);
                for (int j = 0; j < m; j++) {
                    final float d = off + sign * outSeg.getAtIndex(ValueLayout.JAVA_FLOAT, (long) j);
                    if (res.n < ef || d < -res.topKey()) {
                        final int x = todo[j];
                        cand.push(d, x);
                        res.push(-d, x);
                        if (res.n > ef) res.pop();
                    }
                }
            }
        } catch (Throwable t) {
            throw new AssertionError(t);
        }
        drain();
    }

    @Override public String label() { return label; }

    @Override public void close() { arena.close(); }
}
