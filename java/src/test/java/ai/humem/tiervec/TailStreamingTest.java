package ai.humem.tiervec;

import static org.junit.jupiter.api.Assertions.assertArrayEquals;
import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertThrows;
import static org.junit.jupiter.api.Assertions.assertTrue;
import static org.junit.jupiter.api.Assumptions.assumeFalse;

import ai.humem.tiervec.SegmentFormat.CorruptException;
import java.io.IOException;
import java.io.RandomAccessFile;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.List;
import java.util.Random;
import org.junit.jupiter.api.AfterEach;
import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.io.TempDir;

/**
 * The tail section of a generation file is never held as one array: it is written and read through a buffer (#612, review round 2). The buffer
 * is made tiny here, so that every kind of value crosses a buffer boundary, and the file must be the same bytes whatever the buffer. The size of
 * a tail is not limited by one array: a section above 2^31 bytes is accepted by length arithmetic (a sparse file), and only the body is capped.
 */
class TailStreamingTest {

    @TempDir
    Path tmp;

    private static final int DIM = 5;
    private final Manifest.Fingerprint fp = new Manifest.Fingerprint(DIM, Metric.L2, 16, 64, false, false);
    private final int saved = TailFile.bufferSize;

    @AfterEach
    void restore() {
        TailFile.bufferSize = saved;
    }

    private static TailFile.Rows rows(int n, long seed) {
        Random r = new Random(seed);
        long[] ids = new long[n];
        long[] vers = new long[n];
        float[][] vecs = new float[n][DIM];
        for (int i = 0; i < n; i++) {
            ids[i] = r.nextLong();
            vers[i] = i + 1;
            for (int j = 0; j < DIM; j++) vecs[i][j] = Float.intBitsToFloat(r.nextInt());
        }
        return new TailFile.Rows(ids, vers, vecs);
    }

    private Manifest publish(Path dir, TailFile.Rows tail) throws IOException {
        Files.createDirectories(dir);
        Manifest in = new Manifest(1, Manifest.NONE, Manifest.NONE, tail.size(), 1, fp, List.of(), 0, 0, 0, 0, 0, 0, Manifest.FORMAT_MAJOR);
        return Manifest.publish(dir, in, null, tail, FaultHook.NONE);
    }

    @Test
    void theFileIsTheSameForEveryBufferAndReadsBackAcrossTheBoundaries() throws IOException {
        final TailFile.Rows tail = rows(333, 7);
        byte[] reference = null;
        for (int buf : new int[] { 1 << 20, 8, 9, 12, 13, 40, 41, 64, 1000 }) {
            TailFile.bufferSize = buf;
            Path dir = tmp.resolve("buf" + buf);
            Manifest m = publish(dir, tail);
            byte[] file = GenFile.bytes(dir, m);
            if (reference == null) reference = file;
            assertArrayEquals(reference, file, "buffer " + buf);
            assertEquals(m.tailLength(), TailFile.length(DIM, tail.size()));
            for (int readBuf : new int[] { 8, 11, 4096, 1 << 20 }) {
                TailFile.bufferSize = readBuf;
                TailFile.Rows back = Manifest.readTail(dir, m);
                assertTrue(tail.sameAs(back), "written with " + buf + ", read with " + readBuf);
                assertEquals(m, Manifest.readLatest(dir));
            }
            TailFile.bufferSize = buf;
            assertTrue(Manifest.holds(dir, m, null, tail), "holds with buffer " + buf);
            assertTrue(!Manifest.holds(dir, m, null, rows(333, 8)), "other rows");
        }
    }

    @Test
    void aDamagedByteIsFoundWhateverTheBuffer() throws IOException {
        TailFile.bufferSize = 13;
        Path dir = tmp.resolve("damaged");
        Manifest m = publish(dir, rows(50, 3));
        GenFile.flip(dir, m, GenFile.tailStart(m) + TailFile.HEADER_LEN + 21);
        assertThrows(CorruptException.class, () -> Manifest.readTail(dir, m));
    }

