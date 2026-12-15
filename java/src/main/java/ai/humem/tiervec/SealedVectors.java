package ai.humem.tiervec;

import java.io.IOException;
import java.nio.ByteOrder;
import java.nio.FloatBuffer;
import java.nio.ShortBuffer;
import java.nio.channels.FileChannel;
import java.util.Arrays;

/**
 * The vectors of a sealed segment (section VEC in docs/SEGMENT-FORMAT.md): rows of {@code dim} floats, one after the other, never changed
 * after construction. {@link SealedGraph} reaches them only through this. {@link SegmentWriter} takes them from this, and the tier's merge
 * and {@link GraphIndex#fromSealed} read rows through the graph. There are two implementations for a segment: {@link OnHeap}, the default,
 * and {@link Mapped}, which leaves the section in the segment file ({@link TieredIndex.VectorStorage#MAPPED}, #27). {@link Blocks} lasts
 * only while a build writes its file. The other sections of a segment are heap arrays of {@code SealedGraph} and do not go through this.
 *
 * <p>An implementation is safe for concurrent readers. A row index is 0 until the number of rows; the callers keep it in range. A distance
 * can need a scratch array: each thread takes its own from {@link #newScratch} and passes it to every distance it asks for.
 */
interface SealedVectors {
    /** squared L2 distance between the query (its first {@code dim} floats) and a row; {@code scratch} is what {@link #newScratch} gave this thread */
    float l2(float[] q, int row, float[] scratch);

    /** dot product of the query (its first {@code dim} floats) and a row; {@code scratch} is what {@link #newScratch} gave this thread */
    float dot(float[] q, int row, float[] scratch);

    /** a new array for the distances of one thread, which no other thread may use at the same time, or null when the distances need none */
    float[] newScratch();

    /** copies a row into {@code dst} from index {@code dstOff} on, without allocating */
    void copy(int row, float[] dst, int dstOff);

    /** a new array that holds a row */
    float[] row(int row);

    /** the number of floats, rows times {@code dim} */
    int length();

    /** puts {@code count} floats, from index {@code from} counted over all rows, at the position of {@code dst} */
    void put(FloatBuffer dst, int from, int count);

    /**
     * puts {@code count} elements, from index {@code from} counted over all rows, at the position of {@code dst} as fp16 bit patterns (section
     * VEC16): each float rounded to the nearest fp16, ties to even. {@link Half} overrides it with its stored bits.
     */
    default void putHalf(ShortBuffer dst, int from, int count) {
        final FloatBuffer tmp = FloatBuffer.allocate(count);
        put(tmp, from, count);
        tmp.flip();
        while (tmp.hasRemaining()) dst.put(Float.floatToFloat16(tmp.get()));
    }

    /** heap bytes that the vectors hold (the scratch arrays of the threads are not counted) */
    long heapBytes();

    /**
     * The fp16 copy ({@code Params.fp16}, section VEC16, #568): the rows as fp16 bit patterns in several heap arrays, each of {@link #rowsPerChunk}
     * rows (a power of two), the last one shorter, none of them humongous (as in {@link OnHeap}). Each read widens the row to fp32, exactly, into
     * the scratch array of the thread (a distance) or into the array that the caller gives. Never mapped.
     */
    final class Half implements SealedVectors {

        private final short[][] chunks;
        private final int dim, shift, mask, length;

        private Half(int rows, int dim) {
            this.dim = dim;
            this.shift = Integer.numberOfTrailingZeros(rowsPerChunk(dim));
            this.mask = (1 << shift) - 1;
            this.length = rows * dim;
            this.chunks = new short[(int) (((long) rows + mask) >>> shift)][];
            for (int i = 0; i < chunks.length; i++) chunks[i] = new short[Math.min(mask + 1, rows - (i << shift)) * dim];
        }

        /** the rows of one array: the largest power of two of rows that fit {@link OnHeap#CHUNK_BYTES}, and one row at least */
        static int rowsPerChunk(int dim) {
            return Integer.highestOneBit(Math.max(1, OnHeap.CHUNK_BYTES / (2 * dim)));
        }

