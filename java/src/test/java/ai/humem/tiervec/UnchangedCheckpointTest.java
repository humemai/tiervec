package ai.humem.tiervec;

import static ai.humem.tiervec.SegmentTestSupport.vectors;
import static org.junit.jupiter.api.Assertions.assertArrayEquals;
import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertNull;
import static org.junit.jupiter.api.Assertions.assertThrows;
import static org.junit.jupiter.api.Assertions.assertTrue;
import static org.junit.jupiter.api.Assumptions.assumeFalse;

import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.List;
import java.util.Map;
import java.util.TreeMap;
import java.util.stream.Stream;
import org.junit.jupiter.api.AfterEach;
import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.io.TempDir;

/**
 * A checkpoint of a tier that has nothing to record (#226). It writes no generation only when the directory holds exactly what it would write:
 * every change of the tier, and every difference in the directory, makes it publish as before. The crashes are in {@link SimulatedFsCrashTest}.
 */
class UnchangedCheckpointTest {

    private static final int DIM = TierReopenTest.DIM;
    private static final float[][] DATA = vectors(400, DIM, 2261);
    private static final float[][] QUERIES = vectors(20, DIM, 2262);

    @TempDir
    Path tmp;

    private final List<TieredIndex> open = new ArrayList<>();

    @AfterEach
    void closeAll() {
        open.forEach(TieredIndex::close);
    }

    private TieredIndex track(TieredIndex t) {
        open.add(t);
        return t;
    }

    /** two segments, a hidden row in the first one, and rows in the tail */
    private TieredIndex build() throws IOException {
        TieredIndex t = track(new TieredIndex(DIM, Metric.L2, TierReopenTest.cfg()));
        for (int b = 0; b < 2; b++) {
            for (int i = b * 100; i < (b + 1) * 100; i++) t.add(i, DATA[i]);
            t.sealNow();
            assertTrue(t.awaitIdle(60_000));
        }
        t.delete(3);
        for (int i = 200; i < 230; i++) t.add(i, DATA[i]);
        return t;
    }

    @Test
    void anUnchangedCheckpointPublishesNothingAndLeavesEveryByte() throws IOException {
        Path dir = tmp.resolve("index");
        TieredIndex t = build();
        t.checkpoint(dir);
        Map<String, String> before = files(dir);
        List<FaultHook.Step> steps = new ArrayList<>();
        for (int i = 0; i < 3; i++) t.checkpoint(dir, steps::add);
        assertTrue(!t.delete(3) && !t.delete(100_000), "neither id is live");
        t.checkpoint(dir, steps::add);
        assertEquals(List.of(), steps, "no publish step ran");
        assertEquals(before, files(dir));
        t.close();

        TieredIndex u = track(TieredIndex.open(dir, TierReopenTest.cfg()));
        assertNull(u.openFallbackCause());
        u.checkpoint(dir, steps::add);
        u.checkpoint(dir, steps::add);
        assertEquals(List.of(), steps, "an open alone changes nothing");
        assertEquals(before, files(dir));
    }

    @Test
    void everyChangeIsRecordedByTheNextCheckpoint() throws IOException {
        Path dir = tmp.resolve("index");
        TieredIndex t = build();
        t.checkpoint(dir);
        recorded(t, dir, () -> t.add(300, DATA[300]), "an add");
        recorded(t, dir, () -> t.add(5, DATA[301]), "a replace of a sealed id");
        recorded(t, dir, () -> t.add(300, DATA[302]), "a replace in the tail");
        recorded(t, dir, () -> assertTrue(t.delete(7)), "a delete of a sealed id");
        recorded(t, dir, () -> assertTrue(t.delete(201)), "a delete in the tail");
        recorded(t, dir, () -> t.apply(new TieredIndex.Batch(List.of(new TieredIndex.IdVector(301, DATA[303])), List.of(8L))), "a batch");
        // the next two change no version: the rows only move
        recorded(
            t,
            dir,
            () -> {
                t.sealNow();
                assertTrue(t.awaitIdle(60_000));
            },
            "a seal"
        );
        recorded(
            t,
            dir,
            () -> {
                t.mergeNow();
                assertTrue(t.awaitIdle(60_000));
            },
            "a merge"
        );
    }

    private void recorded(TieredIndex t, Path dir, Runnable change, String what) throws IOException {
        long generation = Manifest.readLatest(dir).generation();
        change.run();
        t.checkpoint(dir);
        assertEquals(generation + 1, Manifest.readLatest(dir).generation(), what);
        assertReopens(t, dir, what);
        t.checkpoint(dir);
        assertEquals(generation + 1, Manifest.readLatest(dir).generation(), what + ", then nothing");
    }

    private interface Damage {
        void to(Path dir, Manifest m) throws IOException;
    }

