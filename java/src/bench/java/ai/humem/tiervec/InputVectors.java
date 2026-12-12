package ai.humem.tiervec;

import java.io.IOException;
import java.io.RandomAccessFile;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.nio.channels.FileChannel;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.StandardOpenOption;
import java.util.ArrayList;
import java.util.List;

/**
 * The input rows of {@link ScaleGate} (issue #321), read from their files with direct I/O, so that millions of vectors take no heap and no
 * page cache beside the index that is measured. Where a file system has no direct I/O the files are read through the page cache, and the
 * caller measures what stayed in it.
 *
 * <p>The rows are those of one or more parts, in the order given, separated by commas; {@code part@r} skips the first {@code r} rows of a
 * part. A part is one of: a {@code .fbin} file of big-ann-benchmarks (uint32 rows, uint32 dimension, float32 values, little endian, row after
 * row), also a downloaded prefix of one, which is read up to its last whole row; a multi-vector file of the Caselaw set (uint32 documents,
 * uint32 dimension, uint32 vectors, uint32 vectors per document for every document, then the float32 values; every vector is a row); or the
 * directory of a prepared set ({@link RealData}), whose {@code vectors.f32} has no header. {@link #get} may be called from any thread.
 */
final class InputVectors {
    final int dim, rows;
    /** the files of the parts */
    final List<Path> files = new ArrayList<>();
    /** true when every file is read with direct I/O */
    final boolean direct;

    private final List<Part> parts = new ArrayList<>();
    private final ThreadLocal<Reader> readers = ThreadLocal.withInitial(Reader::new);
    private int align = 4096;

    /** {@code rows} rows of a file from the byte {@code offset}, the first of them being row {@code first} of the whole set */
    private record Part(FileChannel channel, long offset, int first, int rows) {}

    private record Layout(Path file, long offset, int dim, long rows) {}

    private InputVectors(String spec) throws IOException {
        long total = 0;
        int d = 0;
        boolean all = true;
        for (String item : spec.split(",")) {
            int at = item.lastIndexOf('@');
            long skip = at < 0 ? 0 : Long.parseLong(item.substring(at + 1));
            Layout l = layout(Path.of(at < 0 ? item : item.substring(0, at)));
            if (d != 0 && l.dim != d)
                throw new IllegalArgumentException(l.file + " has dimension " + l.dim + ", the parts before it " + d);
            d = l.dim;
            long take = l.rows - skip;
            if (skip < 0 || take < 1 || total + take > Integer.MAX_VALUE)
                throw new IllegalArgumentException(item + ": " + l.file + " holds " + l.rows + " rows");
            align = Math.max(align, (int) Files.getFileStore(l.file).getBlockSize());
            FileChannel ch = openDirect(l.file);
            if (ch == null) {
                all = false;
                ch = FileChannel.open(l.file, StandardOpenOption.READ);
            }
            parts.add(new Part(ch, l.offset + skip * d * 4, (int) total, (int) take));
            files.add(l.file);
            total += take;
        }
        dim = d;
        rows = (int) total;
        direct = all;
    }

    static InputVectors open(String spec) throws IOException {
        return new InputVectors(spec);
    }

    /** a channel that bypasses the page cache, or null where the file system refuses one */
    private FileChannel openDirect(Path file) throws IOException {
        FileChannel ch = null;
        try {
            ch = FileChannel.open(file, StandardOpenOption.READ, com.sun.nio.file.ExtendedOpenOption.DIRECT);
            ByteBuffer probe = ByteBuffer.allocateDirect(2 * align).alignedSlice(align);
            probe.limit(align);
            ch.read(probe, 0);
            return ch;
        } catch (IOException | UnsupportedOperationException e) {
            if (ch != null) ch.close();
            return null;
        }
    }

    private static Layout layout(Path file) throws IOException {
        if (Files.isDirectory(file)) {
            RealData real = RealData.open(file);
            return new Layout(file.resolve(RealData.VECTORS), 0, real.dim, real.count);
        }
        byte[] b = new byte[12];
        try (RandomAccessFile f = new RandomAccessFile(file.toFile(), "r")) {
            f.read(b);
        }
        ByteBuffer head = ByteBuffer.wrap(b).order(ByteOrder.LITTLE_ENDIAN);
        long a = Integer.toUnsignedLong(head.getInt()),
                dim = Integer.toUnsignedLong(head.getInt()),
                c = Integer.toUnsignedLong(head.getInt());
        long size = Files.size(file);
        if (a < 1 || dim < 1 || dim > 1 << 16)
            throw new IllegalArgumentException(file + ": not a vector file (header: " + a + ", " + dim + ")");
        if (size != 8 + a * dim * 4 && size == 12 + 4 * a + c * dim * 4)
            return new Layout(file, 12 + 4 * a, (int) dim, c); // Caselaw, multi-vector
        long whole = Math.min(a, (size - 8) / (dim * 4));
        return new Layout(file, 8, (int) dim, whole);
    }