    @Test
    void aTailAbove2To31BytesIsAcceptedAndOnlyTheBodyIsCapped() throws IOException {
        assumeFalse(SegmentFormat.WINDOWS, "needs a sparse file");
        Path dir = tmp.resolve("big");
        Manifest m = publish(dir, rows(4, 1));
        final long n = 60_000_000L; // 60 M rows of dimension 5: 1.44 G bytes of vectors and 960 M bytes of ids and versions
        final long len = TailFile.length(DIM, n);
        assertTrue(len > 1L << 31, "the section is above 2^31 bytes: " + len);
        Manifest big = new Manifest(
            m.generation(),
            m.epoch(),
            m.hwm(),
            m.versionCounter(),
            m.nextSegId(),
            fp,
            m.entries(),
            m.tombGeneration(),
            m.tombLength(),
            m.tombCrc(),
            n,
            len,
            0,
            m.major()
        );
        byte[] head = big.encode(Manifest.FORMAT_MAJOR, Manifest.FORMAT_MINOR);
        byte[] tomb = GenFile.tomb(dir, m);
        ByteBuffer h = ByteBuffer.allocate(TailFile.HEADER_LEN).order(ByteOrder.LITTLE_ENDIAN);
        h.put(TailFile.MAGIC)
            .putShort((short) TailFile.MAJOR)
            .putShort((short) TailFile.MINOR)
            .putInt(TailFile.HEADER_LEN);
        h.putLong(big.generation()).putLong(n).putInt(DIM);
        h.putInt(SegmentFormat.crc32c(h.array(), 0, TailFile.HEADER_LEN - 4));
        Path file = GenFile.path(dir, m);
        Files.delete(file);
        try (RandomAccessFile f = new RandomAccessFile(file.toFile(), "rw")) {
            f.write(head);
            f.write(tomb);
            f.write(h.array());
            f.setLength(head.length + tomb.length + len);
        }
        Manifest loaded = Manifest.readLatest(dir); // the header and the lengths only: no row is read
        assertEquals(n, loaded.tailRows());
        assertEquals(len, loaded.tailLength());
        // a body above the cap is refused before anything of it is read
        Path capped = tmp.resolve("capped");
        Files.createDirectories(capped);
        ByteBuffer frame = ByteBuffer.allocate(16).order(ByteOrder.LITTLE_ENDIAN);
        frame
            .put(new byte[] { 'T', 'V', 'M', 'A', 'N', '0', '0', '1' })
            .putShort((short) Manifest.FORMAT_MAJOR)
            .putShort((short) 0)
            .putInt(65 << 20);
        Files.write(capped.resolve(Manifest.manifestName(1)), frame.array());
        assertThrows(CorruptException.class, () -> Manifest.readLatest(capped));
    }

    @Test
    void aBodyAboveTheCapFailsTheCheckpointAndTheOldGenerationStillOpens() throws IOException {
        Path dir = tmp.resolve("cap");
        Manifest one = publish(dir, rows(3, 5));
        final int count = (int) ((Manifest.MAX_BODY - 124) / 48) + 1; // the smallest number of segments whose body is above the cap
        List<Manifest.Entry> entries = new java.util.ArrayList<>(count);
        for (int i = 0; i < count; i++) entries.add(new Manifest.Entry(i + 1, 1, 1, 0, 1, 1));
        Manifest two = Manifest.of(2, fp, entries);
        IllegalArgumentException e = assertThrows(IllegalArgumentException.class, () -> Manifest.publish(dir, two, FaultHook.NONE));
        assertTrue(e.getMessage().contains("nothing was published"), e.getMessage());
        assertEquals(one, Manifest.readLatest(dir));
        try (var files = Files.list(dir)) {
            assertEquals(
                List.of(Manifest.manifestName(1)),
                files
                    .map(f -> f.getFileName().toString())
                    .sorted()
                    .toList()
            );
        }
    }
}
