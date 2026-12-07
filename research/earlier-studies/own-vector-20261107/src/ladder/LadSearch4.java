package com.humemai.vec;

import java.lang.foreign.Arena;
import java.lang.foreign.MemorySegment;
import java.lang.foreign.ValueLayout;

/**
 * L4 control: the whole search (upper-layer descent, layer-0 beam with the gather-and-batch structure of L3b, the heap tie rules of Heap) runs in C
 * (lad_search in ladder.c) over native copies of the same arrays. ONE ordinary downcall per query. What is left between L4 and hnswlib is not Java
 * (graph, algorithm, layout differences), what is between the best Java rung and L4 is the price of running this loop on the JVM.
 * The native copies are made in the constructor (not timed); the query copy and the result read-back are timed.
 */
final class LadSearch4 extends LadBase {
    private final Arena arena = Arena.ofShared();
    private final MemorySegment vecSeg, nbrSeg, upIdxSeg, upOffSeg, upEdgesSeg, qSeg, outIdSeg, outDSeg, ctx;
    private final int maxEf;
    private final String label;

    LadSearch4(LadGraph g, int maxEf) {
        super(g);
        this.maxEf = maxEf;
        this.vecSeg = arena.allocate((long) g.vec.length * 4L, 64L);
        MemorySegment.copy(g.vec, 0, vecSeg, ValueLayout.JAVA_FLOAT, 0L, g.vec.length);
        this.nbrSeg = ints(g.nbr);
        this.upIdxSeg = ints(g.upIdx);
        this.upOffSeg = ints(g.upOff);
        this.upEdgesSeg = ints(g.upEdges);
        this.qSeg = arena.allocate((long) g.dim * 4L, 64L);
        this.outIdSeg = arena.allocate(4L * (maxEf + 2), 64L);
        this.outDSeg = arena.allocate(4L * (maxEf + 2), 64L);
        try {
            this.ctx = (MemorySegment) LadNative.CTX_NEW.invokeExact(vecSeg, nbrSeg, upIdxSeg, upOffSeg, upEdgesSeg,
                g.n, g.dim, g.stride, g.entry, g.maxLevel, g.mode, maxEf);
        } catch (Throwable t) {
            throw new AssertionError(t);
        }
        if (ctx.address() == 0L) throw new IllegalStateException("lad_ctx_new failed (out of memory or stride above 1024)");
        this.label = "L4/" + (LadNative.FLAVOR_CODE == 1 ? "avx2" : "scalar");
    }

    private MemorySegment ints(int[] a) {
        final MemorySegment s = arena.allocate(Math.max(4L, 4L * a.length), 64L);
        if (a.length > 0) MemorySegment.copy(a, 0, s, ValueLayout.JAVA_INT, 0L, a.length);
        return s;
    }

    @Override float pair(int row) { throw new UnsupportedOperationException("L4 searches in C"); }

    @Override void beam0(int entry, float entryD, int ef) { throw new UnsupportedOperationException("L4 searches in C"); }

    @Override public Hit[] search(float[] in, int k, int ef) {
        if (k <= 0 || n == 0) return new Hit[0];
        ef = Math.max(ef, k);
        if (ef > maxEf) throw new IllegalArgumentException("ef " + ef + " above maxEf " + maxEf);
        prep(in);
        MemorySegment.copy(q, 0, qSeg, ValueLayout.JAVA_FLOAT, 0L, dim);
        final int m;
        try {
            m = (int) LadNative.SEARCH.invokeExact(ctx, qSeg, ef, outIdSeg, outDSeg);
        } catch (Throwable t) {
            throw new AssertionError(t);
        }
        calls++;
        if (outN.length < m) { outN = new int[m * 2]; outD = new float[m * 2]; }
        for (int i = 0; i < m; i++) {
            outN[i] = outIdSeg.getAtIndex(ValueLayout.JAVA_INT, (long) i);
            outD[i] = outDSeg.getAtIndex(ValueLayout.JAVA_FLOAT, (long) i);
        }
        outCount = m;
        return collect(k);
    }

    @Override public String label() { return label; }

    @Override public void close() {
        try { LadNative.CTX_FREE.invokeExact(ctx); } catch (Throwable t) { throw new AssertionError(t); }
        arena.close();
    }
}
