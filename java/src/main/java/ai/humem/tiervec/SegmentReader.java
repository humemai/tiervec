package ai.humem.tiervec;

import static ai.humem.tiervec.SegmentFormat.*;

import java.io.IOException;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.nio.channels.FileChannel;
import java.nio.charset.StandardCharsets;
import java.nio.file.Path;
import java.nio.file.StandardOpenOption;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.Objects;
import java.util.zip.CRC32C;

/**
 * Reads a segment file written by {@link SegmentWriter}. By default the read is copy-based: every section is read into the heap arrays that
 * {@link SealedGraph} uses. With {@link TieredIndex.VectorStorage#MAPPED} the VEC section stays in the file and is mapped
 * ({@code SealedVectors.Mapped}); every other section is read into the heap as before. The checks are the same with both, the section CRCs
 * included, and the section is mapped only after every check has passed, so a file that is refused is not mapped.
 *
 * <p>{@link #inspect} reads the header block, the locator and the footer only: a constant amount of work whatever the file size. A file that is
 * cut short, has bytes appended, or has a damaged header, footer or locator fails there, before any section is read. {@link #read} then
 * loads the sections; with {@code verifyAll} it also checks the CRC32C of each section against the footer.
 */
@Internal
public final class SegmentReader {

    private SegmentReader() {}

    /** a loaded segment: the graph, the per-row versions (null when the file has no VERS section) and what the metadata said */
    public record Loaded(SealedGraph graph, long[] vers, SegmentInfo info) {}

    /** header, footer and locator only; never reads a section */
    public static SegmentInfo inspect(Path file) throws IOException {
        try (FileChannel ch = FileChannel.open(file, StandardOpenOption.READ)) {
            return inspect(ch, file);
        }
    }

    /**
     * Loads the graph. The stored id order (section BYID) is used as is, so the load does not sort. With verifyAll false the section bytes
     * are not checksummed (the header, footer and locator always are); a caller that wants every byte checked passes true.
     */
    public static SealedGraph read(Path file, boolean verifyAll) throws IOException {
        return readFull(file, verifyAll).graph();
    }

    /** like {@link #read} but also returns the per-row versions and the file's metadata */
    public static Loaded readFull(Path file, boolean verifyAll) throws IOException {
        return readFull(file, verifyAll, TieredIndex.VectorStorage.HEAP);
    }

    /** like {@link #readFull(Path, boolean)} with the vectors where {@code storage} says */
    public static Loaded readFull(Path file, boolean verifyAll, TieredIndex.VectorStorage storage) throws IOException {
        return readFull(file, verifyAll, storage, Integer.MAX_VALUE);
    }

    /** the same with a limit on the bytes of one mapping, which the tests lower so that a small file needs several */
    static Loaded readFull(Path file, boolean verifyAll, TieredIndex.VectorStorage storage, int maxPieceBytes) throws IOException {
        Objects.requireNonNull(storage, "storage");
        try (FileChannel ch = FileChannel.open(file, StandardOpenOption.READ)) {
            SegmentInfo info = inspect(ch, file);
            return load(ch, info, verifyAll, storage, maxPieceBytes);
        }
    }

    /**
     * Maps the vector section of a segment file that this process has just written, as {@code written} describes it. The header, the footer
     * and the locator are read back and compared with it, and the section is read once and checksummed before it is mapped, like a load.
     */
    static SealedVectors.Mapped mapVectors(Path file, SegmentInfo written) throws IOException {
        try (FileChannel ch = FileChannel.open(file, StandardOpenOption.READ)) {
            SegmentInfo info = inspect(ch, file);
            SegmentInfo.Section vec = info.section(S_VEC);
            if (
                info.n() != written.n() ||
                info.dim() != written.dim() ||
                info.fileLength() != written.fileLength() ||
                info.headerCrc() != written.headerCrc() ||
                !vec.equals(written.section(S_VEC))
            ) {
                throw new CorruptException("segment file " + file.getFileName() + " does not read back as it was written", "HEADER");
            }
            new Src(ch, true).checkOnly(vec);
            return SealedVectors.Mapped.map(ch, vec.offset(), info.n(), info.dim(), Integer.MAX_VALUE);
        }
    }

