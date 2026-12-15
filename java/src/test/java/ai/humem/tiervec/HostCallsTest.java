package ai.humem.tiervec;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertNotEquals;
import static org.junit.jupiter.api.Assertions.assertNotSame;
import static org.junit.jupiter.api.Assertions.assertThrows;
import static org.junit.jupiter.api.Assertions.assertTrue;

import java.io.IOException;
import java.io.RandomAccessFile;
import java.nio.file.Files;
import java.nio.file.NoSuchFileException;
import java.nio.file.Path;
import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.List;
import java.util.Set;
import java.util.TreeSet;
import java.util.concurrent.CancellationException;
import java.util.concurrent.Executor;
import java.util.concurrent.TimeUnit;
import java.util.stream.Collectors;
import java.util.stream.Stream;
import org.junit.jupiter.api.AfterEach;
import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.Timeout;
import org.junit.jupiter.api.io.TempDir;

/** The host calls of issue #290: flush, clear, drop, verify, and the opening that is awaited on the host's executor. */
@Timeout(value = 5, unit = TimeUnit.MINUTES)
class HostCallsTest {

    private static final int DIM = 16;

    @TempDir
    Path root;

    private final List<TieredIndex> opened = new ArrayList<>();

    @AfterEach
    void closeAll() {
        for (TieredIndex t : opened) t.close();
    }

    private TieredIndex track(TieredIndex t) {
        opened.add(t);
        return t;
    }

    /** a host with {@code n} live records, and a tier opened cold in {@code dir} from it, with the records in one segment */
    private TieredIndex cold(FakeHost host, Path dir) {
        return track(TieredIndex.open(dir, DIM, Metric.L2, FakeHost.cfg(), host));
    }

    private static Set<String> names(Path d) throws IOException {
        try (Stream<Path> s = Files.list(d)) {
            return s.map(p -> p.getFileName().toString()).collect(Collectors.toCollection(TreeSet::new));
        }
    }

    private static Set<String> libraryFiles(Path d) throws IOException {
        Set<String> n = names(d);
        n.removeIf(x -> !(x.startsWith("manifest-") || x.startsWith("seg-") || x.startsWith("tomb-") || x.startsWith("tail-")));
        return n;
    }

    // ---- flush ----

    @Test
    void flushOfAMemoryOnlyTierDoesNothing() throws IOException {
        TieredIndex t = track(new TieredIndex(DIM, Metric.L2, FakeHost.cfg()));
        t.add(1, new float[DIM]);
        t.flush();
        t.flush();
        assertEquals(1, t.size());
    }

    @Test
    void flushWritesTheDirectoryOfTheOpenAndIsIdempotent() throws IOException {
        FakeHost host = new FakeHost(DIM, 7, 1);
        host.commit(60);
        Path dir = root.resolve("idx");
        TieredIndex t = cold(host, dir); // the directory does not exist: the open built cold
        assertFalse(Files.exists(dir));
        t.flush();
        Set<String> first = libraryFiles(dir);
        assertTrue(first.stream().anyMatch(x -> x.startsWith("manifest-")), first.toString());
        t.flush();
        assertEquals(first, libraryFiles(dir), "nothing changed, so no new generation");
        t.add(1000, new float[DIM]);
        t.flush();
        assertNotEquals(first, libraryFiles(dir));
        t.close();
        TieredIndex back = track(TieredIndex.open(dir, FakeHost.cfg()));
        assertEquals(61, back.size());
        assertThrows(ClosedException.class, t::flush);
    }

    @Test
    void flushUsesTheDirectoryOfTheLastCheckpoint() throws IOException {
        FakeHost host = new FakeHost(DIM, 7, 1);
        host.commit(30);
        TieredIndex t = cold(host, root.resolve("a"));
        Path other = root.resolve("b");
        t.checkpoint(other);
        t.add(2000, new float[DIM]);
        t.flush();
        assertEquals(31, track(TieredIndex.open(other, FakeHost.cfg())).size());
    }

    // ---- body cap (#618) ----

