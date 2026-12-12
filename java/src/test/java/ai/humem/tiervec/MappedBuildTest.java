package ai.humem.tiervec;

import static org.junit.jupiter.api.Assertions.assertArrayEquals;
import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertInstanceOf;
import static org.junit.jupiter.api.Assertions.assertThrows;
import static org.junit.jupiter.api.Assertions.assertTrue;

import java.io.IOException;
import java.io.UncheckedIOException;
import java.lang.ref.WeakReference;
import java.nio.ByteBuffer;
import java.nio.channels.FileChannel;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.StandardOpenOption;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.Iterator;
import java.util.List;
import java.util.Set;
import java.util.TreeSet;
import java.util.concurrent.Executor;
import java.util.concurrent.atomic.AtomicInteger;
import java.util.function.IntFunction;
import java.util.stream.Collectors;
import java.util.stream.Stream;
import org.junit.jupiter.api.AfterEach;
import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.condition.DisabledOnOs;
import org.junit.jupiter.api.condition.OS;
import org.junit.jupiter.api.io.TempDir;
import org.junit.jupiter.params.ParameterizedTest;
import org.junit.jupiter.params.provider.EnumSource;

/**
 * A tier with {@code vectorStorage=MAPPED} and a directory writes each segment file when it builds the segment and maps its vectors (#327).
 * The limits are a few hundred rows. {@link MappedBuildHaltTest} kills the process between the write and the checkpoint.
 */
@DisabledOnOs(
        value = OS.WINDOWS,
        disabledReason = "these tests count and change files that can still be mapped, which Windows may keep")
class MappedBuildTest {
    static final int DIM = 24, CAP = 300;
    private static final long SEED = 327;

    @TempDir
    Path dir;

    @TempDir
    Path other;

    private final List<TieredIndex> opened = new ArrayList<>();

    @AfterEach
    void closeAll() {
        opened.forEach(TieredIndex::close);
    }

    /** seals and merges happen only when the test asks for them; one build thread, so two tiers build the same graphs */
    static TieredIndex.Config config(TieredIndex.VectorStorage storage, int small, int cap) {
        return new TieredIndex.Config(
                        1 << 20,
                        0L,
                        small,
                        1000,
                        4,
                        1.01,
                        0,
                        4,
                        Quant.NONE,
                        new GraphIndex.Params(16, 80, 100, 1.0f, false, 7L, 0),
                        1)
                .withMaxSegmentRows(cap)
                .withVectorStorage(storage);
    }

    private static TieredIndex.Config mapped() {
        return config(TieredIndex.VectorStorage.MAPPED, 10, CAP);
    }

    private TieredIndex track(TieredIndex t) {
        opened.add(t);
        return t;
    }

    private TieredIndex tier(TieredIndex.Config c) {
        return track(new TieredIndex(DIM, Metric.COSINE, c));
    }

    /** a mapped tier that has its directory from the checkpoint of an empty tier */
    private TieredIndex attached() throws IOException {
        TieredIndex t = tier(mapped());
        t.checkpoint(dir);
        return t;
    }

    private static float[] vec(long seed, long id) {
        return TierT.vec(seed, id, DIM);
    }

    private static void add(TieredIndex t, long from, long to) {
        for (long id = from; id < to; id++) t.add(id, vec(SEED, id));
    }

    private static List<TieredIndex.IdVector> records(long seed, long from, long to) {
        List<TieredIndex.IdVector> r = new ArrayList<>();
        for (long id = from; id < to; id++) r.add(new TieredIndex.IdVector(id, vec(seed, id)));
        return r;
    }

    static Set<String> segmentFiles(Path d) throws IOException {
        try (Stream<Path> s = Files.list(d)) {
            return s.map(p -> p.getFileName().toString())
                    .filter(n -> n.startsWith("seg-"))
                    .collect(Collectors.toCollection(TreeSet::new));
        }
    }

    private static Set<String> named(Path d) throws IOException {
        return Manifest.readLatest(d).entries().stream()
                .map(e -> Manifest.segName(e.segId()))
                .collect(Collectors.toCollection(TreeSet::new));
    }