    private static ByteBuffer readAt(FileChannel ch, long pos, int len) throws IOException {
        ByteBuffer b = ByteBuffer.allocate(len).order(ByteOrder.LITTLE_ENDIAN);
        long p = pos;
        while (b.hasRemaining()) {
            int r = ch.read(b, p);
            if (r < 0) throw new CorruptException("unexpected end of file at byte " + p);
            p += r;
        }
        b.flip();
        return b;
    }

    /**
     * A wrong magic is damage, not a newer format: the magic is the same in every version of the format (the version is the major and minor
     * fields after it), so a file that does not start with it is a {@link CorruptException} in section HEADER. {@code Manifest.readLatest}
     * skips a candidate with such a segment in favor of the previous generation, as it does for a bad header CRC; it refuses an
     * {@link UnsupportedException} at once (#83).
     */
    private static CorruptException badMagic(Path file, ByteBuffer h) {
        StringBuilder got = new StringBuilder();
        for (int i = 0; i < MAGIC.length; i++) got.append(String.format("%02x", h.get(i) & 0xFF));
        return new CorruptException(
            "bad magic in " + file.getFileName() + ": header bytes 0 to 7 are 0x" + got + ", expected " + new String(MAGIC, StandardCharsets.US_ASCII),
            "HEADER"
        );
    }

