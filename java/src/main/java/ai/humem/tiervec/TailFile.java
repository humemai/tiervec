package ai.humem.tiervec;

import ai.humem.tiervec.SegmentFormat.CorruptException;
import ai.humem.tiervec.SegmentFormat.UnsupportedException;
import java.io.IOException;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.nio.channels.FileChannel;
import java.util.Arrays;
import java.util.zip.CRC32C;

/**
 * The tail section of a generation file {@code manifest-<generation>.tvm}: the rows that the tier held outside its segments when
 * {@code checkpoint} ran (see docs/SEGMENT-FORMAT.md, "Tail section"). It follows the tombstone section at the end of the file. All values are
 * little-endian. The section is a header, then the id of every row, then the version of
 * every row, then the vector of every row, as the tail held it (a tail holds each vector once, in its flat index, so under COSINE the vector is
 * the normalized one; a file of minor 0 holds the vector as the host passed it). The rows are in the order of their versions, which is the order in which
 * they arrived. A generation with an empty tail has no tail section.
 *
 * <p>Every byte is covered by a CRC32C: the header by the one in its last four bytes, the rows by the one that the manifest holds. The section
 * has no checksum of its own after the rows, because a CRC32C over bytes followed by their own CRC32C is the same constant for any bytes, and
 * a manifest checksum over such a file would not tie the manifest to the content.
 */
final class TailFile {

    private TailFile() {}

    static final byte[] MAGIC = { 'T', 'V', 'T', 'A', 'I', 'L', '0', '1' };
    /** a reader refuses a larger major and opens a larger minor, like the segment format */
    static final int MAJOR = 1,
        MINOR = 1;
    /** the minor version from which the vectors are the ones that the tail held (normalized under COSINE), not the ones that the host passed */
    static final int HELD_FROM_MINOR = 1;
    /** bytes of the header in this version; the last 4 are its CRC32C. A newer minor may make it longer, up to {@link #MAX_HEADER} */
    static final int HEADER_LEN = 40;
    static final int MAX_HEADER = 4096;
    /** byte offsets of the header fields */
    static final int H_MAJOR = 8,
        H_MINOR = 10,
        H_LEN = 12,
        H_GEN = 16,
        H_ROWS = 24,
        H_DIM = 32;

    /** the rows of a tail: row {@code i} has {@code ids[i]}, {@code vers[i]} and {@code vecs[i]}; versions increase strictly with the row */
    record Rows(long[] ids, long[] vers, float[][] vecs, boolean held) {
        static final Rows NONE = new Rows(new long[0], new long[0], new float[0][]);

        /** rows whose vectors are as the tail holds them */
        Rows(long[] ids, long[] vers, float[][] vecs) {
            this(ids, vers, vecs, true);
        }

        int size() {
            return ids.length;
        }

        /** true when both hold the same rows in the same order: ids, versions and vectors, the floats compared by their bits */
        boolean sameAs(Rows o) {
            if (!Arrays.equals(ids, o.ids) || !Arrays.equals(vers, o.vers)) return false;
            for (int i = 0; i < vecs.length; i++) {
                if (!Arrays.equals(vecs[i], o.vecs[i])) return false;
            }
            return true;
        }
    }

    /** what the manifest records of a tail section that was written: its length and the CRC32C of the rows (every byte after the header) */
    record Written(long length, int crc) {}

    /** the bytes of one row in the file: an id, a version, and {@code dim} floats */
    private static long rowBytes(int dim) {
        return 16 + 4L * dim;
    }

    /** the length of the tail section of {@code n} rows of dimension {@code dim}; no limit but that of a file (the rows are never held as one array) */
    static long length(int dim, long n) {
        return HEADER_LEN + n * rowBytes(dim);
    }

    /**
     * The size of the buffer through which a section is written and read, in bytes (at least 8). A section is never held as one array: this is
     * the most that a checkpoint or an open holds of it besides the rows themselves. A test may make it small, to cross many buffer boundaries.
     */
    static volatile int bufferSize = 1 << 20;

    // ---- write ----

    /** where the bytes of a section go */
    interface Sink {
        void accept(byte[] b, int off, int len) throws IOException;
    }

    /** a sink that writes at consecutive positions of a channel from {@code start} */
    static Sink at(FileChannel ch, long start) {
        final long[] pos = { start };
        return (b, off, len) -> {
            ByteBuffer bb = ByteBuffer.wrap(b, off, len);
            while (bb.hasRemaining()) pos[0] += ch.write(bb, pos[0]);
        };
    }