    private static void assertAllMapped(TieredIndex t, int segments) {
        boolean[] want = new boolean[segments];
        Arrays.fill(want, true);
        assertArrayEquals(want, t.segmentsMapped(), "every segment is mapped: " + Arrays.toString(t.segmentSizes()));
    }

    private static List<String> answers(TieredIndex t) {
        List<float[]> qs = new ArrayList<>();
        for (int i = 0; i < 25; i++) qs.add(vec(SEED + 1, i));
        return TierHaltTest.digest(t, qs.toArray(new float[0][]));
    }

    /** the same writes, seals, merge, and rebuild on a heap tier give the same hits, and the mapped tier holds no fp32 vector of a segment */
    @ParameterizedTest
    @EnumSource(TieredIndex.MergeMode.class)
    void sealsMergesAndRebuildsAreMappedWithoutAReopen(TieredIndex.MergeMode mode) throws IOException {
        TieredIndex m = tier(mapped().withMergeMode(mode));
        m.checkpoint(dir);
        TieredIndex h = tier(config(TieredIndex.VectorStorage.HEAP, 10, CAP).withMergeMode(mode));
        h.checkpoint(other);
        for (TieredIndex t : List.of(m, h)) {
            add(t, 0, 700); // a seal of three segments
            t.sealNow();
        }
        assertAllMapped(m, 3);
        assertArrayEquals(new boolean[3], h.segmentsMapped(), "a heap tier maps nothing");
        assertEquals(3, segmentFiles(dir).size(), "one file for each segment");
        assertEquals(0, segmentFiles(other).size(), "a heap tier writes only at a checkpoint");
        assertEquals(answers(h), answers(m));
        assertTrue(
                h.bytesHeld() - m.bytesHeld() >= 4L * DIM * 700, "heap " + h.bytesHeld() + ", mapped " + m.bytesHeld());

        for (TieredIndex t : List.of(m, h)) {
            for (long id = 0; id < 700; id += 3) t.delete(id);
            add(t, 700, 760);
            t.sealNow();
            t.mergeNow();
        }
        assertAllMapped(m, m.segmentCount());
        assertEquals(
                m.segmentCount(),
                segmentFiles(dir).size(),
                "the files of the merged segments are deleted: no manifest named them");
        assertEquals(answers(h), answers(m));

        for (TieredIndex t : List.of(m, h)) t.rebuildFrom(records(SEED, 100, 900));
        assertAllMapped(m, 3);
        assertEquals(3, segmentFiles(dir).size());
        assertEquals(answers(h), answers(m));

        for (TieredIndex t : List.of(m, h))
            t.rebuildFrom(() -> new TieredIndex.Snapshot(899, records(SEED, 0, 650)), 5L);
        assertAllMapped(m, 3);
        assertEquals(3, segmentFiles(dir).size());
        assertEquals(answers(h), answers(m));
    }

    @Test
    void checkpointNamesTheWrittenFiles() throws IOException {
        TieredIndex t = attached();
        add(t, 0, 700);
        t.sealNow();
        add(t, 700, 720); // a tail
        t.delete(5);
        Set<String> written = segmentFiles(dir);
        List<String> want = answers(t);
        t.checkpoint(dir);
        assertEquals(written, named(dir), "the manifest names the files that the seal wrote");
        assertEquals(written, segmentFiles(dir));
        assertAllMapped(t, 3);
        t.checkpoint(dir); // nothing to record
        assertEquals(written, segmentFiles(dir));

        // a merge of named segments leaves their files for the next checkpoint, which removes them
        t.mergeNow();
        Set<String> both = segmentFiles(dir);
        assertTrue(
                both.containsAll(written) && both.size() > written.size(),
                "the named files stay until a checkpoint: " + both);
        assertEquals(written, named(dir));
        // a second merge input that no manifest named goes at once
        add(t, 720, 800);
        t.sealNow();
        t.mergeNow();
        // the three named files, and of the current three segments the two that no manifest names yet
        assertEquals(3, t.segmentCount());
        assertEquals(
                5,
                segmentFiles(dir).size(),
                "named files and the files of the current segments only: " + segmentFiles(dir));
        t.checkpoint(dir);
        assertEquals(named(dir), segmentFiles(dir));
        want = answers(t);
        t.close();
        TieredIndex u = track(TieredIndex.open(dir, mapped()));
        assertAllMapped(u, u.segmentCount());
        assertEquals(want, answers(u));
    }