    static SegmentInfo inspect(FileChannel ch, Path file) throws IOException {
        final long size = ch.size();
        if (size < MAGIC.length) throw new CorruptException("file too short for a segment (" + size + " bytes)", "HEADER");
        ByteBuffer h = readAt(ch, 0, (int) Math.min(size, HEADER_BLOCK));
        for (int i = 0; i < MAGIC.length; i++) {
            if (h.get(i) != MAGIC[i]) throw badMagic(file, h);
        }
        if (size < HEADER_BLOCK + LOCATOR_LEN) throw new CorruptException("file too short for a segment (" + size + " bytes)", "HEADER");

        // header block. Its frame is the same in every version (magic, version, header length at offset 12, a CRC32C in the last 4 bytes of the
        // header), so the CRC is checked before the version is believed: a damaged version field is damage (the previous generation may serve),
        // and only an intact header can say that the file is in a newer format (refused, never skipped) (#116)
        final int major = h.getShort(H_MAJOR) & 0xFFFF;
        final int minor = h.getShort(H_MINOR) & 0xFFFF;
        // a big-endian writer's header length and CRC do not read back, so its swapped probe is looked at first; no single flipped bit makes it
        if (h.getInt(H_PROBE) == Integer.reverseBytes(ENDIAN_PROBE)) {
            throw new UnsupportedException(
                "segment format major version " + major + " is not supported: the byte-order probe reads back swapped, so the header is big-endian"
            );
        }
        final long headerLen = Integer.toUnsignedLong(h.getInt(H_LEN));
        if (headerLen < HEADER_LEN || headerLen > HEADER_BLOCK) throw new CorruptException("bad header length " + headerLen, "HEADER");
        final int hl = (int) headerLen;
        final int headerCrc = h.getInt(hl - 4);
        if (crc32c(h.array(), 0, hl - 4) != headerCrc) throw new CorruptException("CRC32C mismatch", "HEADER");
        if (major < 1 || major > MAJOR_CODES_ONLY) {
            throw new UnsupportedException("segment format major version " + major + " is not supported (this reader supports " + MAJOR_CODES_ONLY + ")");
        }
        if (h.getInt(H_PROBE) != ENDIAN_PROBE) throw new UnsupportedException("the byte-order probe does not read back as little-endian");
        final long dimL = Integer.toUnsignedLong(h.getInt(H_DIM));
        final long strideL = Integer.toUnsignedLong(h.getInt(H_STRIDE));
        final long nL = h.getLong(H_N);
        if (dimL < 1 || dimL > 1 << 20) throw new CorruptException("bad dimension " + dimL, "HEADER");
        if (strideL != dimL) throw new UnsupportedException(
            "row stride " + strideL + " differs from the dimension " + dimL + "; padded rows are not supported in this version"
        );
        if (nL < 0 || nL * dimL > MAX_ARRAY) throw new UnsupportedException("row count " + nL + " is too large for one array");
        final Metric metric = metricOf(h.get(H_METRIC) & 0xFF);
        if ((h.get(H_IDW) & 0xFF) != ID_WIDTH) throw new UnsupportedException("id width " + (h.get(H_IDW) & 0xFF) + " is not supported");
        if ((h.get(H_LAYOUT) & 0xFF) != LAYOUT_CSR) throw new UnsupportedException("layer 0 layout " + (h.get(H_LAYOUT) & 0xFF) + " is not supported");
        final long align = Integer.toUnsignedLong(h.getInt(H_ALIGN));
        if (align < 8 || align > 1L << 30 || (align & (align - 1)) != 0) throw new CorruptException("bad section alignment " + align, "HEADER");
        final int dim = (int) dimL;
        final int n = (int) nL;

        // locator: constant-size, at the very end
        ByteBuffer l = readAt(ch, size - LOCATOR_LEN, LOCATOR_LEN);
        for (int i = 0; i < LOCATOR_MAGIC.length; i++) {
            if (l.get(i) != LOCATOR_MAGIC[i]) throw new CorruptException("locator not found at the end of the file (truncated, or bytes appended)", "LOCATOR");
        }
        final long footerOff = l.getLong(8);
        final long footerLen = Integer.toUnsignedLong(l.getInt(16));
        final int footerCrc = l.getInt(20);
        final long fileLen = l.getLong(24);
        if (fileLen != size) throw new CorruptException("the locator says " + fileLen + " bytes, the file has " + size, "LOCATOR");
        if (footerOff < HEADER_BLOCK || footerLen < F_META_LEN || footerLen > MAX_FOOTER || footerOff + footerLen + LOCATOR_LEN != size) {
            throw new CorruptException("footer position " + footerOff + " length " + footerLen + " does not fit a file of " + size + " bytes", "LOCATOR");
        }

        // footer
        final int fl = (int) footerLen;
        ByteBuffer f = readAt(ch, footerOff, fl);
        if (crc32c(f.array(), 0, fl) != footerCrc) throw new CorruptException("CRC32C mismatch", "FOOTER");
        final int entryRow = f.getInt(F_ENTRY_ROW);
        final int maxLevel = f.getInt(F_MAX_LEVEL);
        // flag bit 3: codes only, no full-precision vector (#562); it needs the SQ8 flag and no fp16 flag, checked here as damage and not as a bad argument
        final int footerFlags = f.getInt(F_FLAGS);
        if ((footerFlags & 8) != 0 && ((footerFlags & 1) == 0 || (footerFlags & 6) != 0)) {
            throw new CorruptException("the codes-only flag needs the SQ8 flag and excludes the fp16 and the external vectors flags", sectionName(S_SQ8_CODES));
        }
        final GraphIndex.Params params = new GraphIndex.Params(
            f.getInt(F_M),
            f.getInt(F_EFC),
            f.getInt(F_EFS),
            f.getFloat(F_ALPHA),
            (f.getInt(F_FLAGS) & 1) != 0,
            f.getLong(F_SEED),
            0,
            (f.getInt(F_FLAGS) & 2) != 0,
            (f.getInt(F_FLAGS) & 8) != 0
        ); // the outside slot is not recorded: its entry is an ordinary neighbor
        // major 2 is the codes-only format and nothing else (#562): the flag and the major say the same thing
        if (major == MAJOR_CODES_ONLY && !params.sq8Only()) {
            throw new UnsupportedException("segment format major version " + major + " is the codes-only format, and the footer does not say codes only");
        }
        if (major < MAJOR_CODES_ONLY && params.sq8Only()) throw new CorruptException(
            "the codes-only flag is set in a file of major version " + major,
            "FOOTER"
        );
        final long verMin = f.getLong(F_VER_MIN);
        final long verMax = f.getLong(F_VER_MAX);
        final long count = Integer.toUnsignedLong(f.getInt(F_COUNT));
        final long entriesOff = Integer.toUnsignedLong(f.getInt(F_ENTRIES_OFF));
        if (entriesOff < F_META_LEN || count > 4096 || entriesOff + count * ENTRY_LEN > fl) throw new CorruptException("bad section table", "FOOTER");
        if (n > 0 && (entryRow < 0 || entryRow >= n || maxLevel < 0 || maxLevel > 127)) throw new CorruptException("bad entry row or top level", "FOOTER");

        List<SegmentInfo.Section> sections = new ArrayList<>();
        Map<Integer, SegmentInfo.Section> byId = new HashMap<>();
        long prevEnd = HEADER_BLOCK;
        for (int i = 0; i < count; i++) {
            int at = (int) (entriesOff + (long) i * ENTRY_LEN);
            int id = f.getShort(at) & 0xFFFF;
            int flags = f.getShort(at + 2) & 0xFFFF;
            long width = Integer.toUnsignedLong(f.getInt(at + 4));
            long cnt = f.getLong(at + 8);
            long off = f.getLong(at + 16);
            long len = f.getLong(at + 24);
            int crc = f.getInt(at + 32);
            String name = sectionName(id);
            if (
                cnt < 0 ||
                off < prevEnd ||
                len < 0 ||
                off % align != 0 ||
                off + len > footerOff ||
                width < 1 ||
                width > 8 ||
                cnt > Long.MAX_VALUE / width ||
                cnt * width != len
            ) {
                throw new CorruptException("bad section table entry (offset " + off + ", length " + len + ")", name);
            }
            prevEnd = off + len;
            int known = widthOf(id);
            if (known == 0) {
                // a section this reader does not know: ignored unless the writer marked it required
                if ((flags & FLAG_REQUIRED) != 0) throw new UnsupportedException("the file has a required section " + name + " that this reader does not know");
            } else {
                if (width != known) throw new CorruptException("element width " + width + ", expected " + known, name);
                long expect = expectedCount(id, n, dim);
                if (expect >= 0 && cnt != expect) throw new CorruptException("element count " + cnt + ", expected " + expect, name);
                if (cnt > MAX_ARRAY) throw new UnsupportedException("section " + name + " is too large for one array");
            }
            SegmentInfo.Section s = new SegmentInfo.Section(id, flags, (int) width, cnt, off, len, crc);
            if (byId.put(id, s) != null) throw new CorruptException("section listed twice", name);
            sections.add(s);
        }
        for (int id : new int[] { S_IDS, S_BYID, S_LEVEL, S_L0_OFF, S_L0_EDGES, S_UP_IDX, S_UP_OFF, S_UP_EDGES }) {
            if (!byId.containsKey(id)) throw new CorruptException("required section is missing", sectionName(id));
        }
        // the full-precision vectors are in exactly one form: VEC (fp32) or VEC16 (the fp16 copy, #568), and the footer flag says which
        final boolean has32 = byId.containsKey(S_VEC),
            has16 = byId.containsKey(S_VEC16);
        if (params.sq8Only()) {
            if (has32 || has16) throw new CorruptException("a codes-only segment must hold no VEC and no VEC16", sectionName(S_VEC));
            if (!byId.containsKey(S_SQ8_CODES)) throw new CorruptException("a codes-only segment must carry SQ8 codes", sectionName(S_SQ8_CODES));
        } else if (!has32 && !has16) throw new CorruptException("required section is missing", sectionName(S_VEC));
        if (has32 && has16) throw new CorruptException("VEC and VEC16 must not both be present", sectionName(S_VEC16));
        if (params.fp16() != has16) throw new CorruptException("the fp16 copy flag and the VEC16 section disagree", sectionName(S_VEC16));
        if (byId.containsKey(S_SQ8_CODES) != byId.containsKey(S_SQ8_PARAMS)) {
            throw new CorruptException("SQ8 codes and SQ8 parameters must both be present or both absent", "SQ8_PARAMS");
        }
        return new SegmentInfo(major, minor, dim, metric, n, size, headerCrc, verMin, verMax, params, entryRow, maxLevel, sections);
    }

