package ai.humem.tiervec;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertTrue;

import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.List;
import java.util.concurrent.TimeUnit;
import org.junit.jupiter.api.io.TempDir;
import org.junit.jupiter.params.ParameterizedTest;
import org.junit.jupiter.params.provider.CsvSource;

/**
 * Gate 3 of #331 at 2,000 rows (#367): an open idle collection holds at most 1.25 x raw + 64 KiB of heap, under G1 with the smallest and the
 * largest region that the JVM picks at the size of the benchmark host. The collection is one sealed segment. Its vectors used to be one array
 * that G1 places in whole regions of its own (a "humongous" object): 6,144,000 bytes took one 8 MiB region, and 12,288,000 bytes took two, so
 * the collection held 1.4 times its raw size. The child is a separate JVM because the region size is a flag of the JVM.
 */
class SealedHeapRegionsTest {
    private static final int ROWS = 2_000, COLLECTIONS = 4;

    @TempDir
    Path dir;

    @ParameterizedTest(name = "dim={0}, G1 regions of {1} MiB")
    @CsvSource({"768,1", "768,8", "1536,1", "1536,8"})
    void anIdleSealedCollectionStaysWithinTheGateBarUnderEveryRegionSize(int dim, int regionMiB) throws Exception {
        final Path out = Files.createTempFile(dir, "child", ".log");
        final List<String> cmd = new ArrayList<>(List.of(
                Path.of(System.getProperty("java.home"), "bin", "java").toString(),
                "-Xmx1g",
                "-XX:+UseG1GC",
                "-XX:G1HeapRegionSize=" + regionMiB + "m",
                "--add-modules",
                "jdk.incubator.vector",
                "-cp",
                System.getProperty("java.class.path"),
                SealedHeapChild.class.getName(),
                Integer.toString(dim),
                Integer.toString(ROWS),
                Integer.toString(COLLECTIONS),
                dir.resolve("tiers").toString()));
        final Process p = new ProcessBuilder(cmd)
                .redirectErrorStream(true)
                .redirectOutput(out.toFile())
                .start();
        if (!p.waitFor(300, TimeUnit.SECONDS)) {
            p.destroyForcibly();
            throw new AssertionError("the child did not end: " + Files.readString(out, StandardCharsets.UTF_8));
        }
        final String log = Files.readString(out, StandardCharsets.UTF_8);
        assertEquals(0, p.exitValue(), log);
        final long per = field(log, "PER"), held = field(log, "HELD");
        final long raw = 4L * ROWS * dim, bar = raw * 5 / 4 + (64 << 10);
        assertEquals(1, field(log, "SEGMENTS"), log);
        assertEquals(0, field(log, "TAIL"), log);
        assertTrue(held >= raw, "bytesHeld " + held + " is below the raw size " + raw);
        assertTrue(
                per <= bar,
                "idle heap per collection " + per + " bytes, bar " + bar + " (1.25 x raw + 64 KiB, raw " + raw + "), "
                        + regionMiB + " MiB regions");
    }

    private static long field(String log, String name) {
        final java.util.regex.Matcher m =
                java.util.regex.Pattern.compile("\\b" + name + "=(-?\\d+)").matcher(log);
        assertTrue(m.find(), "no " + name + " in the child's output: " + log);
        return Long.parseLong(m.group(1));
    }
}