        /** {@code rows} rows of zeros; the builder fills them with {@link #set} before it shares the object, and nothing writes after that */
        static Half allocate(int rows, int dim) {
            return new Half(rows, dim);
        }

        /** writes a row from {@code src} at index {@code srcOff}, rounded to fp16; only while the builder owns this object */
        void set(int row, float[] src, int srcOff) {
            final short[] a = chunks[row >>> shift];
            final int at = (row & mask) * dim;
            for (int j = 0; j < dim; j++) a[at + j] = Float.floatToFloat16(src[srcOff + j]);
        }

        /** the array that holds the rows from {@code i << shift} on, for the reader that fills them from a file */
        short[] chunk(int i) {
            return chunks[i];
        }

        int chunks() {
            return chunks.length;
        }

        private float[] load(int row, float[] scratch) {
            copy(row, scratch, 0);
            return scratch;
        }

        @Override
        public float l2(float[] q, int row, float[] scratch) {
            return Kern.l2(q, 0, load(row, scratch), 0, dim);
        }

        @Override
        public float dot(float[] q, int row, float[] scratch) {
            return Kern.dot(q, 0, load(row, scratch), 0, dim);
        }

        @Override
        public float[] newScratch() {
            return new float[dim];
        }

        @Override
        public void copy(int row, float[] dst, int dstOff) {
            final short[] a = chunks[row >>> shift];
            final int at = (row & mask) * dim;
            for (int j = 0; j < dim; j++) dst[dstOff + j] = Float.float16ToFloat(a[at + j]);
        }

        @Override
        public float[] row(int row) {
            float[] r = new float[dim];
            copy(row, r, 0);
            return r;
        }

        @Override
        public int length() {
            return length;
        }

        @Override
        public void put(FloatBuffer dst, int from, int count) {
            final int perChunk = (mask + 1) * dim;
            for (int at = from, end = from + count; at < end; ) {
                final int in = at % perChunk;
                final int k = Math.min(end - at, perChunk - in);
                final short[] a = chunks[at / perChunk];
                for (int j = 0; j < k; j++) dst.put(Float.float16ToFloat(a[in + j]));
                at += k;
            }
        }

        @Override
        public void putHalf(ShortBuffer dst, int from, int count) {
            final int perChunk = (mask + 1) * dim;
            for (int at = from, end = from + count; at < end; ) {
                final int in = at % perChunk;
                final int k = Math.min(end - at, perChunk - in);
                dst.put(chunks[at / perChunk], in, k);
                at += k;
            }
        }

        @Override
        public long heapBytes() {
            return 2L * length;
        }
    }

    /**
     * The codes-only mode ({@code Params.sq8Only}, #562): a segment keeps no full-precision vector. A row is decoded from the SQ8 codes of the
     * segment, {@code base + delta * code}, so a distance of this class is the code distance of the walk, to the last bit of the float
     * arithmetic of the decode. The arrays belong to the segment ({@link SealedGraph}) and are counted there, so this class holds no heap of
     * its own. Never mapped, never written to a file.
     */
    final class Codes implements SealedVectors {

        private final byte[] codes;
        private final float[] base, delta;
        private final int dim, length;

        Codes(byte[] codes, float[] base, float[] delta, int rows, int dim) {
            this.codes = codes;
            this.base = base;
            this.delta = delta;
            this.dim = dim;
            this.length = rows * dim;
        }

        private float[] load(int row, float[] scratch) {
            copy(row, scratch, 0);
            return scratch;
        }

        @Override
        public float l2(float[] q, int row, float[] scratch) {
            return Kern.l2(q, 0, load(row, scratch), 0, dim);
        }

        @Override
        public float dot(float[] q, int row, float[] scratch) {
            return Kern.dot(q, 0, load(row, scratch), 0, dim);
        }