    @Test
    void closeLeavesNoFileThatNoManifestNamed() throws IOException {
        TieredIndex t = attached();
        add(t, 0, 400);
        t.sealNow();
        t.checkpoint(dir);
        Set<String> named = named(dir);
        add(t, 400, 800);
        t.sealNow();
        assertTrue(segmentFiles(dir).size() > named.size());
        t.close();
        assertEquals(named, segmentFiles(dir));
        try (TieredIndex u = TieredIndex.open(dir, mapped())) {
            assertEquals(400, u.size());
        }
    }

    @Test
    void aTierWithoutADirectoryBuildsOnTheHeap() {
        TieredIndex t = tier(mapped());
        add(t, 0, 400);
        t.sealNow();
        assertArrayEquals(new boolean[2], t.segmentsMapped());
    }

    @Test
    void anOpenedTierMapsWhatItBuilds() throws IOException {
        try (TieredIndex t = new TieredIndex(DIM, Metric.COSINE, config(TieredIndex.VectorStorage.HEAP, 10, CAP))) {
            add(t, 0, 200);
            t.checkpoint(dir);
        }
        TieredIndex t = track(TieredIndex.open(dir, mapped()));
        add(t, 200, 400);
        t.sealNow();
        assertAllMapped(t, 2);
        assertEquals(2, segmentFiles(dir).size());
    }

    @Test
    void aCheckpointIntoAnotherDirectoryTakesTheTierThere() throws IOException {
        TieredIndex t = attached();
        add(t, 0, 400);
        t.sealNow();
        List<String> want = answers(t);
        t.checkpoint(other);
        assertEquals(Set.of(), segmentFiles(dir), "the files that no manifest of the first directory named are gone");
        assertEquals(named(other), segmentFiles(other));
        assertEquals(want, answers(t));
        add(t, 400, 500);
        t.sealNow();
        assertEquals(
                named(other).size() + 1, segmentFiles(other).size(), "the next build writes into the new directory");
        assertEquals(Set.of(), segmentFiles(dir));
        t.checkpoint(other);
        assertEquals(named(other), segmentFiles(other));
    }

    @Test
    void aMissingFileIsWrittenAgainAndAChangedOneIsRefused() throws IOException {
        TieredIndex t = attached();
        add(t, 0, 200);
        t.sealNow();
        Path file = dir.resolve(segmentFiles(dir).iterator().next());
        Files.delete(file);
        List<String> want = answers(t);
        t.checkpoint(dir);
        assertEquals(named(dir), segmentFiles(dir));
        t.close();
        TieredIndex u = track(TieredIndex.open(dir, mapped()));
        assertEquals(want, answers(u));

        add(u, 200, 300);
        u.sealNow();
        Set<String> fresh = segmentFiles(dir);
        fresh.removeAll(named(dir));
        Path added = dir.resolve(fresh.iterator().next());
        try (FileChannel ch = FileChannel.open(added, StandardOpenOption.WRITE)) {
            ch.write(ByteBuffer.allocate(1), ch.size()); // one byte appended: the locator is no longer at the end
        }
        assertThrows(SegmentFormat.CorruptException.class, () -> u.checkpoint(dir));
        u.close();
        try (TieredIndex v = TieredIndex.open(dir, mapped())) {
            assertEquals(200, v.size(), "the generation before the damaged file");
        }
    }