    @Test
    void aCheckpointAboveTheBodyCapWritesNoSegmentFileAndTheOldGenerationOpens() throws IOException {
        FakeHost host = new FakeHost(DIM, 7, 1);
        host.commit(30);
        TieredIndex t = cold(host, root.resolve("a"));
        Path other = root.resolve("b");
        t.checkpoint(other);
        Set<String> before = libraryFiles(other);
        Path fresh = root.resolve("c");
        t.add(2000, new float[DIM]);
        Manifest.bodyCapForWrite = 0; // every manifest is above it
        try {
            assertThrows(IllegalArgumentException.class, () -> t.checkpoint(other));
            assertThrows(IllegalArgumentException.class, () -> t.checkpoint(other)); // a retry leaves nothing either
            assertThrows(IllegalArgumentException.class, () -> t.checkpoint(fresh));
        } finally {
            Manifest.bodyCapForWrite = Manifest.MAX_BODY;
        }
        assertEquals(before, libraryFiles(other), "no file of the refused checkpoints is left");
        assertTrue(!Files.exists(fresh) || libraryFiles(fresh).isEmpty(), "no file in a directory that never had a generation");
        assertEquals(30, track(TieredIndex.open(other, FakeHost.cfg())).size());
    }

    // ---- clear ----

    @Test
    void clearRemovesFilesAndMemoryAndKeepsTheTier() throws IOException {
        FakeHost host = new FakeHost(DIM, 7, 1);
        host.commit(60);
        Path dir = root.resolve("idx");
        TieredIndex t = cold(host, dir);
        t.add(3000, new float[DIM]);
        t.flush();
        assertFalse(libraryFiles(dir).isEmpty());
        t.clear();
        assertEquals(0, t.size());
        assertEquals(0, t.segmentCount());
        assertTrue(libraryFiles(dir).isEmpty());
        assertTrue(names(dir).contains("LOCK"));
        assertEquals(0, t.search(new float[DIM], 5, null).length);
        t.clear(); // a second call finds nothing
        assertThrows(NoSuchFileException.class, () -> TieredIndex.open(dir, FakeHost.cfg()));
        t.add(5, new float[DIM]);
        t.flush();
        t.close();
        assertEquals(1, track(TieredIndex.open(dir, FakeHost.cfg())).size());
    }

    @Test
    void clearOfAMemoryOnlyTierEmptiesIt() throws IOException {
        TieredIndex t = track(new TieredIndex(DIM, Metric.L2, FakeHost.cfg()));
        for (int i = 0; i < 20; i++) t.add(i + 1, new float[DIM]);
        t.sealNow();
        t.clear();
        assertEquals(0, t.size());
        assertEquals(0, t.segmentCount());
    }

    @Test
    void clearAndDropOfAMappedTier() throws IOException {
        FakeHost host = new FakeHost(DIM, 7, 1);
        host.commit(60);
        Path dir = Files.createDirectory(root.resolve("mapped"));
        TieredIndex t = track(TieredIndex.open(dir, DIM, Metric.L2, FakeHost.cfg().withVectorStorage(TieredIndex.VectorStorage.MAPPED), host));
        t.flush();
        assertFalse(libraryFiles(dir).isEmpty());
        t.clear();
        assertTrue(libraryFiles(dir).isEmpty());
        for (int i = 0; i < 40; i++) t.add(100 + i, new float[DIM]);
        t.sealNow();
        t.flush();
        assertEquals(List.of(), t.verify());
        t.drop();
        assertFalse(Files.exists(dir));
    }

    // ---- drop ----

    @Test
    void dropRemovesEveryFileAndTheDirectoryAndIsIdempotent() throws IOException {
        FakeHost host = new FakeHost(DIM, 7, 1);
        host.commit(60);
        Path dir = root.resolve("idx");
        TieredIndex t = cold(host, dir);
        t.flush();
        t.drop();
        assertFalse(Files.exists(dir));
        assertThrows(ClosedException.class, () -> t.search(new float[DIM], 3, null));
        t.drop();
        t.close();
    }

    @Test
    void dropLeavesFilesOfOtherNames() throws IOException {
        FakeHost host = new FakeHost(DIM, 7, 1);
        host.commit(30);
        Path dir = root.resolve("idx");
        TieredIndex t = cold(host, dir);
        t.flush();
        Files.writeString(dir.resolve("host.txt"), "mine");
        t.drop();
        assertEquals(Set.of("host.txt"), names(dir));
    }