        @Override
        public float[] newScratch() {
            return new float[dim];
        }

        @Override
        public void copy(int row, float[] dst, int dstOff) {
            final float b = base[row],
                d = delta[row];
            final int at = row * dim;
            for (int j = 0; j < dim; j++) dst[dstOff + j] = b + d * codes[at + j];
        }

        @Override
        public float[] row(int row) {
            float[] r = new float[dim];
            copy(row, r, 0);
            return r;
        }

        @Override
        public int length() {
            return length;
        }

        @Override
        public void put(FloatBuffer dst, int from, int count) {
            final float[] r = new float[dim];
            for (int at = from, end = from + count; at < end; ) {
                final int row = at / dim,
                    in = at % dim,
                    k = Math.min(end - at, dim - in);
                copy(row, r, 0);
                dst.put(r, in, k);
                at += k;
            }
        }

        @Override
        public long heapBytes() {
            return 0L;
        }
    }

    /**
     * The default: the rows in several heap arrays, each of {@link #rowsPerChunk} rows (a power of two), the last one shorter. What
     * {@link GraphIndex#seal} builds and what {@link SegmentReader} loads by default. A row never crosses an array.
     *
     * <p>Why not one array: G1 puts an object of half a region or more in whole regions of its own ("humongous"), and the rest of the last
     * region stays unused. A sealed segment of 2,000 rows at 768 dimensions is one array of 6,144,000 bytes, which takes one 8 MiB region
     * (8,388,608 bytes) on a host that picks 8 MiB regions, and at 1,536 dimensions 12,288,000 bytes take two (16,777,216 bytes), so
     * the collection holds 1.4 times what {@code bytesHeld()} says (#367). The JVM picks regions of 1 to 32 MiB from the heap size, and a
     * region of 1 MiB is the smallest it may pick, so an array below 512 KiB is never humongous. {@link #CHUNK_BYTES} is the target, 256 KiB:
     * the arrays are well below that limit, and large enough that a distance still reads one array in one piece and a large segment has few of them
     * (a segment of 1 GiB has about 5,000). The cost per distance is one shift, one mask, and one more array load.
     */
    final class OnHeap implements SealedVectors {

        /** the most bytes of one array that this class aims for (a row of more than this has an array of its own); below half of the smallest G1 region */
        static final int CHUNK_BYTES = 256 << 10;

        private final float[][] chunks;
        private final int dim, shift, mask, length;

        private OnHeap(int rows, int dim) {
            this.dim = dim;
            this.shift = Integer.numberOfTrailingZeros(rowsPerChunk(dim));
            this.mask = (1 << shift) - 1;
            this.length = rows * dim;
            this.chunks = new float[(int) (((long) rows + mask) >>> shift)][];
            for (int i = 0; i < chunks.length; i++) chunks[i] = new float[Math.min(mask + 1, rows - (i << shift)) * dim];
        }

        /** the rows of one array: the largest power of two of rows that fit {@link #CHUNK_BYTES}, and one row at least */
        static int rowsPerChunk(int dim) {
            return Integer.highestOneBit(Math.max(1, CHUNK_BYTES / (4 * dim)));
        }

        /** {@code rows} rows of zeros; the builder fills them with {@link #set} before it shares the object, and nothing writes after that */
        static OnHeap allocate(int rows, int dim) {
            return new OnHeap(rows, dim);
        }

        /** the rows of {@code a}, which is copied (the caller may keep it) */
        static OnHeap of(float[] a, int dim) {
            OnHeap v = new OnHeap(a.length / dim, dim);
            for (int r = 0; r * dim < a.length; r++) v.set(r, a, r * dim);
            return v;
        }

        /** writes a row from {@code src} at index {@code srcOff}; only while the builder owns this object */
        void set(int row, float[] src, int srcOff) {
            System.arraycopy(src, srcOff, chunks[row >>> shift], (row & mask) * dim, dim);
        }

