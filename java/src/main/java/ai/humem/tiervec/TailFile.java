package ai.humem.tiervec;

import ai.humem.tiervec.SegmentFormat.CorruptException;
import ai.humem.tiervec.SegmentFormat.UnsupportedException;
import java.io.IOException;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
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

    /** what the manifest records of a tail section that was encoded: its length and the CRC32C of the rows (every byte after the header) */
    record Written(long length, int crc) {}

    /** the bytes of one row in the file: an id, a version, and {@code dim} floats */
    private static long rowBytes(int dim) {
        return 16 + 4L * dim;
    }

    // ---- write ----

    /** the bytes of the tail section for the rows (at least one), and what the manifest records of them */
    record Encoded(byte[] bytes, Written written) {}

    static Encoded encode(long generation, int dim, Rows rows) {
        final int n = rows.size();
        if (n == 0) throw new IllegalArgumentException("an empty tail has no section");
        if (rows.vers().length != n || rows.vecs().length != n) throw new IllegalArgumentException("the arrays of the tail rows differ in length");
        final long total = HEADER_LEN + n * rowBytes(dim);
        if (total > Integer.MAX_VALUE - 8) throw new IllegalArgumentException("the tail is too large for one generation file: " + n + " rows");
        ByteBuffer b = ByteBuffer.allocate((int) total).order(ByteOrder.LITTLE_ENDIAN);
        b.put(MAGIC)
            .putShort((short) MAJOR)
            .putShort((short) MINOR)
            .putInt(HEADER_LEN)
            .putLong(generation)
            .putLong(n)
            .putInt(dim);
        b.putInt(SegmentFormat.crc32c(b.array(), 0, HEADER_LEN - 4));
        for (long id : rows.ids()) b.putLong(id);
        for (long ver : rows.vers()) b.putLong(ver);
        for (float[] v : rows.vecs()) {
            if (v.length != dim) throw new IllegalArgumentException("dim " + v.length + " != " + dim);
            for (float x : v) b.putInt(Float.floatToRawIntBits(x)); // the bits as they are, a NaN payload included
        }
        final CRC32C crc = new CRC32C();
        crc.update(b.array(), HEADER_LEN, (int) total - HEADER_LEN);
        return new Encoded(b.array(), new Written(total, (int) crc.getValue()));
    }

    // ---- read ----

    /**
     * The check that {@code Manifest.load} makes, which reads the header only: the section is there with the length that the manifest holds,
     * its header is intact and in a format this reader understands, and it belongs to this manifest. The rows are not read. {@code raw} is the
     * generation file and {@code off} the start of the tail section in it.
     */
    static void check(byte[] raw, int off, Manifest m) throws IOException {
        header(raw, off, m);
    }

    /**
     * Reads the rows of the tail section that {@code m} names, after the checks of {@link #check}. The CRC32C of the rows is compared with the
     * manifest's before anything is returned, and the versions must increase strictly from at least 1 to at most the version counter of the
     * manifest. Whether the rows agree with the segments is the tier's check.
     */
    static Rows read(byte[] raw, int off, Manifest m) throws IOException {
        final int dim = m.fingerprint().dim();
        final int headerLen = header(raw, off, m);
        ByteBuffer b = ByteBuffer.wrap(raw, off, (int) m.tailLength())
            .slice()
            .order(ByteOrder.LITTLE_ENDIAN);
        final int minor = b.getShort(H_MINOR) & 0xFFFF;
        final int n = Math.toIntExact(m.tailRows());
        final CRC32C crc = new CRC32C();
        crc.update(raw, off + headerLen, (int) m.tailLength() - headerLen);
        if ((int) crc.getValue() != m.tailCrc()) throw new CorruptException("CRC32C mismatch in the tail section", "TAIL");
        b.position(headerLen);
        final long[] ids = new long[n];
        final long[] vers = new long[n];
        final float[][] vecs = new float[n][dim];
        for (int i = 0; i < n; i++) ids[i] = b.getLong();
        for (int i = 0; i < n; i++) vers[i] = b.getLong();
        for (int i = 0; i < n; i++) {
            for (int j = 0; j < dim; j++) vecs[i][j] = Float.intBitsToFloat(b.getInt());
        }
        long last = 0;
        for (long ver : vers) {
            if (ver <= last || ver > m.versionCounter()) {
                throw new CorruptException("tail version " + ver + " after " + last + " does not fit the version counter " + m.versionCounter(), "TAIL");
            }
            last = ver;
        }
        return new Rows(ids, vers, vecs, minor >= HELD_FROM_MINOR);
    }

    /**
     * Checks the header and the length of the section and returns the header length. The frame is that of a segment header (magic, version, header
     * length at offset 12, a CRC32C in the last 4 bytes of the header), so the CRC is checked before the version is believed: a damaged version
     * field is damage, and only an intact header can say that the section is in a newer format.
     */
    private static int header(byte[] raw, int off, Manifest m) throws IOException {
        final long size = m.tailLength();
        if (off < 0 || off + size > raw.length) throw new CorruptException("the tail section is cut off: the manifest says " + size + " bytes", "TAIL");
        if (size < HEADER_LEN) throw new CorruptException("tail section is too short", "TAIL");
        ByteBuffer h = ByteBuffer.wrap(raw, off, (int) Math.min(size, MAX_HEADER))
            .slice()
            .order(ByteOrder.LITTLE_ENDIAN);
        for (int i = 0; i < MAGIC.length; i++) {
            if (h.get(i) != MAGIC[i]) throw new CorruptException("bad tail magic", "TAIL");
        }
        final long headerLen = Integer.toUnsignedLong(h.getInt(H_LEN));
        if (headerLen < HEADER_LEN || headerLen > h.capacity()) throw new CorruptException("bad tail header length " + headerLen, "TAIL");
        final int hl = (int) headerLen;
        if (SegmentFormat.crc32c(raw, off, hl - 4) != h.getInt(hl - 4)) throw new CorruptException("CRC32C mismatch in the tail header", "TAIL");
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
        return hl;
    }
}
