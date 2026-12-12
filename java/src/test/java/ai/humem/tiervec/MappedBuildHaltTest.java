package ai.humem.tiervec;

import static org.junit.jupiter.api.Assertions.assertEquals;

import java.io.File;
import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.List;
import java.util.Set;
import java.util.TreeSet;
import java.util.concurrent.TimeUnit;
import org.junit.jupiter.api.condition.DisabledOnOs;
import org.junit.jupiter.api.condition.OS;
import org.junit.jupiter.api.io.TempDir;
import org.junit.jupiter.params.ParameterizedTest;
import org.junit.jupiter.params.provider.CsvSource;

/**
 * A process that dies between the write of a segment file at build time and the checkpoint that would name it (#327): {@link
 * MappedBuildHaltChild} halts itself at a point of a seal, a merge, or a rebuild, after all of it, or inside the next checkpoint. The
 * directory must open as the generation before (or, from the rename on, the new one), serve its answers, and hold its files only.
 */
@DisabledOnOs(value = OS.WINDOWS, disabledReason = "the mapped tests do not run on Windows")
class MappedBuildHaltTest {
    static final int HALT_CODE = 43;

    @TempDir
    Path dir;

    @TempDir
    Path expect;

    @ParameterizedTest(name = "{0} halted at {1}, number {2}")
    @CsvSource({
        "SEAL, WRITTEN, 1",
        "SEAL, MAPPED, 2",
        "SEAL, DONE, 1",
        "MERGE, WRITTEN, 1",
        "MERGE, MAPPED, 1",
        "MERGE, SWAPPED, 1",
        "MERGE, DONE, 1",
        "REBUILD, WRITTEN, 2",
        "REBUILD, MAPPED, 3",
        "REBUILD, SWAPPED, 1",
        "REBUILD, DONE, 1",
        "SEAL, TAIL_WRITTEN, 1",
        "MERGE, MANIFEST_TMP_SYNCED, 1",
        "MERGE, MANIFEST_RENAMED, 1",
        "REBUILD, DIR_SYNCED_AFTER_RENAME, 1"
    })
    void theDirectoryOpensAfterAHalt(String op, String at, int number) throws Exception {
        Path log = expect.resolve("child.log");
        String java = Path.of(System.getProperty("java.home"), "bin", "java").toString();
        Process p = new ProcessBuilder(List.of(
                        java,
                        "--add-modules",
                        "jdk.incubator.vector",
                        "-Xmx256m",
                        "-cp",
                        System.getProperty("java.class.path"),
                        MappedBuildHaltChild.class.getName(),
                        dir.toString(),
                        expect.toString(),
                        op,
                        at,
                        Integer.toString(number)))
                .redirectErrorStream(true)
                .redirectOutput(new File(log.toString()))
                .start();
        if (!p.waitFor(120, TimeUnit.SECONDS)) {
            p.destroyForcibly();
            throw new AssertionError("the child did not end: " + Files.readString(log));
        }
        assertEquals(HALT_CODE, p.exitValue(), () -> "the child did not halt where it was told: " + read(log));

        boolean renamed = at.equals("MANIFEST_RENAMED") || at.equals("DIR_SYNCED_AFTER_RENAME");
        List<String> want = Files.readAllLines(expect.resolve(renamed ? "after.txt" : "before.txt"));
        TieredIndex.Config cfg = MappedBuildHaltChild.config();
        try (TieredIndex t = TieredIndex.open(dir, cfg)) {
            assertEquals(Integer.parseInt(want.get(0)), t.size());
            TierHaltTest.assertSameAnswers(
                    want.subList(1, want.size()),
                    TierHaltTest.digest(t, MappedBuildHaltChild.queries()),
                    op + " " + at);
            Manifest m = Manifest.readLatest(dir);
            Set<String> named = new TreeSet<>();
            for (Manifest.Entry e : m.entries()) named.add(Manifest.segName(e.segId()));
            assertEquals(named, MappedBuildTest.segmentFiles(dir), "the open removed the files that no manifest names");
            // and the directory goes on
            t.sealNow();
            t.mergeNow();
            t.checkpoint(dir);
        }
        try (TieredIndex t = TieredIndex.open(dir, cfg)) {
            assertEquals(Integer.parseInt(want.get(0)), t.size());
        }
    }

    private static String read(Path log) {
        try {
            return Files.readString(log);
        } catch (IOException e) {
            return e.toString();
        }
    }
}