        /** the array that holds the rows from {@code i << shift} on, for the reader that fills them from a file */
        float[] chunk(int i) {
            return chunks[i];
        }

        int chunks() {
            return chunks.length;
        }

        /** the bytes of the largest array (without its header), which {@link #CHUNK_BYTES} bounds unless one row is larger */
        int maxChunkBytes() {
            return 4 * Math.min(mask + 1, Math.max(1, length / dim)) * dim;
        }

        @Override
        public float l2(float[] q, int row, float[] scratch) {
            return Kern.l2(q, 0, chunks[row >>> shift], (row & mask) * dim, dim);
        }

        @Override
        public float dot(float[] q, int row, float[] scratch) {
            return Kern.dot(q, 0, chunks[row >>> shift], (row & mask) * dim, dim);
        }

        @Override
        public float[] newScratch() {
            return null;
        }

        @Override
        public void copy(int row, float[] dst, int dstOff) {
            System.arraycopy(chunks[row >>> shift], (row & mask) * dim, dst, dstOff, dim);
        }

        @Override
        public float[] row(int row) {
            final int at = (row & mask) * dim;
            return Arrays.copyOfRange(chunks[row >>> shift], at, at + dim);
        }

        @Override
        public int length() {
            return length;
        }

        @Override
        public void put(FloatBuffer dst, int from, int count) {
            final int perChunk = (mask + 1) * dim;
            for (int at = from, end = from + count; at < end; ) {
                final int in = at % perChunk;
                final int k = Math.min(end - at, perChunk - in);
                dst.put(chunks[at / perChunk], in, k);
                at += k;
            }
        }

        @Override
        public long heapBytes() {
            return 4L * length;
        }
    }

    /**
     * The rows where the builder left them, in its blocks, so that {@link SegmentWriter} writes them without a second array of all rows
     * ({@link GraphIndex#sealView}, #327). Row {@code r} is slot {@code ords[r]}: block {@code ords[r] >>> shift}. A graph with these
     * vectors is written to a file and then replaced by one that maps it; nothing else searches it.
     */
    final class Blocks implements SealedVectors {

        private final float[][] blocks;
        private final int[] ords;
        private final int dim, shift, mask;

        Blocks(float[][] blocks, int[] ords, int dim, int shift) {
            this.blocks = blocks;
            this.ords = ords;
            this.dim = dim;
            this.shift = shift;
            this.mask = (1 << shift) - 1;
        }

        @Override
        public float l2(float[] q, int row, float[] scratch) {
            final int o = ords[row];
            return Kern.l2(q, 0, blocks[o >>> shift], (o & mask) * dim, dim);
        }

        @Override
        public float dot(float[] q, int row, float[] scratch) {
            final int o = ords[row];
            return Kern.dot(q, 0, blocks[o >>> shift], (o & mask) * dim, dim);
        }

        @Override
        public float[] newScratch() {
            return null;
        }

        @Override
        public void copy(int row, float[] dst, int dstOff) {
            final int o = ords[row];
            System.arraycopy(blocks[o >>> shift], (o & mask) * dim, dst, dstOff, dim);
        }

        @Override
        public float[] row(int row) {
            float[] r = new float[dim];
            copy(row, r, 0);
            return r;
        }

        @Override
        public int length() {
            return ords.length * dim;
        }

        @Override
        public void put(FloatBuffer dst, int from, int count) {
            for (int at = from, end = from + count; at < end; ) {
                final int in = at % dim;
                final int k = Math.min(end - at, dim - in);
                final int o = ords[at / dim];
                dst.put(blocks[o >>> shift], (o & mask) * dim + in, k);
                at += k;
            }
        }

        @Override
        public long heapBytes() {
            long b = 4L * ords.length;
            for (float[] a : blocks) if (a != null) b += 4L * a.length;
            return b;
        }
    }