    /** how many flushes (of a file or of a directory) {@code body} makes */
    private static long flushes(IOAction body) throws IOException {
        long before = SegmentFormat.FLUSHES.get();
        body.run();
        return SegmentFormat.FLUSHES.get() - before;
    }

    private interface IOAction {
        void run() throws IOException;
    }

    /** the flush of a directory does nothing on Windows (and is not counted), where a changed checkpoint flushes one file less often than elsewhere */
    private static final int DIR = SegmentFormat.WINDOWS ? 0 : 1;

    @Test
    void aChangedCheckpointFlushesTwiceAndAnUnchangedOneNotAtAll() throws IOException {
        // #331 gate 7: a generation is one file, so a checkpoint that changes the tail flushes that file and then the directory, and nothing else,
        // when the generation it replaces is this tier's own and flushed
        Path dir = tmp.resolve("index");
        TieredIndex t = build();
        t.checkpoint(dir); // generation 1: the segments and the first generation of the directory
        assertEquals(0, flushes(() -> t.checkpoint(dir)), "nothing changed since generation 1");
        t.add(300, DATA[300]);
        assertEquals(1 + DIR, flushes(() -> t.checkpoint(dir)), "a changed tail: the generation file and the directory");
        assertEquals(2, Manifest.readLatest(dir).generation());
        t.delete(7);
        assertEquals(1 + DIR, flushes(() -> t.checkpoint(dir)), "a changed tombstone section: the generation file and the directory");
        assertEquals(0, flushes(() -> t.checkpoint(dir)), "nothing changed since generation 3");
        assertEquals(3, Manifest.readLatest(dir).generation());
    }

    @Test
    void theDirectoryIsFlushedBeforeTheRenameWhenNoDurableGenerationIsKnown() throws IOException {
        // CodeRabbit on #612: a generation that a failed publish renamed, or one that an open read, is not known to be durable, so a power cut that keeps
        // the next rename and loses its segment names could leave nothing. The directory is flushed before the rename: three flushes, not two.
        Path dir = tmp.resolve("index");
        TieredIndex t = build();
        t.checkpoint(dir);
        t.add(300, DATA[300]);
        // a publish that fails after its rename: its directory flush failed
        assertThrows(IOException.class, () ->
            t.checkpoint(dir, step -> {
                if (step == FaultHook.Step.MANIFEST_RENAMED) throw new IOException("the flush of the directory failed");
            })
        );
        long retry = flushes(() -> t.checkpoint(dir));
        // the segments are written again (a flush each), then the directory before the rename, the generation file, and the directory after it
        assertEquals(t.segmentSizes().length + 1 + 2 * DIR, retry, "the retry flushes the directory before the rename");
        t.close();
        // a generation that an open read: nothing says it was flushed
        TieredIndex u = track(TieredIndex.open(dir, TierReopenTest.cfg()));
        u.add(301, DATA[301]);
        assertEquals(1 + 2 * DIR, flushes(() -> u.checkpoint(dir)), "the first checkpoint after an open: the directory is flushed before the rename too");
        u.add(302, DATA[302]);
        assertEquals(1 + DIR, flushes(() -> u.checkpoint(dir)), "the next one follows the tier's own flushed generation");
    }

    @Test
    void aDirectoryThatDiffersIsWrittenAgain() throws IOException {
        Map<String, Damage> cases = new TreeMap<>();
        cases.put("a damaged tail", (dir, m) -> flipLastByte(GenFile.path(dir, m)));
        cases.put("a damaged tombstone section", (dir, m) -> GenFile.flip(dir, m, GenFile.tombStart(m) + 26));
        cases.put("a damaged manifest", (dir, m) -> flipLastByte(dir.resolve(Manifest.manifestName(m.generation()))));
        cases.put("a missing tail", (dir, m) -> GenFile.truncate(dir, m, GenFile.tailStart(m)));
        cases.put("a manifest of a newer minor", (dir, m) ->
            Files.write(dir.resolve(Manifest.manifestName(m.generation())), m.encode(Manifest.FORMAT_MAJOR, 9))
        );
        cases.put("a cut-off later publish", (dir, m) -> Files.write(dir.resolve(Manifest.manifestName(m.generation() + 5) + ".tmp"), new byte[] { 1 }));
        int n = 0;
        for (Map.Entry<String, Damage> c : cases.entrySet()) {
            Path dir = tmp.resolve("case-" + n++);
            TieredIndex t = build();
            t.checkpoint(dir);
            Manifest m = Manifest.readLatest(dir);
            c.getValue().to(dir, m);
            List<FaultHook.Step> steps = new ArrayList<>();
            t.checkpoint(dir, steps::add);
            assertEquals(FaultHook.Step.values().length, steps.size(), c.getKey());
            assertTrue(Manifest.readLatest(dir).generation() > m.generation(), c.getKey());
            assertReopens(t, dir, c.getKey());
            t.close();
        }
    }

