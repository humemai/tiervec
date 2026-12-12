package ai.humem.tiervec;

import static org.junit.jupiter.api.Assertions.assertArrayEquals;
import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertTrue;

import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.List;
import java.util.Random;
import java.util.TreeSet;
import java.util.concurrent.atomic.AtomicReference;
import java.util.stream.LongStream;
import java.util.stream.Stream;
import org.junit.jupiter.api.AfterEach;
import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.io.TempDir;

/**
 * Two tiers of one process that checkpoint into one directory (#247). They share the lock of the directory, so each checkpoint must stand
 * alone: a tier reuses its segment files only while the newest manifest there is the one it last read or wrote, and otherwise writes them
 * again. The last checkpoint wins, and {@code open} serves exactly what it wrote.
 */
class SharedDirectoryTest {
    private static final int DIM = 16;

    @TempDir
    Path tmp;

    private final List<TieredIndex> open = new ArrayList<>();

    @AfterEach
    void closeAll() {
        open.forEach(TieredIndex::close);
    }

    /** no automatic seal (sealNow builds the segment); one build thread, so equal vectors give an equal graph */
    private static TieredIndex.Config config() {
        return TieredIndex.Config.defaults().withTail(1_000_000, 10).withBuildThreads(1);
    }

    private TieredIndex tier() {
        TieredIndex t = new TieredIndex(DIM, Metric.L2, config());
        open.add(t);
        return t;
    }

    /** adds 100 rows with the ids first .. first + 99, vectors drawn from seed, and seals them into one segment */
    private static void addAndSeal(TieredIndex t, long first, long seed) {
        Random r = new Random(seed);
        for (long id = first; id < first + 100; id++) {
            float[] v = new float[DIM];
            for (int j = 0; j < DIM; j++) v[j] = r.nextFloat();
            t.add(id, v);
        }
        t.sealNow();
        assertTrue(t.awaitIdle(60_000));
    }

    /** the ids that open serves, all of them */
    private static long[] served(Path dir) throws IOException {
        try (TieredIndex u = TieredIndex.open(dir, config())) {
            long[] ids = Arrays.stream(u.search(new float[DIM], 1000, null))
                    .mapToLong(Hit::id)
                    .sorted()
                    .toArray();
            assertEquals(u.size(), ids.length);
            return ids;
        }
    }

    private static long[] range(long first, int n) {
        return LongStream.range(first, first + n).toArray();
    }

    private static TreeSet<String> segmentFiles(Path dir) throws IOException {
        TreeSet<String> out = new TreeSet<>();
        try (Stream<Path> s = Files.list(dir)) {
            s.map(p -> p.getFileName().toString())
                    .filter(n -> n.startsWith("seg-"))
                    .forEach(out::add);
        }
        return out;
    }

    @Test
    void aTierWritesItsSegmentAgainAfterAnotherTierDeletedIt() throws IOException {
        // A, B, A: B's cleanup deleted A's segment file; before the fix A failed on every retry with
        // NoSuchFileException
        Path dir = tmp.resolve("one");
        TieredIndex a = tier(), b = tier();
        addAndSeal(a, 0, 1);
        addAndSeal(b, 1000, 2);
        a.checkpoint(dir);
        b.checkpoint(dir);
        assertArrayEquals(range(1000, 100), served(dir));
        a.checkpoint(dir);
        assertArrayEquals(range(0, 100), served(dir), "the last checkpoint wins");
        a.checkpoint(dir);
        assertArrayEquals(range(0, 100), served(dir), "and the next one has nothing to record");
    }

    @Test
    void aSegmentFileOfTheSameNameFromAnotherTierIsNotReused() throws IOException {
        // seed 2: B's segment has other vectors (before the fix: CorruptException on the length); seed 1: the same
        // vectors under other ids
        // (before the fix A's checkpoint returned and open served B's rows)
        for (long seed : new long[] {2, 1}) {
            Path dir = tmp.resolve("two-" + seed);
            TieredIndex a = tier(), b = tier();
            addAndSeal(a, 0, 1);
            a.checkpoint(dir);
            b.checkpoint(dir); // B is empty: its cleanup deletes A's segment file
            b.checkpoint(tmp.resolve(
                    "other-" + seed)); // B no longer knows a generation of dir, so it numbers its files from the disk
            addAndSeal(b, 1000, seed);
            b.checkpoint(dir); // B writes a segment file under the name that A's last manifest gives its own
            assertArrayEquals(range(1000, 100), served(dir), "seed " + seed);
            a.checkpoint(dir);
            assertArrayEquals(range(0, 100), served(dir), "seed " + seed + ": open serves what A's checkpoint wrote");
        }
    }

    @Test
    void aTierThatIsTheNewestStillReusesItsFiles() throws IOException {
        Path dir = tmp.resolve("own");
        TieredIndex a = tier();
        addAndSeal(a, 0, 1);
        a.checkpoint(dir);
        TreeSet<String> segs = segmentFiles(dir);
        a.add(5000, new float[DIM]);
        a.checkpoint(dir);
        assertEquals(segs, segmentFiles(dir), "no segment file written again");

        // a tier opened from A's generation reuses A's files too, and A then writes its own again: both checkpoints
        // work
        TieredIndex b = TieredIndex.open(dir, config());
        open.add(b);
        b.add(6000, new float[DIM]);
        b.checkpoint(dir);
        assertEquals(segs, segmentFiles(dir), "B read the newest generation and reuses its file");
        a.add(7000, new float[DIM]);
        a.checkpoint(dir);
        long[] want = LongStream.concat(LongStream.range(0, 100), LongStream.of(5000, 7000))
                .toArray();
        assertArrayEquals(want, served(dir));
        assertEquals(1, segmentFiles(dir).size());
        assertTrue(!segs.equals(segmentFiles(dir)), "A wrote its segment again under a new id");
    }

    @Test
    void checkpointsOfTwoTiersIntoOneDirectoryRunOneAtATime() throws Exception {
        // B checkpoints while A is inside its publish. B must wait: its cleanup would delete the files that A has
        // written and not named yet
        Path dir = tmp.resolve("both");
        TieredIndex a = tier(), b = tier();
        addAndSeal(a, 0, 1);
        addAndSeal(b, 1000, 2);
        a.checkpoint(dir);
        a.add(5000, new float[DIM]);
        AtomicReference<Throwable> failed = new AtomicReference<>();
        Thread other = new Thread(() -> {
            try {
                b.checkpoint(dir);
            } catch (Throwable e) {
                failed.set(e);
            }
        });
        boolean[] waited = new boolean[1];
        a.checkpoint(dir, step -> {
            if (step != FaultHook.Step.TAIL_WRITTEN || other.getState() != Thread.State.NEW) return;
            other.start();
            try {
                other.join(500);
            } catch (InterruptedException e) {
                throw new IOException(e);
            }
            waited[0] = other.isAlive();
        });
        other.join(60_000);
        assertEquals(null, failed.get());
        assertTrue(waited[0], "B waited for A's publish");
        assertArrayEquals(range(1000, 100), served(dir), "B checkpointed last");
    }
}