    @Test
    void dropOfAMemoryOnlyTierJustCloses() throws IOException {
        TieredIndex t = new TieredIndex(DIM, Metric.L2, FakeHost.cfg());
        t.drop();
        assertThrows(ClosedException.class, () -> t.add(1, new float[DIM]));
        t.drop();
    }

    // ---- verify ----

    @Test
    void verifyOfAHealthyDirectoryIsEmpty() throws IOException {
        FakeHost host = new FakeHost(DIM, 7, 1);
        host.commit(60);
        Path dir = root.resolve("idx");
        TieredIndex t = cold(host, dir);
        assertEquals(List.of(), t.verify(), "nothing written yet");
        t.add(4000, new float[DIM]); // a tail row too
        t.flush();
        assertEquals(List.of(), t.verify());
        assertEquals(List.of(), TieredIndex.verify(dir));
        assertEquals(List.of(), new TieredIndex(DIM, Metric.L2, FakeHost.cfg()).verify());
    }

    @Test
    void verifyNamesADamagedFileAndNeverThrows() throws IOException {
        FakeHost host = new FakeHost(DIM, 7, 1);
        host.commit(60);
        Path dir = root.resolve("idx");
        TieredIndex t = cold(host, dir);
        t.add(4000, new float[DIM]);
        t.flush();
        for (String prefix : List.of("seg-", "manifest-")) {
            Path file = names(dir)
                .stream()
                .filter(x -> x.startsWith(prefix))
                .map(dir::resolve)
                .findFirst()
                .orElseThrow();
            byte[] good = Files.readAllBytes(file);
            byte[] bad = good.clone();
            for (int i = 0; i < bad.length; i += 37) bad[i] ^= 0x10; // flipped bits all over, so one is in a section and not in padding
            Files.write(file, bad);
            List<String> problems = t.verify();
            assertFalse(problems.isEmpty(), prefix);
            assertEquals(problems, TieredIndex.verify(dir));
            Files.write(file, java.util.Arrays.copyOf(good, good.length / 2)); // truncated
            assertFalse(t.verify().isEmpty(), prefix + " truncated");
            Files.delete(file);
            assertFalse(t.verify().isEmpty(), prefix + " missing");
            Files.write(file, good);
            assertEquals(List.of(), t.verify(), prefix + " restored");
        }
    }

    @Test
    void verifyReportsAnOlderGenerationThatOpenWouldFallBackTo() throws IOException {
        FakeHost host = new FakeHost(DIM, 7, 1);
        host.commit(60);
        Path dir = root.resolve("idx");
        TieredIndex t = cold(host, dir);
        t.checkpoint(dir);
        Path gen1 = names(dir)
            .stream()
            .filter(x -> x.startsWith("manifest-"))
            .map(dir::resolve)
            .findFirst()
            .orElseThrow();
        byte[] first = Files.readAllBytes(gen1);
        t.add(4000, new float[DIM]);
        t.flush();
        Path gen2 = names(dir)
            .stream()
            .filter(x -> x.startsWith("manifest-"))
            .map(dir::resolve)
            .findFirst()
            .orElseThrow();
        assertNotEquals(gen1, gen2);
        Files.write(gen1, first); // the old generation comes back beside the new one
        byte[] bad = Files.readAllBytes(gen2);
        bad[bad.length - 1] ^= 1;
        Files.write(gen2, bad);
        List<String> problems = TieredIndex.verify(dir);
        assertTrue(problems.stream().anyMatch(x -> x.startsWith(gen2.getFileName().toString())), problems.toString());
    }

    @Test
    void staticVerifyOfAMissingOrEmptyDirectory() throws IOException {
        assertFalse(TieredIndex.verify(root.resolve("nothing")).isEmpty());
        Path empty = Files.createDirectory(root.resolve("empty"));
        assertFalse(TieredIndex.verify(empty).isEmpty());
        Files.writeString(empty.resolve("manifest-00000000000000000001.tvm"), "garbage");
        assertFalse(TieredIndex.verify(empty).isEmpty());
    }

    // ---- the opening that is awaited ----

    /** an executor that keeps the tasks until the test runs them, and records the thread that ran them */
    private static final class Env implements HostEnv {

