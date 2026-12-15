package ai.humem.tiervec;

import ai.humem.tiervec.SegmentFormat.CorruptException;
import ai.humem.tiervec.SegmentFormat.UnsupportedException;
import java.io.IOException;
import java.nio.BufferUnderflowException;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.nio.channels.FileChannel;
import java.nio.file.DirectoryStream;
import java.nio.file.FileAlreadyExistsException;
import java.nio.file.FileSystemException;
import java.nio.file.Files;
import java.nio.file.LinkOption;
import java.nio.file.NoSuchFileException;
import java.nio.file.Path;
import java.nio.file.StandardCopyOption;
import java.nio.file.StandardOpenOption;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.Comparator;
import java.util.HashSet;
import java.util.List;
import java.util.Locale;
import java.util.Objects;
import java.util.Set;
import java.util.concurrent.ConcurrentHashMap;
import java.util.regex.Matcher;
import java.util.regex.Pattern;

/**
 * One generation of the index directory: which segment files are live, the tombstone file that goes with them, the tail file when the tier
 * had rows outside its segments, and a fingerprint of the data-affecting configuration. A manifest is a file
 * {@code manifest-<generation>.tvm} that is written once under a temporary name and renamed into place; it is never modified. The newest
 * generation that validates is the live one.
 *
 * <p>{@code epoch} is the host's id epoch and {@code hwm} the high-water id, the largest id that the segments or the tail of the generation
 * hold; both are {@link #NONE} for a tier that never had an epoch. {@code versionCounter} restores the tier's version counter;
 * {@code nextSegId} is the smallest segment id not used by this generation. {@code tombGeneration}, {@code tombLength} and {@code tombCrc}
 * describe the tombstone file the manifest names: since major 2 {@code tombCrc} is the CRC32C of that file without its last 4 bytes, which
 * are its own checksum; in major 1 it was the CRC32C of the whole file, which comes out the same for any content (#173). {@code tailRows},
 * {@code tailLength} and {@code tailCrc} describe the tail file of the same generation ({@code tailCrc} is the CRC32C of its rows); all
 * three are 0 when the tail was empty, and then there is no tail file. {@link #publish} fills in the fields of both files. {@code major} is
 * the major version of the manifest, which says what {@code tombCrc} covers; a manifest of major 1 has no tail fields.
 */