    /** the element count a known section must have, or -1 when it is free (edge lists, upper offsets) */
    private static long expectedCount(int id, int n, int dim) {
        switch (id) {
            case S_IDS:
            case S_VERS:
            case S_BYID:
            case S_LEVEL:
            case S_UP_IDX:
                return n;
            case S_VEC:
            case S_VEC16:
            case S_SQ8_CODES:
                return (long) n * dim;
            case S_L0_OFF:
                return n + 1L;
            case S_SQ8_PARAMS:
                return 3L * n;
            default:
                return -1;
        }
    }

    private static Loaded load(FileChannel ch, SegmentInfo info, boolean verify, TieredIndex.VectorStorage storage, int maxPieceBytes) throws IOException {
        Src src = new Src(ch, verify);
        final int n = info.n();
        long[] ids = src.longs(info.section(S_IDS));
        long[] vers = info.section(S_VERS) != null ? src.longs(info.section(S_VERS)) : null;
        int[] byId = src.ints(info.section(S_BYID));
        final SegmentInfo.Section vecSection = info.section(S_VEC);
        // the fp16 copy is read into the heap whatever the storage says: it is never mapped (#568)
        final boolean codesOnly = info.params().sq8Only();
        final SealedVectors.Half vec16 = vecSection == null && !codesOnly ? src.halves(info.section(S_VEC16), n, info.dim()) : null;
        SealedVectors.OnHeap vec = null; // stays null for a mapped section, which is checksummed here and mapped at the end
        if (vec16 == null && !codesOnly) {
            if (storage == TieredIndex.VectorStorage.HEAP) vec = src.vectors(vecSection, n, info.dim());
            else src.checkOnly(vecSection);
        }
        byte[] level = src.bytes(info.section(S_LEVEL));
        int[] off0 = src.ints(info.section(S_L0_OFF));
        int[] edges0 = src.ints(info.section(S_L0_EDGES));
        int[] upIdx = src.ints(info.section(S_UP_IDX));
        int[] upOff = src.ints(info.section(S_UP_OFF));
        int[] upEdges = src.ints(info.section(S_UP_EDGES));
        byte[] codes = null;
        float[] qbase = null,
            qdelta = null,
            qnorm = null;
        if (info.section(S_SQ8_CODES) != null) {
            codes = src.bytes(info.section(S_SQ8_CODES));
            float[] prm = src.floats(info.section(S_SQ8_PARAMS));
            qbase = Arrays.copyOfRange(prm, 0, n);
            qdelta = Arrays.copyOfRange(prm, n, 2 * n);
            qnorm = Arrays.copyOfRange(prm, 2 * n, 3 * n);
        }
        // cheap structure checks that hold whether or not the CRCs were verified
        if (off0[0] != 0 || off0[n] != edges0.length) throw new CorruptException("layer 0 offsets disagree with the edge count", "L0_OFF");
        for (int i = 0; i < n; i++) {
            int r = byId[i];
            if (r < 0 || r >= n) throw new CorruptException("row " + r + " out of range", "BYID");
            if (i > 0 && ids[r] <= ids[byId[i - 1]]) throw new CorruptException("rows are not in strictly increasing id order", "BYID");
        }
        // the mapping comes last: a file that fails a check above is never mapped
        SealedVectors vectors = codesOnly ? new SealedVectors.Codes(codes, qbase, qdelta, n, info.dim()) : vec16 != null ? vec16 : vec;
        if (vectors == null) vectors = SealedVectors.Mapped.map(ch, vecSection.offset(), n, info.dim(), maxPieceBytes);
        SealedGraph g = new SealedGraph(
            info.dim(),
            info.metric(),
            info.params(),
            n,
            vectors,
            codes,
            qbase,
            qdelta,
            qnorm,
            ids,
            level,
            off0,
            edges0,
            upIdx,
            upOff,
            upEdges,
            info.entryRow(),
            info.maxLevel(),
            byId
        );
        return new Loaded(g, vers, info);
    }