    @Test
    void aGenerationOfAnotherTierOfThisProcessIsReplaced() throws IOException {
        Path dir = tmp.resolve("index");
        TieredIndex t = track(new TieredIndex(DIM, Metric.L2, TierReopenTest.cfg()));
        for (int i = 0; i < 30; i++) t.add(i, DATA[i]); // all tail: the other tier's cleanup would take segment files with it
        t.checkpoint(dir);
        TieredIndex other = track(new TieredIndex(DIM, Metric.L2, TierReopenTest.cfg()));
        other.add(1, DATA[399]);
        other.checkpoint(dir);
        t.checkpoint(dir);
        assertEquals(3, Manifest.readLatest(dir).generation());
        assertReopens(t, dir, "after the other tier");
    }

    @Test
    void anotherDirectoryAndBackPublishesAndLeftoversStillGo() throws IOException {
        Path dir = tmp.resolve("index");
        TieredIndex t = build();
        t.checkpoint(dir);
        t.checkpoint(tmp.resolve("other"));
        t.checkpoint(dir);
        assertEquals(2, Manifest.readLatest(dir).generation(), "the tier last wrote elsewhere");

        // files of older numbers that no manifest names: the checkpoint that publishes nothing removes them, as a publish does
        Path tomb = Files.write(dir.resolve("tomb-00000000000000000001.tvd"), new byte[] { 1 });
        Path part = Files.write(dir.resolve(Manifest.segName(999) + ".tmp"), new byte[] { 1 });
        t.checkpoint(dir);
        assertEquals(2, Manifest.readLatest(dir).generation());
        assertTrue(Files.notExists(tomb) && Files.notExists(part));
    }

    @Test
    void aGenerationOfAFailedPublishIsWrittenAgainByATierThatOpensIt() throws IOException {
        // a system may drop what a failed flush could not write and report success for the next one, so flushing it again proves nothing
        Path dir = tmp.resolve("index");
        TieredIndex t = build();
        t.checkpoint(dir);
        t.add(300, DATA[300]);
        assertThrows(IOException.class, () ->
            t.checkpoint(dir, step -> {
                if (step == FaultHook.Step.MANIFEST_RENAMED) throw new IOException("the flush of the directory failed");
            })
        );
        t.close();

        TieredIndex u = track(TieredIndex.open(dir, TierReopenTest.cfg()));
        long read = Manifest.readLatest(dir).generation();
        u.checkpoint(dir);
        assertEquals(read + 1, Manifest.readLatest(dir).generation());
        u.checkpoint(dir);
        assertEquals(read + 1, Manifest.readLatest(dir).generation(), "after a publish that succeeded there is nothing to record");
        assertReopens(u, dir, "after the failed publish");
    }

    @Test
    void aFailedFlushOfAnUnchangedCheckpointMakesTheNextOnePublish() throws IOException {
        Path dir = tmp.resolve("index");
        TieredIndex t = build();
        t.checkpoint(dir);
        t.close();

        TieredIndex u = track(TieredIndex.open(dir, TierReopenTest.cfg()));
        long read = Manifest.readLatest(dir).generation();
        // the first flush after the open cannot open the manifest for writing; reading it still works
        Path manifest = dir.resolve(Manifest.manifestName(read));
        assertTrue(manifest.toFile().setWritable(false));
        try {
            assumeFalse(Files.isWritable(manifest), "this user writes to a read-only file");
            assertThrows(IOException.class, () -> u.checkpoint(dir));
        } finally {
            assertTrue(manifest.toFile().setWritable(true));
        }
        u.checkpoint(dir);
        assertEquals(read + 1, Manifest.readLatest(dir).generation(), "the failed flush is not repeated and trusted");
        assertReopens(u, dir, "after the failed flush");
    }

    private void assertReopens(TieredIndex t, Path dir, String what) throws IOException {
        try (TieredIndex u = TieredIndex.open(dir, TierReopenTest.cfg())) {
            assertEquals(t.size(), u.size(), what);
            assertEquals(t.pendingTail(), u.pendingTail(), what);
            for (float[] q : QUERIES) assertArrayEquals(t.search(q, 10, null), u.search(q, 10, null), what);
        }
    }

    private static void flipLastByte(Path file) throws IOException {
        byte[] b = Files.readAllBytes(file);
        b[b.length - 1] ^= 1;
        Files.write(file, b);
    }

    /** name to content and modification time of every file */
    private static Map<String, String> files(Path dir) throws IOException {
        Map<String, String> out = new TreeMap<>();
        try (Stream<Path> s = Files.list(dir)) {
            for (Path p : (Iterable<Path>) s::iterator) {
                if (p.getFileName().toString().equals(DirectoryLock.FILE)) continue; // another process may not read a locked file on Windows
                out.put(
                    p.getFileName().toString(),
                    java.util.Arrays.hashCode(Files.readAllBytes(p)) + " " + Files.size(p) + " " + Files.getLastModifiedTime(p)
                );
            }
        }
        return out;
    }
}