    /**
     * Streams the tail section for the rows (at least one) into {@code sink} through a buffer of {@link #bufferSize} bytes, and returns what the
     * manifest records of it. The CRC32C of the rows is computed on the way.
     */
    static Written emit(long generation, int dim, Rows rows, Sink sink) throws IOException {
        final int n = rows.size();
        if (n == 0) throw new IllegalArgumentException("an empty tail has no section");
        if (rows.vers().length != n || rows.vecs().length != n) throw new IllegalArgumentException("the arrays of the tail rows differ in length");
        ByteBuffer h = ByteBuffer.allocate(HEADER_LEN).order(ByteOrder.LITTLE_ENDIAN);
        h.put(MAGIC)
            .putShort((short) MAJOR)
            .putShort((short) MINOR)
            .putInt(HEADER_LEN)
            .putLong(generation)
            .putLong(n)
            .putInt(dim);
        h.putInt(SegmentFormat.crc32c(h.array(), 0, HEADER_LEN - 4));
        sink.accept(h.array(), 0, HEADER_LEN);
        final byte[] buf = new byte[Math.max(8, bufferSize)];
        final ByteBuffer b = ByteBuffer.wrap(buf).order(ByteOrder.LITTLE_ENDIAN);
        final CRC32C crc = new CRC32C();
        for (long id : rows.ids()) {
            if (b.remaining() < 8) drain(b, crc, sink);
            b.putLong(id);
        }
        for (long ver : rows.vers()) {
            if (b.remaining() < 8) drain(b, crc, sink);
            b.putLong(ver);
        }
        for (float[] v : rows.vecs()) {
            if (v.length != dim) throw new IllegalArgumentException("dim " + v.length + " != " + dim);
            for (float x : v) {
                if (b.remaining() < 4) drain(b, crc, sink);
                b.putInt(Float.floatToRawIntBits(x)); // the bits as they are, a NaN payload included
            }
        }
        drain(b, crc, sink);
        return new Written(length(dim, n), (int) crc.getValue());
    }

    private static void drain(ByteBuffer b, CRC32C crc, Sink sink) throws IOException {
        final int len = b.position();
        if (len == 0) return;
        crc.update(b.array(), 0, len);
        sink.accept(b.array(), 0, len);
        b.clear();
    }

    // ---- read ----

    /**
     * The check that {@code Manifest.load} makes, which reads the header only: the section is there with the length that the manifest holds,
     * its header is intact and in a format this reader understands, and it belongs to this manifest. The rows are not read. {@code off} is the
     * start of the tail section in the generation file {@code ch}.
     */
    static void check(FileChannel ch, long off, Manifest m) throws IOException {
        header(ch, off, m);
    }

    /**
     * Reads the rows of the tail section that {@code m} names, after the checks of {@link #check}, through a buffer of {@link #bufferSize}
     * bytes. The CRC32C of the rows is compared with the manifest's before anything is returned, and the versions must increase strictly from
     * at least 1 to at most the version counter of the manifest. Whether the rows agree with the segments is the tier's check.
     */
    static Rows read(FileChannel ch, long off, Manifest m) throws IOException {
        final int dim = m.fingerprint().dim();
        final byte[] hb = header(ch, off, m);
        final int headerLen = hb.length;
        final int minor = ByteBuffer.wrap(hb).order(ByteOrder.LITTLE_ENDIAN).getShort(H_MINOR) & 0xFFFF;
        final int n = Math.toIntExact(m.tailRows());
        final CRC32C crc = new CRC32C();
        final ByteBuffer b = ByteBuffer.allocate(Math.max(8, bufferSize)).order(ByteOrder.LITTLE_ENDIAN);
        b.limit(0);
        final long[] at = { off + headerLen }; // where the next read starts
        final long end = off + m.tailLength();
        final long[] ids = new long[n];
        final long[] vers = new long[n];
        final float[][] vecs = new float[n][dim];
        for (int i = 0; i < n; i++) {
            fill(ch, b, at, end, crc, 8);
            ids[i] = b.getLong();
        }
        for (int i = 0; i < n; i++) {
            fill(ch, b, at, end, crc, 8);
            vers[i] = b.getLong();
        }
        for (int i = 0; i < n; i++) {
            for (int j = 0; j < dim; j++) {
                fill(ch, b, at, end, crc, 4);
                vecs[i][j] = Float.intBitsToFloat(b.getInt());
            }
        }
        if (b.hasRemaining() || at[0] != end) throw new CorruptException("tail section has bytes after its rows", "TAIL");
        if ((int) crc.getValue() != m.tailCrc()) throw new CorruptException("CRC32C mismatch in the tail section", "TAIL");
        long last = 0;
        for (long ver : vers) {
            if (ver <= last || ver > m.versionCounter()) {
                throw new CorruptException("tail version " + ver + " after " + last + " does not fit the version counter " + m.versionCounter(), "TAIL");
            }
            last = ver;
        }
        return new Rows(ids, vers, vecs, minor >= HELD_FROM_MINOR);
    }