    @Test
    void damageAfterTheCheckpointIsFoundByTheOpen() throws IOException {
        TieredIndex t = attached();
        add(t, 0, 200);
        t.sealNow();
        t.checkpoint(dir);
        t.close();
        Path file = dir.resolve(named(dir).iterator().next());
        try (FileChannel ch = FileChannel.open(file, StandardOpenOption.READ, StandardOpenOption.WRITE)) {
            SegmentInfo.Section vec = SegmentReader.inspect(file).section(SegmentFormat.S_VEC);
            ByteBuffer b = ByteBuffer.allocate(1);
            ch.read(b, vec.offset() + 17);
            b.put(0, (byte) (b.get(0) ^ 1)).rewind();
            ch.write(b, vec.offset() + 17);
        }
        assertThrows(CorruptStateException.class, () -> TieredIndex.open(dir, mapped()));
        // the fallback rebuild writes beside what is there, and the next checkpoint removes the damaged generation
        TieredIndex u = track(TieredIndex.open(dir, DIM, Metric.COSINE, mapped(), () -> records(SEED, 0, 200)));
        assertInstanceOf(SegmentFormat.CorruptException.class, u.openFallbackCause());
        assertAllMapped(u, 1);
        assertEquals(2, segmentFiles(dir).size());
        u.checkpoint(dir);
        assertEquals(named(dir), segmentFiles(dir));
    }

    @Test
    void twoTiersInOneDirectoryKeepEachOthersFiles() throws IOException {
        TieredIndex a = attached();
        add(a, 0, 200);
        a.sealNow();
        Set<String> ofA = segmentFiles(dir);
        List<String> wantA = answers(a);
        TieredIndex b = tier(mapped());
        add(b, 1000, 1200);
        b.sealNow(); // on the heap: b has no directory yet
        b.checkpoint(dir);
        assertTrue(
                segmentFiles(dir).containsAll(ofA),
                "the cleanup of the other tier keeps the file that waits for a checkpoint");
        assertTrue(java.util.Collections.disjoint(ofA, named(dir)), "and the other tier took another id");
        a.checkpoint(dir);
        assertEquals(ofA, named(dir), "which this tier names, although another tier published in between");
        assertEquals(wantA, answers(a));
        add(b, 1200, 1300);
        b.sealNow();
        b.checkpoint(dir);
        assertEquals(named(dir), segmentFiles(dir));
    }

    private enum Op {
        SEAL,
        MERGE,
        INSERT_MERGE,
        REBUILD,
        REBUILD_BESIDE_WRITES
    }

    private static void run(Op op, TieredIndex t) {
        switch (op) {
            case SEAL -> t.sealNow();
            case MERGE, INSERT_MERGE -> t.mergeNow();
            case REBUILD -> t.rebuildFrom(records(SEED, 0, 700));
            case REBUILD_BESIDE_WRITES -> t.rebuildFrom(() -> new TieredIndex.Snapshot(699, records(SEED, 0, 700)), 3L);
        }
    }

    /** a write that fails at any point of any build fails the call, leaves no file and no change, and the next try works */
    @ParameterizedTest
    @EnumSource(Op.class)
    void aFailedWriteFailsTheBuildAndLeavesNothing(Op op) throws IOException {
        // no background task: the worker of a standalone tier would try a failed seal again while the test looks
        TieredIndex t = track(new TieredIndex(
                DIM,
                Metric.COSINE,
                mapped().withMergeMode(
                                op == Op.INSERT_MERGE ? TieredIndex.MergeMode.INSERT : TieredIndex.MergeMode.REBUILD),
                host(new ArrayList<>(), r -> {})));
        t.checkpoint(dir);
        add(t, 0, 200);
        t.sealNow();
        add(t, 200, 250);
        t.sealNow();
        for (long id = 0; id < 40; id++) t.delete(id);
        add(t, 250, op == Op.SEAL ? 900 : 270);
        if (op != Op.SEAL) add(t, 300, 330);
        List<String> want = answers(t);
        int size = t.size();
        Set<String> files = segmentFiles(dir);
        int[] segments = t.segmentSizes();
        int parts = op == Op.INSERT_MERGE ? 1 : op == Op.MERGE ? 1 : 3;
        for (TieredIndex.SpillStep step :
                new TieredIndex.SpillStep[] {TieredIndex.SpillStep.WRITTEN, TieredIndex.SpillStep.MAPPED}) {
            for (int failAt = 1; failAt <= parts; failAt++) {
                final int at = failAt;
                AtomicInteger seen = new AtomicInteger();
                t.setSpillHook((s, f) -> {
                    if (s == step && seen.incrementAndGet() == at) throw new IOException("disk full");
                });
                assertThrows(UncheckedIOException.class, () -> run(op, t), op + " " + step + " " + at);
                assertEquals(at, seen.get());
                assertEquals(files, segmentFiles(dir), op + " " + step + " " + at + " leaves no file");
                assertArrayEquals(segments, t.segmentSizes());
                assertEquals(size, t.size());
                assertEquals(want, answers(t));
            }
        }
        t.setSpillHook(null);
        run(op, t);
        assertAllMapped(t, t.segmentCount());
        assertEquals(t.segmentCount(), segmentFiles(dir).size());
        t.checkpoint(dir);
        assertEquals(named(dir), segmentFiles(dir));
    }