    /** copies row {@code row} into {@code into} (length {@code dim}) and returns it */
    float[] get(int row, float[] into) {
        if (row < 0 || row >= rows) throw new IndexOutOfBoundsException("row " + row + " of " + rows);
        int p = parts.size() - 1;
        while (parts.get(p).first > row) p--;
        Part part = parts.get(p);
        long at = part.offset + (long) (row - part.first) * dim * 4;
        try {
            readers.get().window(part, at, dim * 4).asFloatBuffer().get(into, 0, dim);
        } catch (IOException e) {
            throw new java.io.UncheckedIOException(e);
        }
        return into;
    }

    /** one aligned piece of a file in a buffer of the reading thread */
    private final class Window {
        final ByteBuffer buffer;
        Part part;
        long from, to;

        Window(int bytes) {
            buffer = ByteBuffer.allocateDirect(bytes + align).alignedSlice(align);
        }

        boolean holds(Part p, long at, int length) {
            return part == p && at >= from && at + length <= to;
        }

        void read(Part p, long at, int length, int atLeast) throws IOException {
            long start = at / align * align;
            int want = (int)
                    Math.min(buffer.capacity(), Math.max(atLeast, (at + length - start + align - 1) / align * align));
            buffer.clear().limit(want);
            part = null;
            while (start + buffer.position() < at + length)
                if (p.channel.read(buffer, start + buffer.position()) < 0)
                    throw new IOException("a vector file ends early at byte " + (start + buffer.position()));
            part = p;
            from = start;
            to = start + buffer.position();
        }

        ByteBuffer slice(long at, int length) {
            return buffer.slice((int) (at - from), length).order(ByteOrder.LITTLE_ENDIAN);
        }
    }

    /** a large window for rows that are read in order, and a small one, so that a row out of order does not throw the large one away */
    private final class Reader {
        private final int large = Math.max(4 << 20, (dim * 4 / align + 2) * align);
        private final Window stream = new Window(large), single = new Window((dim * 4 / align + 2) * align);
        private long nextSingle = -1;

        ByteBuffer window(Part p, long at, int length) throws IOException {
            if (stream.holds(p, at, length)) return stream.slice(at, length);
            // forward from the large window, or the second row in a row of a new place: read ahead there
            boolean forward = stream.part == null
                    || (stream.part == p && at >= stream.from && at < stream.to + large)
                    || at == nextSingle;
            if (forward) {
                stream.read(p, at, length, large);
                return stream.slice(at, length);
            }
            if (!single.holds(p, at, length)) single.read(p, at, length, 0);
            nextSingle = at + length;
            return single.slice(at, length);
        }
    }

    /**
     * The published exact answers of a big-ann-benchmarks ground truth file: uint32 queries, uint32 k, then queries x k uint32 ids, best first,
     * then (optionally) as many float32 scores, which are not read. The first {@code nq} queries and the first {@code k} ids of each; every id
     * must be below {@code rows}, so a file that belongs to a longer prefix of the set is refused.
     */
    static long[][] truth(Path file, int nq, int k, int rows) throws IOException {
        ByteBuffer all;
        long size = Files.size(file);
        try (FileChannel ch = FileChannel.open(file, StandardOpenOption.READ)) {
            all = ByteBuffer.allocate(8).order(ByteOrder.LITTLE_ENDIAN);
            while (all.hasRemaining()) if (ch.read(all) < 0) throw new IOException(file + " has no header");
            long have = Integer.toUnsignedLong(all.getInt(0)),
                    width = Integer.toUnsignedLong(all.getInt(4)),
                    ids = have * width * 4;
            if (nq > have || k > width || (size != 8 + ids && size != 8 + 2 * ids))
                throw new IllegalArgumentException(file + ": " + have + " queries x " + width + " answers in " + size
                        + " bytes, the run needs " + nq + " x " + k);
            long[][] t = new long[nq][k];
            ByteBuffer row = ByteBuffer.allocate(k * 4).order(ByteOrder.LITTLE_ENDIAN);
            for (int q = 0; q < nq; q++) {
                row.clear();
                while (row.hasRemaining())
                    if (ch.read(row, 8 + q * width * 4 + row.position()) < 0)
                        throw new IOException(file + " ends early at query " + q);
                for (int j = 0; j < k; j++) {
                    t[q][j] = Integer.toUnsignedLong(row.getInt(j * 4));
                    if (t[q][j] >= rows)
                        throw new IllegalArgumentException(
                                file + ": query " + q + " has the id " + t[q][j] + ", the run loads " + rows + " rows");
                }
            }
            return t;
        }
    }
}
