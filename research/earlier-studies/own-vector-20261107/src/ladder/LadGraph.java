package com.humemai.vec;

import java.io.IOException;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.nio.channels.FileChannel;
import java.nio.file.Path;
import java.nio.file.StandardOpenOption;
import java.util.Arrays;

/**
 * Rung L1 layout: the packed form of a sealed graph. One float[] block with every vector (shared with the SealedGraph, not copied), one int[] of
 * fixed-stride neighbor rows for layer 0 (row r starts at r * stride: slot 0 is the neighbor count, then up to deg0 neighbor rows), no per-node
 * arrays. The upper layers keep the sealed CSR form (they hold about 1/16 of the nodes and a handful of reads per query).
 * File format (little endian): header of 11 ints (magic, version, n, dim, deg0, entry, maxLevel, mode, len(upIdx), len(upOff), len(upEdges)),
 * then ids (long), nbr (int), upIdx, upOff, upEdges (int), vec (float).
 */
final class LadGraph {
    static final int MAGIC = 0x4C414447, VERSION = 1;
    final int n, dim, deg0, stride, entry, maxLevel, mode;
    /** distance = off + sign * raw, raw = squared L2 (mode L2) or dot product (COS and DOT) */
    final float sign, off;
    final float[] vec;
    final int[] nbr;
    final long[] ids;
    final int[] upIdx, upOff, upEdges;

    LadGraph(int n, int dim, int deg0, int entry, int maxLevel, int mode, float[] vec, int[] nbr, long[] ids, int[] upIdx, int[] upOff, int[] upEdges) {
        this.n = n; this.dim = dim; this.deg0 = deg0; this.stride = deg0 + 1; this.entry = entry; this.maxLevel = maxLevel; this.mode = mode;
        this.vec = vec; this.nbr = nbr; this.ids = ids; this.upIdx = upIdx; this.upOff = upOff; this.upEdges = upEdges;
        this.sign = mode == GraphIndex.L2 ? 1f : -1f;
        this.off = mode == GraphIndex.COS ? 1f : 0f;
    }

    /** Pack a sealed graph. The vector block is shared with sg (no copy). Row numbers are the sealed rows. */
    static LadGraph from(SealedGraph sg) {
        final int n = sg.n;
        int deg0 = 1;
        for (int r = 0; r < n; r++) deg0 = Math.max(deg0, sg.off0[r + 1] - sg.off0[r]);
        final int stride = deg0 + 1;
        if ((long) n * stride >= Integer.MAX_VALUE) throw new IllegalStateException("neighbor array too large");
        final int[] nbr = new int[n * stride];
        for (int r = 0; r < n; r++) {
            final int base = r * stride, from = sg.off0[r], cnt = sg.off0[r + 1] - from;
            nbr[base] = cnt;
            System.arraycopy(sg.edges0, from, nbr, base + 1, cnt);
        }
        final int mode = sg.metric == Metric.L2 ? GraphIndex.L2 : sg.metric == Metric.COSINE ? GraphIndex.COS : GraphIndex.DOT;
        return new LadGraph(n, sg.dim, deg0, sg.entryRow, sg.maxLevel, mode, sg.vec, nbr, sg.ids, sg.upIdx, sg.upOff, sg.upEdges);
    }

    /** hash of the layer-0 lists, the entry and the shape: two JVMs that built the same graph print the same value */
    long fingerprint() {
        long h = 0xcbf29ce484222325L;
        h = (h ^ n) * 0x100000001b3L; h = (h ^ dim) * 0x100000001b3L; h = (h ^ entry) * 0x100000001b3L; h = (h ^ maxLevel) * 0x100000001b3L;
        for (int x : nbr) h = (h ^ x) * 0x100000001b3L;
        for (int x : upEdges) h = (h ^ x) * 0x100000001b3L;
        return h;
    }

    boolean sameAs(LadGraph o) {
        return n == o.n && dim == o.dim && deg0 == o.deg0 && entry == o.entry && maxLevel == o.maxLevel && mode == o.mode
            && Arrays.equals(vec, o.vec) && Arrays.equals(nbr, o.nbr) && Arrays.equals(ids, o.ids)
            && Arrays.equals(upIdx, o.upIdx) && Arrays.equals(upOff, o.upOff) && Arrays.equals(upEdges, o.upEdges);
    }

    void write(Path p) throws IOException {
        try (FileChannel ch = FileChannel.open(p, StandardOpenOption.WRITE, StandardOpenOption.CREATE, StandardOpenOption.TRUNCATE_EXISTING)) {
            final ByteBuffer h = ByteBuffer.allocate(44).order(ByteOrder.LITTLE_ENDIAN);
            h.putInt(MAGIC).putInt(VERSION).putInt(n).putInt(dim).putInt(deg0).putInt(entry).putInt(maxLevel).putInt(mode)
                .putInt(upIdx.length).putInt(upOff.length).putInt(upEdges.length);
            h.flip();
            writeFully(ch, h);
            putLongs(ch, ids); putInts(ch, nbr); putInts(ch, upIdx); putInts(ch, upOff); putInts(ch, upEdges); putFloats(ch, vec);
        }
    }