    @ParameterizedTest
    @EnumSource(FaultHook.Step.class)
    void aCutPublishLeavesADirectoryThatTheNextCheckpointCleans(FaultHook.Step cut) throws IOException {
        TieredIndex t = attached();
        add(t, 0, 200);
        t.sealNow();
        t.checkpoint(dir);
        add(t, 200, 400);
        t.sealNow();
        assertThrows(
                IOException.class,
                () -> t.checkpoint(dir, s -> {
                    if (s == cut) throw new IOException("cut");
                }));
        // whatever the cut left opens: a copy, so that the tier goes on in its directory
        Path copy = Files.createDirectory(other.resolve("copy"));
        try (Stream<Path> s = Files.list(dir)) {
            for (Path p : s.toList())
                if (!p.getFileName().toString().equals(DirectoryLock.FILE))
                    Files.copy(p, copy.resolve(p.getFileName()));
        }
        try (TieredIndex u = TieredIndex.open(copy, mapped())) {
            assertEquals(cut.ordinal() >= FaultHook.Step.MANIFEST_RENAMED.ordinal() ? 400 : 200, u.size());
        }
        t.mergeNow(); // retires the segment whose file the cut publish named: the file is not the tier's to
        // delete any more
        List<String> want = answers(t);
        t.checkpoint(dir);
        assertEquals(named(dir), segmentFiles(dir));
        assertEquals(want, answers(t));
        t.close();
        try (TieredIndex u = TieredIndex.open(dir, mapped())) {
            assertEquals(want, answers(u));
        }
    }

    /** records that are made while they are read, each remembered weakly */
    private static Iterable<TieredIndex.IdVector> tracked(
            int n, List<WeakReference<float[]>> refs, IntFunction<Void> before) {
        return () -> new Iterator<>() {
            private int i;

            @Override
            public boolean hasNext() {
                return i < n;
            }

            @Override
            public TieredIndex.IdVector next() {
                before.apply(i);
                float[] v = vec(SEED, i);
                refs.add(new WeakReference<>(v));
                return new TieredIndex.IdVector(i++, v);
            }
        };
    }

    private static int reachableAfter(TieredIndex t, int n, int lookAt) {
        List<WeakReference<float[]>> refs = new ArrayList<>();
        AtomicInteger reachable = new AtomicInteger(-1);
        t.rebuildFrom(tracked(n, refs, i -> {
            if (i == lookAt) {
                System.gc();
                reachable.set((int) refs.stream().filter(r -> r.get() != null).count());
            }
            return null;
        }));
        assertEquals(n, t.size());
        return reachable.get();
    }

    @Test
    void aRebuildDoesNotKeepItsInput() throws IOException {
        int n = 8 * CAP, lookAt = 7 * CAP + CAP / 2;
        TieredIndex m = attached();
        int kept = reachableAfter(m, n, lookAt);
        assertTrue(
                kept >= 0 && kept <= CAP,
                "at most one part of the input is held after " + lookAt + " rows, and " + kept + " vectors are");
        assertAllMapped(m, 8);
        // the same look at a tier that builds on the heap, so that the count above can fail
        assertEquals(lookAt, reachableAfter(tier(config(TieredIndex.VectorStorage.HEAP, 10, CAP)), n, lookAt));
    }