    /** makes sure that {@code need} bytes are in {@code b}: reads more of the section, up to {@code end}, and feeds the CRC with what it reads */
    private static void fill(FileChannel ch, ByteBuffer b, long[] at, long end, CRC32C crc, int need) throws IOException {
        if (b.remaining() >= need) return;
        b.compact();
        final long left = end - at[0];
        if (left < need - b.position()) throw new CorruptException("the tail section is cut off", "TAIL");
        final int from = b.position();
        b.limit((int) Math.min(b.capacity(), from + left));
        while (b.hasRemaining()) {
            int r = ch.read(b, at[0] + (b.position() - from));
            if (r < 0) throw new CorruptException("the tail section is cut off", "TAIL");
        }
        crc.update(b.array(), from, b.position() - from);
        at[0] += b.position() - from;
        b.flip();
    }

    /**
     * Checks the header and the length of the section and returns the header bytes. The frame is that of a segment header (magic, version, header
     * length at offset 12, a CRC32C in the last 4 bytes of the header), so the CRC is checked before the version is believed: a damaged version
     * field is damage, and only an intact header can say that the section is in a newer format.
     */
    private static byte[] header(FileChannel ch, long off, Manifest m) throws IOException {
        final long size = m.tailLength();
        if (off < 0 || off + size > ch.size()) throw new CorruptException("the tail section is cut off: the manifest says " + size + " bytes", "TAIL");
        if (size < HEADER_LEN) throw new CorruptException("tail section is too short", "TAIL");
        ByteBuffer first = ByteBuffer.allocate((int) Math.min(size, MAX_HEADER));
        while (first.hasRemaining()) if (ch.read(first, off + first.position()) < 0) throw new CorruptException("the tail section is cut off", "TAIL");
        final byte[] raw = first.array();
        ByteBuffer h = ByteBuffer.wrap(raw).order(ByteOrder.LITTLE_ENDIAN);
        for (int i = 0; i < MAGIC.length; i++) {
            if (h.get(i) != MAGIC[i]) throw new CorruptException("bad tail magic", "TAIL");
        }
        final long headerLen = Integer.toUnsignedLong(h.getInt(H_LEN));
        if (headerLen < HEADER_LEN || headerLen > h.capacity()) throw new CorruptException("bad tail header length " + headerLen, "TAIL");
        final int hl = (int) headerLen;
        if (SegmentFormat.crc32c(raw, 0, hl - 4) != h.getInt(hl - 4)) throw new CorruptException("CRC32C mismatch in the tail header", "TAIL");
        final int major = h.getShort(H_MAJOR) & 0xFFFF;
        if (major < 1 || major > MAJOR) throw new UnsupportedException(
            "tail format major version " + major + " is not supported (this reader supports " + MAJOR + ")"
        );
        final long gen = h.getLong(H_GEN);
        final long rows = h.getLong(H_ROWS);
        final long dim = Integer.toUnsignedLong(h.getInt(H_DIM));
        if (gen != m.generation() || rows != m.tailRows() || dim != m.fingerprint().dim()) {
            throw new CorruptException("tail section does not belong to this manifest: generation " + gen + ", " + rows + " rows of dimension " + dim, "TAIL");
        }
        // the rows fill the section after the header exactly; written as a division so that no row count can overflow
        final long body = size - hl;
        final long perRow = rowBytes(m.fingerprint().dim());
        if (rows < 1 || rows > Integer.MAX_VALUE - 8 || body % perRow != 0 || body / perRow != rows) {
            throw new CorruptException("tail section has " + body + " bytes of rows, which are not " + rows + " rows", "TAIL");
        }
        return Arrays.copyOf(raw, hl);
    }
}