    static LadGraph read(Path p) throws IOException {
        try (FileChannel ch = FileChannel.open(p, StandardOpenOption.READ)) {
            final ByteBuffer h = ByteBuffer.allocate(44).order(ByteOrder.LITTLE_ENDIAN);
            readFully(ch, h);
            h.flip();
            if (h.getInt() != MAGIC) throw new IOException("bad magic in " + p);
            if (h.getInt() != VERSION) throw new IOException("bad version in " + p);
            final int n = h.getInt(), dim = h.getInt(), deg0 = h.getInt(), entry = h.getInt(), maxLevel = h.getInt(), mode = h.getInt();
            final int lIdx = h.getInt(), lOff = h.getInt(), lEdges = h.getInt();
            final long[] ids = new long[n]; getLongs(ch, ids);
            final int[] nbr = new int[n * (deg0 + 1)]; getInts(ch, nbr);
            final int[] upIdx = new int[lIdx]; getInts(ch, upIdx);
            final int[] upOff = new int[lOff]; getInts(ch, upOff);
            final int[] upEdges = new int[lEdges]; getInts(ch, upEdges);
            final float[] vec = new float[n * dim]; getFloats(ch, vec);
            return new LadGraph(n, dim, deg0, entry, maxLevel, mode, vec, nbr, ids, upIdx, upOff, upEdges);
        }
    }

    // ---- block I/O, 4 MB at a time
    private static final int BLOCK_BYTES = 4 << 20;

    private static void writeFully(FileChannel ch, ByteBuffer b) throws IOException { while (b.hasRemaining()) ch.write(b); }

    private static void readFully(FileChannel ch, ByteBuffer b) throws IOException {
        while (b.hasRemaining()) if (ch.read(b) < 0) throw new IOException("short file");
    }

    private static void putFloats(FileChannel ch, float[] a) throws IOException {
        final ByteBuffer b = ByteBuffer.allocate(BLOCK_BYTES).order(ByteOrder.LITTLE_ENDIAN);
        final int per = BLOCK_BYTES / 4;
        for (int i = 0; i < a.length; ) {
            final int m = Math.min(per, a.length - i);
            b.clear(); b.asFloatBuffer().put(a, i, m); b.limit(m * 4); writeFully(ch, b); i += m;
        }
    }

    private static void putInts(FileChannel ch, int[] a) throws IOException {
        final ByteBuffer b = ByteBuffer.allocate(BLOCK_BYTES).order(ByteOrder.LITTLE_ENDIAN);
        final int per = BLOCK_BYTES / 4;
        for (int i = 0; i < a.length; ) {
            final int m = Math.min(per, a.length - i);
            b.clear(); b.asIntBuffer().put(a, i, m); b.limit(m * 4); writeFully(ch, b); i += m;
        }
    }

    private static void putLongs(FileChannel ch, long[] a) throws IOException {
        final ByteBuffer b = ByteBuffer.allocate(BLOCK_BYTES).order(ByteOrder.LITTLE_ENDIAN);
        final int per = BLOCK_BYTES / 8;
        for (int i = 0; i < a.length; ) {
            final int m = Math.min(per, a.length - i);
            b.clear(); b.asLongBuffer().put(a, i, m); b.limit(m * 8); writeFully(ch, b); i += m;
        }
    }

    private static void getFloats(FileChannel ch, float[] a) throws IOException {
        final ByteBuffer b = ByteBuffer.allocate(BLOCK_BYTES).order(ByteOrder.LITTLE_ENDIAN);
        final int per = BLOCK_BYTES / 4;
        for (int i = 0; i < a.length; ) {
            final int m = Math.min(per, a.length - i);
            b.clear(); b.limit(m * 4); readFully(ch, b); b.flip(); b.asFloatBuffer().get(a, i, m); i += m;
        }
    }

    private static void getInts(FileChannel ch, int[] a) throws IOException {
        final ByteBuffer b = ByteBuffer.allocate(BLOCK_BYTES).order(ByteOrder.LITTLE_ENDIAN);
        final int per = BLOCK_BYTES / 4;
        for (int i = 0; i < a.length; ) {
            final int m = Math.min(per, a.length - i);
            b.clear(); b.limit(m * 4); readFully(ch, b); b.flip(); b.asIntBuffer().get(a, i, m); i += m;
        }
    }

    private static void getLongs(FileChannel ch, long[] a) throws IOException {
        final ByteBuffer b = ByteBuffer.allocate(BLOCK_BYTES).order(ByteOrder.LITTLE_ENDIAN);
        final int per = BLOCK_BYTES / 8;
        for (int i = 0; i < a.length; ) {
            final int m = Math.min(per, a.length - i);
            b.clear(); b.limit(m * 8); readFully(ch, b); b.flip(); b.asLongBuffer().get(a, i, m); i += m;
        }
    }
}