    @Test
    void aLaterDuplicateHidesTheEarlierRow() throws IOException {
        for (int small : new int[] {10, 500}) { // also a smallLimit above the segment limit
            TieredIndex t = tier(config(TieredIndex.VectorStorage.MAPPED, small, CAP));
            Path d = Files.createDirectory(other.resolve("dup" + small));
            t.checkpoint(d);
            List<TieredIndex.IdVector> src = records(SEED, 0, 700);
            src.addAll(records(SEED + 9, 100, 200)); // in a later part than the first copies
            src.addAll(records(SEED + 9, 690, 695));
            t.rebuildFrom(src);
            assertEquals(700, t.size());
            assertAllMapped(t, t.segmentCount());
            assertHolds(t);
            t.checkpoint(d);
            t.close();
            TieredIndex u = track(TieredIndex.open(d, config(TieredIndex.VectorStorage.MAPPED, small, CAP)));
            assertEquals(700, u.size());
            assertHolds(u);
        }
    }

    private static void assertHolds(TieredIndex t) {
        for (long id = 0; id < 700; id++) {
            long wanted = id;
            boolean replaced = id >= 100 && id < 200 || id >= 690 && id < 695;
            Hit[] h = t.search(vec(replaced ? SEED + 9 : SEED, id), 2, x -> x == wanted);
            assertEquals(1, h.length, "id " + id);
            assertEquals(1.0f, h[0].score(), 1e-4f, "id " + id + " has its last vector");
        }
    }

    @Test
    void aSourceBelowSmallLimitStaysInTheTail() throws IOException {
        TieredIndex t = tier(config(TieredIndex.VectorStorage.MAPPED, 500, CAP));
        t.checkpoint(dir);
        t.rebuildFrom(records(SEED, 0, 450));
        assertEquals(0, t.segmentCount());
        assertEquals(450, t.pendingTail());
        assertEquals(Set.of(), segmentFiles(dir));
        t.rebuildFrom(List.of());
        assertEquals(0, t.size());
    }

    /** a host that records what its permits are asked for */
    private static HostEnv host(List<Long> asked, Executor executor) {
        return new HostEnv() {
            @Override
            public Executor executor() {
                return executor;
            }

            @Override
            public Permit acquireBuild(BuildKind kind, long estimatedPeakBytes) {
                asked.add(estimatedPeakBytes);
                return () -> {};
            }
        };
    }

    @Test
    void thePermitCountsTheMappedLayoutAndOneSegment() throws IOException {
        List<Long> asked = new ArrayList<>();
        HostEnv host = host(asked, Runnable::run);
        TieredIndex heap =
                track(new TieredIndex(DIM, Metric.COSINE, config(TieredIndex.VectorStorage.HEAP, 10, CAP), host));
        TieredIndex t = track(new TieredIndex(DIM, Metric.COSINE, mapped(), host));
        assertEquals(
                heap.estimatedBuildBytes(1000),
                t.estimatedBuildBytes(1000),
                "without a directory it builds on the heap");
        t.checkpoint(dir);
        assertEquals(
                heap.estimatedBuildBytes(1000) - 4L * DIM * 1000, t.estimatedBuildBytes(1000), "one fp32 copy less");
        asked.clear();
        t.rebuildFrom(records(SEED, 0, 8 * CAP));
        // one permit at a time: the first for one part and its input, each later one with the segments finished before
        // it on top
        assertEquals(8, asked.size(), asked.toString());
        assertEquals(t.estimatedBuildBytes(CAP) + 4L * DIM * CAP, asked.get(0));
        for (int i = 1; i < asked.size(); i++) assertTrue(asked.get(i) > asked.get(i - 1), asked.toString());
        assertTrue(asked.get(7) < heap.estimatedRebuildBytes(8 * CAP));
        long finished = 12L * 16 + 100;
        assertEquals(
                t.estimatedBuildBytes(CAP) + 3L * CAP * finished,
                t.permitBytes(4 * CAP),
                "one part, and what the others keep on the heap");
    }
}