    /**
     * The section left in the segment file, which is mapped read-only. On JDK 21 without preview features the kernels read a {@code float[]},
     * so a distance copies its row into the scratch array of the thread first. One mapping holds at most {@code Integer.MAX_VALUE} bytes, so a
     * larger section is mapped in several pieces: a power of two of whole rows each, the last one shorter. No row crosses a piece.
     *
     * <p>Nothing here unmaps. A search can still read a segment that the tier has replaced or that belongs to a closed tier, and a read of an
     * unmapped page ends the JVM. The JVM unmaps a piece some time after the garbage collector has found its buffer unreachable. Until then
     * Windows can refuse to delete the file ({@link Manifest#gc} leaves it for a later call), and a file that is deleted can keep its disk
     * space. The file must not change while it is mapped: the checksum of the section is checked before it is mapped, not at a read.
     */
    final class Mapped implements SealedVectors {

        /** set when this process maps its first piece, and never cleared */
        private static volatile boolean used;

        private final FloatBuffer[] pieces; // piece i holds the rows from i << shift on
        private final int dim, shift, mask, length;

        private Mapped(FloatBuffer[] pieces, int dim, int shift, int length) {
            this.pieces = pieces;
            this.dim = dim;
            this.shift = shift;
            this.mask = (1 << shift) - 1;
            this.length = length;
        }

        /**
         * Maps {@code rows} rows of {@code dim} floats that start at byte {@code offset} of the file. The caller has checked that they lie
         * inside the file and that {@code rows * dim} fits an array. The mapping stays valid after the channel is closed.
         *
         * @param maxPieceBytes the most bytes of one piece; a piece holds one row at least
         */
        static Mapped map(FileChannel ch, long offset, int rows, int dim, int maxPieceBytes) throws IOException {
            final int rowBytes = 4 * dim;
            final int perPiece = Integer.highestOneBit(Math.max(1, maxPieceBytes / rowBytes));
            final int shift = Integer.numberOfTrailingZeros(perPiece);
            final FloatBuffer[] pieces = new FloatBuffer[(int) (((long) rows + perPiece - 1) >>> shift)];
            for (int i = 0; i < pieces.length; i++) {
                final int first = i << shift;
                final long bytes = (long) Math.min(perPiece, rows - first) * rowBytes;
                pieces[i] = ch
                    .map(FileChannel.MapMode.READ_ONLY, offset + (long) first * rowBytes, bytes)
                    .order(ByteOrder.LITTLE_ENDIAN)
                    .asFloatBuffer();
                used = true;
            }
            return new Mapped(pieces, dim, shift, rows * dim);
        }

        /** whether this process has mapped any segment, which may still be mapped */
        static boolean anyMapped() {
            return used;
        }

        /** the number of mappings that hold the section */
        int pieces() {
            return pieces.length;
        }

        private float[] load(int row, float[] scratch) {
            copy(row, scratch, 0);
            return scratch;
        }

        @Override
        public float l2(float[] q, int row, float[] scratch) {
            return Kern.l2(q, 0, load(row, scratch), 0, dim);
        }

        @Override
        public float dot(float[] q, int row, float[] scratch) {
            return Kern.dot(q, 0, load(row, scratch), 0, dim);
        }

        @Override
        public float[] newScratch() {
            return new float[dim];
        }

        @Override
        public void copy(int row, float[] dst, int dstOff) {
            pieces[row >>> shift].get((row & mask) * dim, dst, dstOff, dim); // an absolute get: it moves no position, so readers share the buffer
        }

        @Override
        public float[] row(int row) {
            float[] r = new float[dim];
            copy(row, r, 0);
            return r;
        }

        @Override
        public int length() {
            return length;
        }

        @Override
        public void put(FloatBuffer dst, int from, int count) {
            final int perPiece = (mask + 1) * dim;
            for (int at = from, end = from + count; at < end; ) {
                final int in = at % perPiece;
                final int k = Math.min(end - at, perPiece - in);
                dst.put(pieces[at / perPiece].slice(in, k));
                at += k;
            }
        }

        @Override
        public long heapBytes() {
            return 0;
        }
    }
}