    /** reads sections into typed arrays through a reusable little-endian chunk buffer, checksumming when asked */
    private static final class Src {

        final FileChannel ch;
        final boolean verify;
        final ByteBuffer buf = ByteBuffer.allocate(1 << 20).order(ByteOrder.LITTLE_ENDIAN);
        final CRC32C crc = new CRC32C();

        Src(FileChannel ch, boolean verify) {
            this.ch = ch;
            this.verify = verify;
        }

        /** reads exactly {@code bytes} bytes at {@code pos} into buf, which is then positioned at 0 with that limit */
        private void fill(long pos, int bytes) throws IOException {
            buf.clear();
            buf.limit(bytes);
            long p = pos;
            while (buf.hasRemaining()) {
                int r = ch.read(buf, p);
                if (r < 0) throw new CorruptException("unexpected end of file at byte " + p);
                p += r;
            }
            buf.flip();
            if (verify) crc.update(buf.array(), 0, bytes);
        }

        private void check(SegmentInfo.Section s) throws CorruptException {
            if (verify && (int) crc.getValue() != s.crc()) throw new CorruptException("CRC32C mismatch", sectionName(s.id()));
        }

        /** checksums a section that is not read into an array; reads nothing when the CRCs are not verified */
        void checkOnly(SegmentInfo.Section s) throws IOException {
            if (!verify) return;
            crc.reset();
            for (long done = 0; done < s.length(); ) {
                int c = (int) Math.min(buf.capacity(), s.length() - done);
                fill(s.offset() + done, c);
                done += c;
            }
            check(s);
        }

