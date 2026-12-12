package ai.humem.tiervec;

import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.List;
import java.util.concurrent.atomic.AtomicInteger;

/**
 * The child JVM of {@link MappedBuildHaltTest}. It checkpoints a mapped tier (two segments, a hidden row, a tail), writes what that
 * generation serves, then seals, merges, or rebuilds, and checkpoints again. It halts itself with {@link Runtime#halt} where the parent says:
 * at a {@link TieredIndex.SpillStep} of the build, after the build ({@code DONE}), or at a {@link FaultHook.Step} of the second checkpoint.
 *
 * <p>Arguments: index directory, directory for the expected answers, SEAL, MERGE, or REBUILD, the point, which time the point is reached.
 */
public final class MappedBuildHaltChild {

    private MappedBuildHaltChild() {}

    private static final int DIM = MappedBuildTest.DIM;

    static TieredIndex.Config config() {
        return MappedBuildTest.config(TieredIndex.VectorStorage.MAPPED, 10, MappedBuildTest.CAP);
    }

    static float[][] queries() {
        float[][] q = new float[20][];
        for (int i = 0; i < q.length; i++) q[i] = TierT.vec(2, i, DIM);
        return q;
    }

    private static void expect(TieredIndex t, Path file) throws IOException {
        List<String> want = TierHaltTest.digest(t, queries());
        want.add(0, Integer.toString(t.size()));
        Files.write(file, want);
    }

    private static void halt() {
        Runtime.getRuntime().halt(MappedBuildHaltTest.HALT_CODE);
    }

    public static void main(String[] args) throws Exception {
        Path dir = Path.of(args[0]),
            expect = Path.of(args[1]);
        String op = args[2],
            at = args[3];
        int number = Integer.parseInt(args[4]);
        TieredIndex t = new TieredIndex(DIM, Metric.COSINE, config());
        t.checkpoint(dir);
        for (long id = 0; id < 250; id++) t.add(id, TierT.vec(1, id, DIM));
        t.sealNow();
        for (long id = 250; id < 400; id++) t.add(id, TierT.vec(1, id, DIM));
        t.sealNow();
        t.delete(7);
        for (long id = 400; id < 1100; id++) t.add(id, TierT.vec(1, id, DIM));
        t.checkpoint(dir);
        expect(t, expect.resolve("before.txt"));

        AtomicInteger seen = new AtomicInteger();
        t.setSpillHook((step, file) -> {
            if (step.name().equals(at) && seen.incrementAndGet() == number) halt();
        });
        switch (op) {
            case "SEAL" -> t.sealNow();
            case "MERGE" -> t.mergeNow();
            case "REBUILD" -> {
                List<TieredIndex.IdVector> records = new ArrayList<>();
                for (long id = 100; id < 900; id++) records.add(new TieredIndex.IdVector(id, TierT.vec(1, id, DIM)));
                t.rebuildFrom(records);
            }
            default -> throw new IllegalArgumentException(op);
        }
        if (at.equals("DONE")) halt();
        expect(t, expect.resolve("after.txt"));
        t.checkpoint(dir, step -> {
            if (step.name().equals(at)) halt();
        });
        // not halted: the parent sees the exit code 0 and fails
    }
}