@Internal
public record Manifest(
    long generation,
    long epoch,
    long hwm,
    long versionCounter,
    long nextSegId,
    Fingerprint fingerprint,
    List<Entry> entries,
    long tombGeneration,
    long tombLength,
    int tombCrc,
    long tailRows,
    long tailLength,
    int tailCrc,
    int major
) {
    /** a value that was not set (the epoch and the high-water id of a tier that never had an epoch) */
    public static final long NONE = Long.MIN_VALUE;
    /**
     * The version of the generation file that this code writes and reads. A reader refuses any other major (older layouts are not read) and
     * opens a larger minor, like the segment format. Major 3 is the layout with the tombstones and the tail inside the generation file; majors
     * 1 and 2 kept them in files of their own and are refused.
     */
    public static final int FORMAT_MAJOR = 3,
        FORMAT_MINOR = 0;
    /** the version of the tombstone section, which has its own number */
    static final int TOMB_MAJOR = 1,
        TOMB_MINOR = 0;

    private static final byte[] MAGIC = { 'T', 'V', 'M', 'A', 'N', '0', '0', '1' };
    private static final byte[] TOMB_MAGIC = { 'T', 'V', 'T', 'O', 'M', 'B', '0', '1' };
    private static final Pattern MANIFEST_NAME = Pattern.compile("manifest-(\\d{20})\\.tvm");
    private static final Pattern GEN_FILE = Pattern.compile("(manifest|tomb|tail)-(\\d{20})\\.(tvm|tvd|tvt)(\\.tmp)?");
    private static final Pattern SEG_FILE = Pattern.compile("seg-(\\d{6,19})\\.tvs(\\.tmp)?");
    /** bytes of the body before the entries */
    private static final int FIXED_BODY = 124;
    /** magic, major, minor and body length: the part of a manifest that is the same in every version */
    private static final int FRAME = 16;
    private static final int ENTRY_BYTES = 48;
    /** the most that a reader holds of the manifest body, and so the most that a writer publishes: a generation that cannot be read is data loss */
    static final long MAX_BODY = 64L << 20;
    /** the cap that {@link #checkBodyCap} applies; tests lower it to refuse a checkpoint without building {@code MAX_BODY / 48} segments */
    static volatile long bodyCapForWrite = MAX_BODY;

    /**
     * Refuses a generation of {@code entries} segments whose manifest body would be above the cap that a reader accepts. A checkpoint calls it
     * before it writes any segment file, so a refusal leaves nothing behind (#618).
     */
    static void checkBodyCap(long generation, int entries) {
        final long body = FIXED_BODY + ENTRY_BYTES * (long) entries;
        if (body > bodyCapForWrite) throw new IllegalArgumentException(
            "the manifest of generation " +
                generation +
                " would be " +
                body +
                " bytes for " +
                entries +
                " segments, above the limit of " +
                bodyCapForWrite +
                "; nothing was published"
        );
    }

    /**
     * The directories, by real path, in which a publish or a flush of this process threw an {@code IOException} and no publish has succeeded
     * since. A system may drop what a failed flush could not write and report success for the next one, so {@link #holds} accepts no generation
     * there: the next checkpoint writes one.
     */
    private static final Set<Path> FAILED = ConcurrentHashMap.newKeySet();

    /** the data-affecting configuration: segments built with other values are not this index's. efSearch is a search knob and is not part of it. */
    /** {@code sq8Only} is bit 1 of the SQ8 byte: a tail-only checkpoint has no segment to say that the index keeps only codes, so the manifest does */
    public record Fingerprint(int dim, Metric metric, int M, int efConstruction, boolean sq8, boolean sq8Only) {}

    /** one live segment file {@code seg-<segId>.tvs} and what its header and footer said when it was written */
    public record Entry(long segId, long n, long fileLength, int headerCrc, long verMin, long verMax) {}

    public Manifest {
        Objects.requireNonNull(fingerprint, "fingerprint");
        entries = List.copyOf(entries);
        if (generation < 0 || nextSegId < 0 || tombGeneration < 0) throw new IllegalArgumentException("negative generation or id");
        if (tailRows < 0 || tailLength < 0 || (tailRows == 0) != (tailLength == 0)) throw new IllegalArgumentException("tail rows and tail length disagree");
    }

    /** a manifest with epoch and high-water id unset and {@code nextSegId} above every listed segment; publish fills the tombstone and tail fields */
    public static Manifest of(long generation, Fingerprint fingerprint, List<Entry> entries) {
        long next = 1;
        for (Entry e : entries) next = Math.max(next, e.segId() + 1);
        return new Manifest(generation, NONE, NONE, 0L, next, fingerprint, entries, 0L, 0L, 0, 0L, 0L, 0, FORMAT_MAJOR);
    }

    public static String manifestName(long generation) {
        return String.format(Locale.ROOT, "manifest-%020d.tvm", generation);
    }

    public static String segName(long segId) {
        return String.format(Locale.ROOT, "seg-%06d.tvs", segId);
    }

    // ---- publish ----

    /**
     * Makes {@code m} the live generation. The segment files it names must already exist, written and flushed (SegmentWriter does that).
     * The generation is one file: the manifest, then the tombstone section, then the tail section. Order: write the whole file under a
     * temporary name, flush it, rename it to its final name, flush the directory: two flushes when the caller knows the generation it replaces to be
     * durable, three otherwise (the directory is flushed before the rename, see {@link #publish(Path, Manifest, long[][], TailFile.Rows, FaultHook, boolean)}). The hook is called after each step. Nothing is
     * cleaned up here: {@link #gc} removes what the new manifest no longer names, once the caller has switched to the new generation.
     *
     * @return the manifest as written (with the tombstone and tail fields filled in)
     */
    public static Manifest publish(Path dir, Manifest m, FaultHook hook) throws IOException {
        return publish(dir, m, null, TailFile.Rows.NONE, hook);
    }

    /**
     * {@link #publish(Path, Manifest, FaultHook)} with the hidden rows that the tombstone file records. {@code hidden[i]} belongs to entry i of
     * {@code m}: one bit per row (bit {@code r & 63} of word {@code r >>> 6} is row r, set when a delete or a replace has hidden the row), in
     * {@code (n + 63) / 64} words with no bit at or above n. A null array, or a null element, hides nothing. {@code tail} holds the rows of
     * the tail file, in the order of their versions; no tail file is written when there are none.
     */
    static Manifest publish(Path dir, Manifest m, long[][] hidden, TailFile.Rows tail, FaultHook hook) throws IOException {
        return publish(dir, m, hidden, tail, hook, false);
    }

    /**
     * {@link #publish(Path, Manifest, long[][], TailFile.Rows, FaultHook)} for a caller that may know that the generation this one replaces is
     * durable: {@code fallbackDurable} is true when the caller wrote or flushed that generation itself, it is still the newest in {@code dir}, and
     * its file and the directory were flushed. Then the flush of the directory before the rename is skipped: if a power cut loses the names of the
     * new segment files while the rename survives, the readers skip this generation and the one before, which is durable, serves. With no such
     * generation (the first of a directory, a retry after a failed publish, the first checkpoint after an {@code open}) the directory is flushed
     * before the rename, so that the names of the segment files are durable when the new generation becomes visible.
     */
    static Manifest publish(Path dir, Manifest m, long[][] hidden, TailFile.Rows tail, FaultHook hook, boolean fallbackDurable) throws IOException {
        try {
            Manifest out = write(dir, m, hidden, tail, hook, fallbackDurable);
            FAILED.remove(key(dir)); // every file of the new generation was written anew and flushed, segments that it reuses aside
            return out;
        } catch (IOException e) {
            FAILED.add(key(dir));
            throw e;
        }
    }

    private static Path key(Path dir) {
        try {
            return dir.toRealPath();
        } catch (IOException gone) {
            return dir.toAbsolutePath().normalize();
        }
    }

    /** the steps of {@link #publish} */
    private static Manifest write(Path dir, Manifest m, long[][] hidden, TailFile.Rows tail, FaultHook hook, boolean fallbackDurable) throws IOException {
        Objects.requireNonNull(hook, "hook");
        checkBodyCap(m.generation(), m.entries().size());
        final Path fin = dir.resolve(manifestName(m.generation()));
        if (Files.exists(fin)) throw new FileAlreadyExistsException(fin.toString());
        hook.at(FaultHook.Step.SEGMENTS_WRITTEN);
        for (Entry e : m.entries()) {
            Path sp = dir.resolve(segName(e.segId()));
            long len = Files.size(sp);
            if (len != e.fileLength()) throw new CorruptException(
                "segment file " + sp.getFileName() + " has " + len + " bytes, the manifest says " + e.fileLength(),
                "MANIFEST"
            );
        }
        byte[] tomb = encodeTombstones(m.generation(), m.entries(), hidden);
        // The segment files were created before this call and their names are not flushed. With a durable generation beside it, a power cut that loses
        // one of those names makes the readers skip this generation and serve the older one. Without one the names are flushed before the rename.
        if (!fallbackDurable || FAILED.contains(key(dir))) SegmentFormat.fsyncDir(dir);
        final Path tmp = dir.resolve(manifestName(m.generation()) + ".tmp");
        Manifest out;
        try (FileChannel ch = FileChannel.open(tmp, StandardOpenOption.CREATE, StandardOpenOption.TRUNCATE_EXISTING, StandardOpenOption.WRITE)) {
            // The tail section is streamed through a buffer, at the place where it will lie, and the manifest that records its length and CRC32C is
            // written at the start of the file once they are known: the generation is never held as one array.
            final long headLen = FIXED_BODY + ENTRY_BYTES * (long) m.entries().size() + 4;
            final long tailAt = headLen + tomb.length;
            final TailFile.Written written =
                tail.size() == 0 ? new TailFile.Written(0L, 0) : TailFile.emit(m.generation(), m.fingerprint().dim(), tail, TailFile.at(ch, tailAt));
            out = withSections(m, tomb, tail.size(), written);
            final byte[] head = out.encode(FORMAT_MAJOR, FORMAT_MINOR);
            if (head.length != headLen) throw new IllegalStateException("manifest is " + head.length + " bytes, expected " + headLen);
            writeFully(ch, head, 0);
            writeFully(ch, tomb, headLen);
            hook.at(FaultHook.Step.MANIFEST_TMP_WRITTEN);
            SegmentFormat.force(ch);
        }
        hook.at(FaultHook.Step.MANIFEST_TMP_SYNCED);
        Files.move(tmp, fin, StandardCopyOption.ATOMIC_MOVE);
        hook.at(FaultHook.Step.MANIFEST_RENAMED);
        SegmentFormat.fsyncDir(dir);
        hook.at(FaultHook.Step.DIR_SYNCED_AFTER_RENAME);
        return out;
    }

    /** {@code m} with the fields that describe the tombstone section and the tail section of this generation */
    private static Manifest withSections(Manifest m, byte[] tomb, long tailRows, TailFile.Written tail) {
        return new Manifest(
            m.generation(),
            m.epoch(),
            m.hwm(),
            m.versionCounter(),
            m.nextSegId(),
            m.fingerprint(),
            m.entries(),
            m.generation(),
            tomb.length,
            tombChecksum(tomb),
            tailRows,
            tail.length(),
            tail.crc(),
            FORMAT_MAJOR
        );
    }

    private static void writeFully(FileChannel ch, byte[] b, long pos) throws IOException {
        ByteBuffer bb = ByteBuffer.wrap(b);
        while (bb.hasRemaining()) pos += ch.write(bb, pos);
    }

    // ---- read ----

    /**
     * The newest manifest in the directory that validates: magic, version, CRC32C, and every file it names present with the recorded
     * length and a valid header, footer and locator (a constant amount of work per segment, no section is read), the tombstone file as the
     * manifest describes it, and the length and header of the tail file (its rows are not read). A newer candidate that
     * fails is skipped and the next older one is tried, which is what a crash between the steps of {@link #publish} needs. Returns null when
     * the directory has no manifest file at all. Throws {@link CorruptException} when there are manifests but none validates. A manifest
     * or segment that is intact but written in a format this reader does not understand throws {@link UnsupportedException} at once and
     * is not skipped: falling back to an older generation would silently serve stale data.
     */
    public static Manifest readLatest(Path dir) throws IOException {
        List<Long> gens = generations(dir);
        if (gens.isEmpty()) return null;
        CorruptException first = null;
        for (long g : gens) {
            try {
                return load(dir, g);
            } catch (CorruptException e) {
                if (first == null) first = e;
                else first.addSuppressed(e);
            }
        }
        throw new CorruptException(
            "no valid manifest among " + gens.size() + " candidates in " + dir + "; the newest failed with: " + first.getMessage(),
            first
        );
    }

    /** true when {@code dir} is a directory that holds a manifest file, valid or not */
    static boolean hasManifest(Path dir) throws IOException {
        return Files.isDirectory(dir) && !generations(dir).isEmpty();
    }

    /**
     * True when the manifest file of the highest generation in {@code dir}, valid or not, starts with exactly {@code bytes} (the manifest
     * part of a generation file, which its tombstone and tail sections follow); false when it does not, when there is none, when it cannot be
     * read, and for null. A temporary manifest does not count.
     */
    static boolean isNewest(Path dir, byte[] bytes) {
        if (bytes == null) return false;
        try {
            List<Long> gens = generations(dir);
            if (gens.isEmpty()) return false;
            return startsWith(dir.resolve(manifestName(gens.get(0))), bytes);
        } catch (IOException e) {
            return false;
        }
    }

    private static boolean startsWith(Path p, byte[] prefix) throws IOException {
        try (FileChannel ch = FileChannel.open(p, StandardOpenOption.READ)) {
            if (ch.size() < prefix.length) return false;
            ByteBuffer b = ByteBuffer.allocate(prefix.length);
            while (b.hasRemaining()) if (ch.read(b, b.position()) < 0) return false;
            return Arrays.equals(b.array(), prefix);
        }
    }

    /** the bytes of the manifest part of the generation file of {@code m} in {@code dir}, or null when it cannot be read or does not decode to {@code m} */
    static byte[] bytesOf(Path dir, Manifest m) {
        try (FileChannel ch = FileChannel.open(dir.resolve(manifestName(m.generation())), StandardOpenOption.READ)) {
            byte[] head = readHead(ch);
            if (!decode(head, ch.size()).equals(m)) return null;
            return head; // as it is in the file, a newer minor included
        } catch (IOException e) {
            return null;
        }
    }

    /**
     * The manifest part of the generation file {@code ch} (the body and its CRC), read by the body length that the frame holds. Only this part
     * is read into memory: the body is capped at {@link #MAX_BODY}, and the sections that follow are read by position.
     */
    private static byte[] readHead(FileChannel ch) throws IOException {
        ByteBuffer first = ByteBuffer.allocate(16);
        while (first.hasRemaining()) {
            if (ch.read(first, first.position()) < 0) throw new CorruptException("manifest too short (" + ch.size() + " bytes)", "MANIFEST");
        }
        final long bodyLen = Integer.toUnsignedLong(first.order(ByteOrder.LITTLE_ENDIAN).getInt(12));
        if (bodyLen < FRAME || bodyLen > MAX_BODY) throw new CorruptException("bad manifest length", "MANIFEST");
        ByteBuffer all = ByteBuffer.allocate((int) bodyLen + 4);
        while (all.hasRemaining()) {
            if (ch.read(all, all.position()) < 0) throw new CorruptException("bad manifest length", "MANIFEST");
        }
        return all.array();
    }

    private static List<Long> generations(Path dir) throws IOException {
        List<Long> out = new ArrayList<>();
        try (DirectoryStream<Path> ds = Files.newDirectoryStream(dir)) {
            for (Path p : ds) {
                Matcher mt = MANIFEST_NAME.matcher(p.getFileName().toString());
                if (!mt.matches()) continue;
                try {
                    out.add(Long.parseLong(mt.group(1)));
                } catch (NumberFormatException e) {
                    // more digits than a long: not a file this code wrote
                }
            }
        }
        out.sort(Comparator.reverseOrder());
        return out;
    }

    private static Manifest load(Path dir, long gen) throws IOException {
        final Path p = dir.resolve(manifestName(gen));
        final Manifest m;
        final long size;
        try (FileChannel ch = FileChannel.open(p, StandardOpenOption.READ)) {
            size = ch.size();
            final byte[] head = readHead(ch);
            m = decode(head, size);
            if (m.generation() == gen) {
                parseTombstones(readSection(ch, head.length, m.tombLength(), "TOMBSTONES"), m);
                if (m.tailRows() > 0) TailFile.check(ch, head.length + m.tombLength(), m);
            }
        }
        if (m.generation() != gen) throw new CorruptException(
            "generation " + m.generation() + " inside " + p.getFileName() + " does not match its name",
            "MANIFEST"
        );
        Fingerprint fp = m.fingerprint();
        for (Entry e : m.entries()) {
            Path sp = dir.resolve(segName(e.segId()));
            SegmentInfo si;
            try {
                si = SegmentReader.inspect(sp);
            } catch (NoSuchFileException x) {
                throw new CorruptException("segment file " + sp.getFileName() + " is missing", "MANIFEST");
            }
            if (
                si.fileLength() != e.fileLength() ||
                si.headerCrc() != e.headerCrc() ||
                si.n() != e.n() ||
                si.verMin() != e.verMin() ||
                si.verMax() != e.verMax() ||
                si.dim() != fp.dim() ||
                si.metric() != fp.metric()
            ) {
                throw new CorruptException("segment file " + sp.getFileName() + " does not match its manifest entry", "MANIFEST");
            }
        }
        return m;
    }

    // ---- nothing to publish ----

    /**
     * True when the newest generation of {@code dir} is {@code m} and its file is byte for byte what this code writes for {@code m}, {@code hidden}
     * and {@code tail} (so not an older major or another minor, and the tombstone and tail sections hold exactly those rows): publishing them
     * again would record nothing new. False for anything else, a file that cannot be read included, and a directory in which a publish or a
     * flush has failed ({@link #FAILED}); the caller then publishes. Segment files are checked as {@link #load} checks them, which reads no
     * section, like a publish that reuses them. Nothing is written.
     */
    static boolean holds(Path dir, Manifest m, long[][] hidden, TailFile.Rows tail) {
        final long g = m.generation();
        if (m.tombGeneration() != g || m.tailRows() != tail.size() || FAILED.contains(key(dir))) return false;
        try {
            if (highestOnDisk(dir)[0] != g) return false; // another tier of this process has published here, or a publish was cut off
            byte[] tomb = encodeTombstones(g, m.entries(), hidden);
            byte[] head = m.encode(FORMAT_MAJOR, FORMAT_MINOR);
            Path file = dir.resolve(manifestName(g));
            try (FileChannel ch = FileChannel.open(file, StandardOpenOption.READ)) {
                final long tailLen = tail.size() == 0 ? 0 : TailFile.length(m.fingerprint().dim(), tail.size());
                if (ch.size() != head.length + tomb.length + tailLen) return false;
                if (!sameAt(ch, 0, head) || !sameAt(ch, head.length, tomb)) return false;
                if (tail.size() > 0) {
                    // the rows are encoded again and compared with the file as they come, through a buffer
                    final long[] pos = { head.length + (long) tomb.length };
                    final boolean[] same = { true };
                    TailFile.Written w = TailFile.emit(g, m.fingerprint().dim(), tail, (b, off, len) -> {
                        if (same[0] && !sameAt(ch, pos[0], Arrays.copyOfRange(b, off, off + len))) same[0] = false;
                        pos[0] += len;
                    });
                    if (!same[0] || w.length() != m.tailLength() || w.crc() != m.tailCrc()) return false;
                }
            }
            load(dir, g);
            return true;
        } catch (IOException e) {
            return false;
        }
    }

    /** true when the bytes of {@code ch} from {@code pos} are {@code want} */
    private static boolean sameAt(FileChannel ch, long pos, byte[] want) throws IOException {
        ByteBuffer b = ByteBuffer.allocate(want.length);
        while (b.hasRemaining()) if (ch.read(b, pos + b.position()) < 0) return false;
        return Arrays.equals(b.array(), want);
    }

    /**
     * Flushes the generation file of {@code m}, then the directory (not on Windows, like {@link #publish}). For a
     * generation that this process did not publish itself: a process that was killed after the rename may not have flushed it. The segment
     * files are not flushed again, as a publish that reuses them does not.
     */
    static void flush(Path dir, Manifest m) throws IOException {
        try {
            try (FileChannel ch = FileChannel.open(dir.resolve(manifestName(m.generation())), StandardOpenOption.WRITE)) {
                SegmentFormat.force(ch);
            }
        } catch (IOException e) {
            FAILED.add(key(dir));
            throw e;
        }
        flushDir(dir);
    }

    /** {@link SegmentFormat#fsyncDir}, with a failure remembered in {@link #FAILED} */
    private static void flushDir(Path dir) throws IOException {
        try {
            SegmentFormat.fsyncDir(dir);
        } catch (IOException e) {
            FAILED.add(key(dir));
            throw e;
        }
    }

    // ---- cleanup ----

    /**
     * Deletes every file of this format in the directory that {@code live} does not name: older and newer manifests, retired segment files,
     * old tombstone and tail files and temporary files. Files of other names are left alone, and so are the segment files that a tier of this
     * process has written and that wait for a checkpoint ({@code PendingSegments}). Returns how many files were deleted.
     *
     * <p>Before the first delete the directory is flushed, so that the rename of {@code live} is durable before anything that it replaced is
     * gone. {@link #publish} has done that already; an open after a process was killed between the rename and its flush has not (#125).
     *
     * <p>Windows can refuse to delete a file while it is mapped ({@link TieredIndex.VectorStorage#MAPPED}), and a mapping lasts until the
     * garbage collector has released it. So once this process has mapped a segment, a segment file that Windows does not delete stays, is
     * not counted, and a later call tries again.
     */
    public static int gc(Path dir, Manifest live) throws IOException {
        return gc(dir, live, false);
    }

    /**
     * {@link #gc(Path, Manifest)} for the caller of a {@link #publish} of {@code live} that has returned, with {@code published} true. That
     * publish flushed the directory after its rename (step 7), so the rename and every file and name of {@code live} are durable already, and
     * every delete here comes after that flush: the flush before the first delete is skipped (#226). The deletes touch only files that
     * {@code live} does not name, so no order among them, or against a later change, can take anything from {@code live}.
     */
    static int gc(Path dir, Manifest live, boolean published) throws IOException {
        Set<String> keep = new HashSet<>();
        keep.add(manifestName(live.generation()));
        for (Entry e : live.entries()) keep.add(segName(e.segId()));
        int deleted = 0;
        try (DirectoryStream<Path> ds = Files.newDirectoryStream(dir)) {
            for (Path p : ds) {
                String name = p.getFileName().toString();
                if (keep.contains(name) || !(GEN_FILE.matcher(name).matches() || SEG_FILE.matcher(name).matches())) continue;
                if (!Files.isRegularFile(p, LinkOption.NOFOLLOW_LINKS) || pending(dir, name)) continue;
                if (deleted == 0 && !published) flushDir(dir);
                try {
                    if (Files.deleteIfExists(p)) deleted++;
                } catch (FileSystemException e) {
                    if (!(SegmentFormat.WINDOWS && SealedVectors.Mapped.anyMapped() && SEG_FILE.matcher(name).matches())) throw e;
                }
            }
        }
        return deleted;
    }

    /**
     * Deletes every file of this format in {@code dir}, the manifests first so that a stop in the middle leaves no generation and not a
     * half one, then the other files. Files of other names, and the lock file, are left alone. Returns how many were deleted. The caller holds
     * the lock of the directory.
     */
    static int deleteAll(Path dir) throws IOException {
        if (!Files.isDirectory(dir)) return 0;
        List<Path> files = new ArrayList<>();
        try (DirectoryStream<Path> ds = Files.newDirectoryStream(dir)) {
            for (Path p : ds) {
                String name = p.getFileName().toString();
                if ((GEN_FILE.matcher(name).matches() || SEG_FILE.matcher(name).matches()) && Files.isRegularFile(p, LinkOption.NOFOLLOW_LINKS)) files.add(p);
            }
        }
        files.sort(Comparator.comparing((Path p) -> !p.getFileName().toString().startsWith("manifest-")).thenComparing(p -> p.getFileName().toString()));
        int deleted = 0;
        for (Path p : files) {
            try {
                if (Files.deleteIfExists(p)) deleted++;
            } catch (FileSystemException e) {
                if (!(SegmentFormat.WINDOWS && SealedVectors.Mapped.anyMapped() && SEG_FILE.matcher(p.getFileName().toString()).matches())) throw e;
            }
        }
        if (deleted > 0) flushDir(dir);
        FAILED.remove(key(dir));
        return deleted;
    }

    /**
     * The problems of the files in {@code dir}, as text: one line for each generation newer than the newest one that validates, and one for
     * a failure of that generation under a full check (the manifest, every section of every segment file against its CRC, the tombstone file,
     * the tail file). An empty list means that {@link TieredIndex#open} reads the directory. Never throws for what is in the directory: a
     * damaged, truncated, forged, or newer file is a line.
     */
    static List<String> verify(Path dir) {
        List<String> out = new ArrayList<>();
        try {
            if (!Files.isDirectory(dir)) {
                out.add("the directory " + dir + " does not exist");
                return out;
            }
            List<Long> gens = generations(dir);
            if (gens.isEmpty()) {
                out.add("no manifest in " + dir);
                return out;
            }
            Manifest ok = null;
            for (long g : gens) {
                try {
                    Manifest m = load(dir, g);
                    checkFully(dir, m);
                    ok = m;
                    break;
                } catch (IOException | RuntimeException e) {
                    out.add(manifestName(g) + ": " + describe(e));
                }
            }
            if (ok == null) out.add("no generation validates");
            else if (!out.isEmpty()) out.add("generation " + ok.generation() + " is the newest that validates");
        } catch (IOException | RuntimeException e) {
            out.add("cannot read " + dir + ": " + describe(e));
        }
        return out;
    }

    private static String describe(Exception e) {
        return e.getClass().getSimpleName() + ": " + e.getMessage();
    }

    /** what {@code open} reads of a generation that {@link #load} does not: every section of every segment, and the tail rows with their CRC */
    private static void checkFully(Path dir, Manifest m) throws IOException {
        for (Entry e : m.entries()) {
            SegmentInfo si = SegmentReader.readFull(dir.resolve(segName(e.segId())), true).info();
            if (si.n() != e.n() || si.fileLength() != e.fileLength() || si.headerCrc() != e.headerCrc()) {
                throw new CorruptException("segment file " + segName(e.segId()) + " does not match its manifest entry", "MANIFEST");
            }
        }
        if (m.tailRows() > 0) readTail(dir, m);
    }

    /** whether a segment file name is that of a segment which waits for a checkpoint; asked after the name was listed, so a new one is seen */
    private static boolean pending(Path dir, String name) {
        Matcher s = SEG_FILE.matcher(name);
        if (!s.matches() || s.group(2) != null) return false;
        try {
            return PendingSegments.holds(PendingSegments.key(dir), Long.parseLong(s.group(1)));
        } catch (NumberFormatException e) {
            return false;
        }
    }

    /** the highest generation and the highest segment id seen in any file name of this format, temporary files included (0 when none): new names must go above both */
    static long[] highestOnDisk(Path dir) throws IOException {
        long maxGen = 0,
            maxSeg = 0;
        try (DirectoryStream<Path> ds = Files.newDirectoryStream(dir)) {
            for (Path p : ds) {
                String name = p.getFileName().toString();
                Matcher g = GEN_FILE.matcher(name);
                Matcher s = SEG_FILE.matcher(name);
                try {
                    if (g.matches()) maxGen = Math.max(maxGen, Long.parseLong(g.group(2)));
                    else if (s.matches()) maxSeg = Math.max(maxSeg, Long.parseLong(s.group(1)));
                } catch (NumberFormatException e) {
                    // more digits than a long: ignore
                }
            }
        }
        return new long[] { maxGen, maxSeg };
    }

    // ---- bytes of the manifest ----

    /** the bytes of the manifest part of a generation file (the body and its CRC), which the tombstone and tail sections follow */
    byte[] encode(int major, int minor) {
        final int body = FIXED_BODY + ENTRY_BYTES * entries.size();
        ByteBuffer b = ByteBuffer.allocate(body + 4).order(ByteOrder.LITTLE_ENDIAN);
        b.put(MAGIC)
            .putShort((short) major)
            .putShort((short) minor)
            .putInt(body);
        b.putLong(generation).putLong(epoch).putLong(hwm).putLong(versionCounter).putLong(nextSegId);
        b.putInt(fingerprint.dim())
            .put((byte) SegmentFormat.metricCode(fingerprint.metric()))
            .put((byte) SegmentFormat.ID_WIDTH);
        b.put((byte) SegmentFormat.LAYOUT_CSR).put((byte) ((fingerprint.sq8() ? 1 : 0) | (fingerprint.sq8Only() ? 2 : 0)));
        b.putInt(fingerprint.M()).putInt(fingerprint.efConstruction());
        b.putLong(tombGeneration).putLong(tombLength).putInt(tombCrc).putInt(0);
        b.putLong(tailRows).putLong(tailLength).putInt(tailCrc).putInt(0);
        b.putInt(entries.size());
        for (Entry e : entries) {
            b.putLong(e.segId()).putLong(e.n()).putLong(e.fileLength()).putInt(e.headerCrc()).putInt(0).putLong(e.verMin()).putLong(e.verMax());
        }
        if (b.position() != body) throw new IllegalStateException("manifest body is " + b.position() + " bytes, expected " + body);
        b.putInt(SegmentFormat.crc32c(b.array(), 0, body));
        return b.array();
    }

    static Manifest decode(byte[] raw) throws IOException {
        return decode(raw, raw.length);
    }

    /** decodes the manifest part {@code raw} of a generation file of {@code fileLength} bytes: the sections after it are not in {@code raw}, but their lengths must add up */
    static Manifest decode(byte[] raw, long fileSize) throws IOException {
        if (raw.length < FRAME + 4) throw new CorruptException("manifest too short (" + raw.length + " bytes)", "MANIFEST");
        ByteBuffer b = ByteBuffer.wrap(raw).order(ByteOrder.LITTLE_ENDIAN);
        for (int i = 0; i < MAGIC.length; i++) {
            if (b.get(i) != MAGIC[i]) throw new CorruptException("bad manifest magic", "MANIFEST");
        }
        // the frame (magic, version, body length at offset 12, the CRC32C of the body at the end of the file) is the same in every version, so the
        // length and the CRC are checked before the version is believed: a damaged version field is damage, and only an intact file can say that
        // it is in a newer format (#123)
        final long bodyLen = Integer.toUnsignedLong(b.getInt(12));
        if (bodyLen < FRAME || bodyLen + 4 > raw.length) throw new CorruptException("bad manifest length", "MANIFEST");
        final int bl = (int) bodyLen;
        if (SegmentFormat.crc32c(raw, 0, bl) != b.getInt(bl)) throw new CorruptException("CRC32C mismatch", "MANIFEST");
        final int major = b.getShort(8) & 0xFFFF;
        if (major != FORMAT_MAJOR) throw new UnsupportedException(
            "manifest format major version " + major + " is not supported (this reader supports only " + FORMAT_MAJOR + ")"
        );
        final int fixed = FIXED_BODY;
        if (bodyLen < fixed) throw new CorruptException("bad manifest length", "MANIFEST");
        b.limit(bl);
        b.position(16);
        try {
            long gen = b.getLong();
            long epoch = b.getLong();
            long hwm = b.getLong();
            long counter = b.getLong();
            long nextSeg = b.getLong();
            int dim = b.getInt();
            int metricCode = b.get() & 0xFF;
            int idWidth = b.get() & 0xFF;
            int layout = b.get() & 0xFF;
            int sq8Byte = b.get() & 0xFF;
            if (sq8Byte > 3 || ((sq8Byte & 2) != 0 && (sq8Byte & 1) == 0)) throw new CorruptException("bad SQ8 flags in the manifest", "MANIFEST");
            boolean sq8 = (sq8Byte & 1) != 0;
            boolean sq8Only = (sq8Byte & 2) != 0;
            int m = b.getInt();
            int efc = b.getInt();
            long tombGen = b.getLong();
            long tombLen = b.getLong();
            int tombCrc = b.getInt();
            b.getInt(); // reserved
            long tailRows = b.getLong();
            long tailLen = b.getLong();
            int tailCrc = b.getInt();
            b.getInt(); // reserved
            long count = Integer.toUnsignedLong(b.getInt());
            if (count > (bodyLen - fixed) / ENTRY_BYTES) throw new CorruptException("entry count " + count + " does not fit the manifest", "MANIFEST");
            if (dim < 1 || gen < 0 || nextSeg < 0 || tombGen < 0 || tombLen < 0) throw new CorruptException("bad manifest field", "MANIFEST");
            if (tailRows < 0 || tailLen < 0 || (tailRows == 0) != (tailLen == 0)) throw new CorruptException("bad tail fields in the manifest", "MANIFEST");
            if (tombGen != gen) throw new CorruptException("the tombstone section of generation " + gen + " names generation " + tombGen, "MANIFEST");
            if (tombLen > Integer.MAX_VALUE - 8 || bodyLen + 4 + tombLen + tailLen != fileSize) throw new CorruptException("bad manifest length", "MANIFEST");
            Metric metric = SegmentFormat.metricOf(metricCode);
            if (idWidth != SegmentFormat.ID_WIDTH) throw new UnsupportedException("id width " + idWidth + " is not supported");
            if (layout != SegmentFormat.LAYOUT_CSR) throw new UnsupportedException("layer 0 layout " + layout + " is not supported");
            List<Entry> entries = new ArrayList<>();
            Set<Long> seen = new HashSet<>();
            for (long i = 0; i < count; i++) {
                long segId = b.getLong();
                long n = b.getLong();
                long fileLength = b.getLong();
                int headerCrc = b.getInt();
                b.getInt(); // reserved
                long verMin = b.getLong();
                long verMax = b.getLong();
                if (segId < 0 || n < 0 || fileLength < 0 || !seen.add(segId)) throw new CorruptException("bad manifest entry " + i, "MANIFEST");
                entries.add(new Entry(segId, n, fileLength, headerCrc, verMin, verMax));
            }
            return new Manifest(
                gen,
                epoch,
                hwm,
                counter,
                nextSeg,
                new Fingerprint(dim, metric, m, efc, sq8, sq8Only),
                entries,
                tombGen,
                tombLen,
                tombCrc,
                tailRows,
                tailLen,
                tailCrc,
                major
            );
        } catch (BufferUnderflowException e) {
            throw new CorruptException("manifest is shorter than its fields", e);
        }
    }

    // ---- bytes of the tombstone file ----

    /**
     * The tombstone file of a generation: magic, version, generation, segment count, then per segment its id, its row count and one bit per
     * row (set = hidden by a delete or a replace), and a CRC32C of everything before it.
     */
    private static byte[] encodeTombstones(long gen, List<Entry> entries, long[][] hidden) {
        if (hidden != null && hidden.length != entries.size()) throw new IllegalArgumentException(
            hidden.length + " bitmaps for " + entries.size() + " segments"
        );
        long size = 24 + 4;
        for (Entry e : entries) size += 16 + 8L * ((e.n() + 63) / 64);
        ByteBuffer b = ByteBuffer.allocate(Math.toIntExact(size)).order(ByteOrder.LITTLE_ENDIAN);
        b.put(TOMB_MAGIC)
            .putShort((short) TOMB_MAJOR)
            .putShort((short) TOMB_MINOR)
            .putLong(gen)
            .putInt(entries.size());
        for (int i = 0; i < entries.size(); i++) {
            Entry e = entries.get(i);
            b.putLong(e.segId()).putLong(e.n());
            final int words = (int) ((e.n() + 63) / 64);
            final long[] bits = hidden == null ? null : hidden[i];
            if (bits == null) {
                b.position(b.position() + 8 * words); // nothing hidden: the array is already zero
                continue;
            }
            if (bits.length != words || hasBitAtOrAbove(bits, e.n())) throw new IllegalArgumentException(
                "the bitmap of segment " + e.segId() + " does not fit its " + e.n() + " rows"
            );
            for (long w : bits) b.putLong(w);
        }
        if (b.position() != size - 4) throw new IllegalStateException("tombstone file is " + b.position() + " bytes, expected " + (size - 4));
        b.putInt(SegmentFormat.crc32c(b.array(), 0, (int) size - 4));
        return b.array();
    }

    private static boolean hasBitAtOrAbove(long[] bits, long n) {
        final int rest = (int) (n & 63);
        return rest != 0 && bits.length > 0 && bits[bits.length - 1] >>> rest != 0L;
    }

    /** the {@code len} bytes at {@code pos} of the generation file {@code ch}, for a section that the manifest describes (cut off: corrupt) */
    private static byte[] readSection(FileChannel ch, long pos, long len, String what) throws IOException {
        if (len > Integer.MAX_VALUE - 8 || pos + len > ch.size()) throw new CorruptException(
            "the " + what.toLowerCase(Locale.ROOT) + " section is cut off",
            what
        );
        ByteBuffer b = ByteBuffer.allocate((int) len);
        while (b.hasRemaining()) {
            if (ch.read(b, pos + b.position()) < 0) throw new CorruptException("the " + what.toLowerCase(Locale.ROOT) + " section is cut off", what);
        }
        return b.array();
    }

    /**
     * The hidden rows of every segment of {@code m}, read from the tombstone section of its generation file in {@code dir}: one bitmap per entry,
     * in entry order, in the layout that {@link #publish} takes. The section is compared with the length and CRC that the manifest holds before
     * it is read.
     */
    static long[][] readTombstones(Path dir, Manifest m) throws IOException {
        try (FileChannel ch = open(dir, m)) {
            return parseTombstones(readSection(ch, readHead(ch).length, m.tombLength(), "TOMBSTONES"), m);
        }
    }

    /** the rows of the tail section of {@code m}, which has at least one row, after the checks of {@link TailFile#read} */
    static TailFile.Rows readTail(Path dir, Manifest m) throws IOException {
        try (FileChannel ch = open(dir, m)) {
            return TailFile.read(ch, readHead(ch).length + m.tombLength(), m);
        }
    }

    private static FileChannel open(Path dir, Manifest m) throws IOException {
        final Path p = dir.resolve(manifestName(m.generation()));
        try {
            return FileChannel.open(p, StandardOpenOption.READ);
        } catch (NoSuchFileException x) {
            throw new CorruptException("manifest file " + p.getFileName() + " is missing", "MANIFEST");
        }
    }

    /** the checksum that a manifest records of a tombstone section: it covers every byte before the section's own CRC32C, so another content gives another value (#173) */
    static int tombChecksum(byte[] tomb) {
        return SegmentFormat.crc32c(tomb, 0, tomb.length - 4);
    }

    /** the hidden rows of a tombstone section, after its length and CRC32C have been compared with the manifest's */
    private static long[][] parseTombstones(byte[] raw0, Manifest m) throws IOException {
        if (m.tombLength() < 4 || raw0.length != m.tombLength()) throw new CorruptException("tombstone section is cut off", "TOMBSTONES");
        if (tombChecksum(raw0) != m.tombCrc()) throw new CorruptException("tombstone section does not match the manifest", "TOMBSTONES");
        return parseBitmaps(raw0, m);
    }

    private static long[][] parseBitmaps(byte[] raw, Manifest m) throws IOException {
        if (raw.length < 28) throw new CorruptException("tombstone section too short", "TOMBSTONES");
        ByteBuffer b = ByteBuffer.wrap(raw).order(ByteOrder.LITTLE_ENDIAN);
        for (int i = 0; i < TOMB_MAGIC.length; i++) {
            if (b.get(i) != TOMB_MAGIC[i]) throw new CorruptException("bad tombstone magic", "TOMBSTONES");
        }
        if ((b.getShort(8) & 0xFFFF) > TOMB_MAJOR) throw new UnsupportedException("tombstone format major version is not supported");
        final int end = raw.length - 4;
        if (SegmentFormat.crc32c(raw, 0, end) != b.getInt(end)) throw new CorruptException("CRC32C mismatch", "TOMBSTONES");
        if (b.getLong(12) != m.tombGeneration() || Integer.toUnsignedLong(b.getInt(20)) != m.entries().size()) {
            throw new CorruptException("tombstone section does not belong to this manifest", "TOMBSTONES");
        }
        final long[][] hidden = new long[m.entries().size()][];
        long pos = 24;
        int i = 0;
        for (Entry e : m.entries()) {
            long words = (e.n() + 63) / 64;
            if (pos + 16 + 8 * words > end || b.getLong((int) pos) != e.segId() || b.getLong((int) pos + 8) != e.n()) {
                throw new CorruptException("tombstone bitmap of segment " + e.segId() + " is missing or does not match", "TOMBSTONES");
            }
            pos += 16;
            final long[] bits = new long[(int) words];
            for (int w = 0; w < bits.length; w++, pos += 8) bits[w] = b.getLong((int) pos);
            if (hasBitAtOrAbove(bits, e.n())) throw new CorruptException(
                "tombstone bitmap of segment " + e.segId() + " marks a row that the segment does not have",
                "TOMBSTONES"
            );
            hidden[i++] = bits;
        }
        if (pos != end) throw new CorruptException("tombstone section has trailing bytes", "TOMBSTONES");
        return hidden;
    }
}