        long[] longs(SegmentInfo.Section s) throws IOException {
            final int count = (int) s.count();
            long[] a = new long[count];
            crc.reset();
            final int per = buf.capacity() / 8;
            long pos = s.offset();
            for (int i = 0; i < count; ) {
                int c = Math.min(per, count - i);
                fill(pos, c * 8);
                buf.asLongBuffer().get(a, i, c);
                pos += (long) c * 8;
                i += c;
            }
            check(s);
            return a;
        }

        int[] ints(SegmentInfo.Section s) throws IOException {
            final int count = (int) s.count();
            int[] a = new int[count];
            crc.reset();
            final int per = buf.capacity() / 4;
            long pos = s.offset();
            for (int i = 0; i < count; ) {
                int c = Math.min(per, count - i);
                fill(pos, c * 4);
                buf.asIntBuffer().get(a, i, c);
                pos += (long) c * 4;
                i += c;
            }
            check(s);
            return a;
        }

        float[] floats(SegmentInfo.Section s) throws IOException {
            final int count = (int) s.count();
            float[] a = new float[count];
            crc.reset();
            final int per = buf.capacity() / 4;
            long pos = s.offset();
            for (int i = 0; i < count; ) {
                int c = Math.min(per, count - i);
                fill(pos, c * 4);
                buf.asFloatBuffer().get(a, i, c);
                pos += (long) c * 4;
                i += c;
            }
            check(s);
            return a;
        }

        /** the vector section, read into the arrays of {@link SealedVectors.OnHeap} (none of them humongous, #367), checksummed as one section */
        SealedVectors.OnHeap vectors(SegmentInfo.Section s, int n, int dim) throws IOException {
            final SealedVectors.OnHeap v = SealedVectors.OnHeap.allocate(n, dim);
            crc.reset();
            final int per = buf.capacity() / 4;
            long pos = s.offset();
            for (int i = 0; i < v.chunks(); i++) {
                final float[] a = v.chunk(i);
                for (int at = 0; at < a.length; ) {
                    int c = Math.min(per, a.length - at);
                    fill(pos, c * 4);
                    buf.asFloatBuffer().get(a, at, c);
                    pos += (long) c * 4;
                    at += c;
                }
            }
            check(s);
            return v;
        }

        /** the fp16 vector section (VEC16), read into the arrays of {@link SealedVectors.Half}, checksummed as one section */
        SealedVectors.Half halves(SegmentInfo.Section s, int n, int dim) throws IOException {
            final SealedVectors.Half v = SealedVectors.Half.allocate(n, dim);
            crc.reset();
            final int per = buf.capacity() / 2;
            long pos = s.offset();
            for (int i = 0; i < v.chunks(); i++) {
                final short[] a = v.chunk(i);
                for (int at = 0; at < a.length; ) {
                    int c = Math.min(per, a.length - at);
                    fill(pos, c * 2);
                    buf.asShortBuffer().get(a, at, c);
                    pos += (long) c * 2;
                    at += c;
                }
            }
            check(s);
            return v;
        }

        byte[] bytes(SegmentInfo.Section s) throws IOException {
            final int count = (int) s.count();
            byte[] a = new byte[count];
            crc.reset();
            final int per = buf.capacity();
            long pos = s.offset();
            for (int i = 0; i < count; ) {
                int c = Math.min(per, count - i);
                fill(pos, c);
                buf.get(a, i, c);
                pos += c;
                i += c;
            }
            check(s);
            return a;
        }
    }
}