        final ArrayDeque<Runnable> queue = new ArrayDeque<>();
        final List<Thread> ranOn = new ArrayList<>();
        final List<BuildKind> asked = new ArrayList<>();
        volatile boolean refuse;

        @Override
        public Executor executor() {
            return queue::add;
        }

        void runAll() {
            Runnable r;
            while ((r = queue.poll()) != null) {
                ranOn.add(Thread.currentThread());
                r.run();
            }
        }

        @Override
        public synchronized Permit acquireBuild(BuildKind kind, long estimatedPeakBytes) {
            asked.add(kind);
            return refuse ? null : () -> {};
        }
    }

    @Test
    void awaitReadyBuildsOnTheHostExecutorUnderAPermit() throws Exception {
        FakeHost host = new FakeHost(DIM, 7, 1);
        host.commit(60);
        Env env = new Env();
        TieredIndex.Opening o = TieredIndex.openAsync(root.resolve("idx"), DIM, Metric.L2, FakeHost.cfg(), host, env);
        assertEquals(1, env.queue.size());
        assertTrue(env.asked.isEmpty(), "nothing is built on the calling thread");
        assertFalse(o.awaitReady(System.nanoTime()));
        assertFalse(o.isReady());
        assertThrows(IllegalStateException.class, o::index);
        Thread th = new Thread(() -> {
            env.runAll();
        }, "host-pool");
        th.start();
        th.join();
        assertTrue(o.awaitReady(System.nanoTime() + TimeUnit.SECONDS.toNanos(60)));
        assertTrue(o.isReady());
        assertNotSame(Thread.currentThread(), env.ranOn.get(0));
        assertEquals(List.of(HostEnv.BuildKind.REBUILD), env.asked);
        TieredIndex t = track(o.index());
        assertEquals(60, t.size());
        assertEquals(1, t.segmentCount());
    }

    @Test
    void buildHereRunsOnTheCallerWhenAsked() throws Exception {
        FakeHost host = new FakeHost(DIM, 7, 1);
        host.commit(60);
        Env env = new Env();
        TieredIndex.Opening o = TieredIndex.openAsync(root.resolve("idx"), DIM, Metric.L2, FakeHost.cfg(), host, env);
        TieredIndex t = track(o.buildHere());
        assertEquals(60, t.size());
        env.runAll(); // the queued task finds the work done
        assertTrue(o.awaitReady(System.nanoTime()));
    }

    @Test
    void aRefusedPermitFailsTheAwait() throws Exception {
        FakeHost host = new FakeHost(DIM, 7, 1);
        host.commit(60);
        Env env = new Env();
        env.refuse = true;
        TieredIndex.Opening o = TieredIndex.openAsync(root.resolve("idx"), DIM, Metric.L2, FakeHost.cfg(), host, env);
        env.runAll();
        assertThrows(BuildRefusedException.class, () -> o.awaitReady(System.nanoTime()));
        assertFalse(o.isReady());
    }

    @Test
    void aReopenOfAWarmDirectoryNeedsNoBuild() throws Exception {
        FakeHost host = new FakeHost(DIM, 7, 1);
        host.commit(60);
        Path dir = root.resolve("idx");
        TieredIndex t = cold(host, dir);
        t.flush();
        t.close();
        Env env = new Env();
        TieredIndex.Opening o = TieredIndex.openAsync(dir, DIM, Metric.L2, FakeHost.cfg(), host, env);
        env.runAll();
        assertTrue(o.awaitReady(System.nanoTime()));
        assertEquals(List.of(), env.asked);
        assertEquals(60, track(o.index()).size());
    }

    @Test
    void cancelBeforeTheTaskStartsMeansNoIndex() throws Exception {
        FakeHost host = new FakeHost(DIM, 7, 1);
        host.commit(60);
        Env env = new Env();
        TieredIndex.Opening o = TieredIndex.openAsync(root.resolve("idx"), DIM, Metric.L2, FakeHost.cfg(), host, env);
        o.cancel();
        env.runAll();
        assertTrue(env.asked.isEmpty());
        assertThrows(CancellationException.class, () -> o.awaitReady(System.nanoTime()));
    }
}
