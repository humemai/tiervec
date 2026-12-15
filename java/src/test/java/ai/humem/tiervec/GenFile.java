package ai.humem.tiervec;

import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.Arrays;

/**
 * Test helper for the generation file {@code manifest-<generation>.tvm}: the manifest, then the tombstone section, then the tail section.
 * It reads the sections out of the file and puts changed sections back, with the manifest fields that describe them made consistent.
 */
final class GenFile {

    private GenFile() {}

    static Path path(Path dir, Manifest m) {
        return dir.resolve(Manifest.manifestName(m.generation()));
    }

    static byte[] bytes(Path dir, Manifest m) throws IOException {
        return Files.readAllBytes(path(dir, m));
    }

    /** the first byte of the tombstone section */
    static int tombStart(Manifest m) {
        return 124 + 48 * m.entries().size() + 4; // the body this code writes (fixed fields, entries) and its CRC
    }

    /** the first byte of the tail section (the end of the tombstone section) */
    static int tailStart(Manifest m) {
        return tombStart(m) + (int) m.tombLength();
    }

    static byte[] tomb(Path dir, Manifest m) throws IOException {
        return Arrays.copyOfRange(bytes(dir, m), tombStart(m), tailStart(m));
    }

    static byte[] tail(Path dir, Manifest m) throws IOException {
        byte[] raw = bytes(dir, m);
        return Arrays.copyOfRange(raw, tailStart(m), raw.length);
    }

    /** the generation file of {@code m} with its manifest part replaced by {@code head} and its tombstone and tail sections kept */
    static void rewriteHead(Path dir, Manifest m, byte[] head) throws IOException {
        byte[] raw = bytes(dir, m);
        int rest = raw.length - tombStart(m);
        byte[] whole = new byte[head.length + rest];
        System.arraycopy(head, 0, whole, 0, head.length);
        System.arraycopy(raw, tombStart(m), whole, head.length, rest);
        Files.write(path(dir, m), whole);
    }

    /** changes one byte of the file at {@code at} and writes it back, with no field of the manifest changed */
    static void flip(Path dir, Manifest m, int at) throws IOException {
        byte[] raw = bytes(dir, m);
        raw[at] ^= 0x5A;
        Files.write(path(dir, m), raw);
    }

    /** cuts the file to {@code length} bytes */
    static void truncate(Path dir, Manifest m, int length) throws IOException {
        Files.write(path(dir, m), Arrays.copyOf(bytes(dir, m), length));
    }

    /**
     * Writes the generation file of {@code m} again with these sections ({@code tail} null or empty for none), and the manifest fields that describe
     * them set to match: lengths, the tombstone CRC, the tail CRC (of the bytes after the tail header, whose length is read from the section). The
     * body CRC is the manifest's own. Returns the manifest as written.
     */
    static Manifest replace(Path dir, Manifest m, byte[] tomb, byte[] tail) throws IOException {
        boolean noTail = tail == null || tail.length == 0;
        int tailCrc = 0;
        long tailRows = 0;
        if (!noTail) {
            int hl = java.nio.ByteBuffer.wrap(tail).order(java.nio.ByteOrder.LITTLE_ENDIAN).getInt(TailFile.H_LEN);
            java.util.zip.CRC32C c = new java.util.zip.CRC32C();
            c.update(tail, hl, tail.length - hl);
            tailCrc = (int) c.getValue();
            tailRows = m.tailRows() > 0 ? m.tailRows() : 1;
        }
        Manifest out = new Manifest(
            m.generation(),
            m.epoch(),
            m.hwm(),
            m.versionCounter(),
            m.nextSegId(),
            m.fingerprint(),
            m.entries(),
            m.generation(),
            tomb.length,
            Manifest.tombChecksum(tomb),
            tailRows,
            noTail ? 0 : tail.length,
            tailCrc,
            Manifest.FORMAT_MAJOR
        );
        byte[] head = out.encode(Manifest.FORMAT_MAJOR, Manifest.FORMAT_MINOR);
        byte[] whole = new byte[head.length + tomb.length + (noTail ? 0 : tail.length)];
        System.arraycopy(head, 0, whole, 0, head.length);
        System.arraycopy(tomb, 0, whole, head.length, tomb.length);
        if (!noTail) System.arraycopy(tail, 0, whole, head.length + tomb.length, tail.length);
        Files.write(path(dir, m), whole);
        return out;
    }
}
