package ai.humem.tiervec;

import java.nio.file.Files;
import java.nio.file.Path;
import org.junit.jupiter.api.Tag;
import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.io.TempDir;

/**
 * The long run of the crash stress test ({@link TierStress}, issue #60): many seeds in both modes, every life ended by a kill, some lives
 * long. The system properties below choose another run; a failure prints the command that runs its seed again.
 *
 * <p>{@code tiervec.stress.seed} is the first seed (default: from {@code GITHUB_RUN_NUMBER} and the JDK, so that every scheduled run takes
 * new seeds, or 100), {@code tiervec.stress.seeds} how many seeds (default 3), {@code tiervec.stress.minutes} to go on with new seeds for
 * that long instead, {@code tiervec.stress.lives} the lives of one seed (default 32), {@code tiervec.stress.delayMs} the longest random wait
 * before a kill (default 1200), {@code tiervec.stress.longEvery} how often a life runs for 8 to 12 s (default every 16th),
 * {@code tiervec.stress.mode} one mode only. One test JVM of the build may run for 30 minutes, so {@code minutes} has to stay below that.
 */
@Tag("slow")
class TierStressKillLongTest {
    @TempDir
    Path dir;

    @Test
    void manySeedsRecoverFromKills() throws Exception {
        String run = System.getenv("GITHUB_RUN_NUMBER");
        long first = Long.getLong(
                "tiervec.stress.seed",
                run == null
                        ? 100L
                        : Long.parseLong(run) * 1000L + Runtime.version().feature() * 10L);
        int seeds = Integer.getInteger("tiervec.stress.seeds", 3);
        int minutes = Integer.getInteger("tiervec.stress.minutes", 0);
        int lives = Integer.getInteger("tiervec.stress.lives", 32);
        int delayMs = Integer.getInteger("tiervec.stress.delayMs", 1200);
        int longEvery = Integer.getInteger("tiervec.stress.longEvery", 16);
        String only = System.getProperty("tiervec.stress.mode");
        long end = System.nanoTime() + minutes * 60_000_000_000L;
        System.out.println(
                "STRESS first seed " + first + (minutes > 0 ? ", for " + minutes + " minutes" : ", " + seeds + " seeds")
                        + ", " + lives + " lives each");
        TierStress.Report total = new TierStress.Report();
        int done = 0;
        for (long seed = first; minutes > 0 ? System.nanoTime() < end : seed < first + seeds; seed++) {
            for (TierStressModel.Mode mode : TierStressModel.Mode.values()) {
                if (only != null && !mode.name().equalsIgnoreCase(only)) continue;
                TierStress.Report report = TierStress.run(
                        new TierStress.Options(mode, seed, lives, delayMs, longEvery),
                        Files.createDirectory(dir.resolve(mode + "-" + seed)),
                        new TierStress.Report());
                System.out.println("STRESS " + mode + " seed=" + seed + " " + report);
                add(total, report);
                done++;
            }
        }
        System.out.println("STRESS total runs=" + done + " " + total);
    }

    private static void add(TierStress.Report to, TierStress.Report r) {
        to.lives += r.lives;
        to.forgot += r.forgot;
        to.droppedAtOpen += r.droppedAtOpen;
        to.calls += r.calls;
        to.searches += r.searches;
        to.counted += r.counted;
        to.rebuilds += r.rebuilds;
        to.checkpoints += r.checkpoints;
        to.generations += r.generations;
        r.kills.forEach((where, n) -> to.kills.merge(where, n, Integer::sum));
    }
}
