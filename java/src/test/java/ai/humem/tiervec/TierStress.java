package ai.humem.tiervec;

import static org.junit.jupiter.api.Assertions.assertTrue;
import static org.junit.jupiter.api.Assertions.fail;

import java.io.BufferedReader;
import java.io.IOException;
import java.io.InputStreamReader;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.NoSuchFileException;
import java.nio.file.Path;
import java.nio.file.StandardCopyOption;
import java.util.ArrayList;
import java.util.Comparator;
import java.util.LinkedHashSet;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.SplittableRandom;
import java.util.TreeMap;
import java.util.TreeSet;
import java.util.concurrent.TimeUnit;
import java.util.function.Predicate;
import java.util.stream.Collectors;
import java.util.stream.Stream;

/**
 * The parent of the crash stress test (issue #60). One run is one directory and a number of lives: a child JVM ({@link TierStressChild})
 * runs writers, readers, checkpoints, seals and merges on it, and the parent kills it ({@link Process#destroyForcibly}, {@code SIGKILL} on
 * Linux) at a random moment: during the open that recovers from the kill before, between checkpoints, inside a checkpoint, or right after a
 * named publish step. Then the parent opens a copy of the directory and checks it against the journals of the child ({@link TierStressModel}),
 * and starts the next child on the directory as the kill left it, which checks it again after its own open.
 *
 * <p>What is checked after a kill. {@code TIER} mode: the opened index holds exactly the state of one moment of the run, no older than the
 * start of the last checkpoint that returned ({@link TierStressModel#checkCut}). {@code HOST} mode: the host recovers a prefix of its own
 * log, sometimes without its last transactions (never without a delete that a checkpoint may have persisted), and {@code open} with its
 * records gives exactly those records, without a fallback to a rebuild when a generation was published. Both: searches return live ids with
 * the scores of their current vectors only, and k hits when k rows qualify, the directory holds the files of its generation only, and it
 * takes the next checkpoint and open.
 *
 * <p>The seed fixes the settings, the calls that each writer draws and the kill plan. It does not fix how the threads interleave, so a
 * failure that depends on a race can need several runs with the seed. The files of a failed life are copied to
 * {@code target/surefire-reports/tier-stress}.
 *
 * <p>A process kill only: the operating system keeps what the process wrote. Nothing here is about power loss.
 */
final class TierStress {
    private TierStress() {}

    /** {@code delayMs}: the longest random wait after "ready"; {@code longEvery}: every so many lives one runs for 8 to 12 s (0: none) */
    record Options(TierStressModel.Mode mode, long seed, int lives, int delayMs, int longEvery) {
        String reproduce() {
            return "mvn -B -ntp verify -Pslow -Dtest=TierStressKillLongTest -Dsurefire.failIfNoSpecifiedTests=false -Dtiervec.stress.mode="
                    + mode
                    + " -Dtiervec.stress.seed=" + seed + " -Dtiervec.stress.seeds=1 -Dtiervec.stress.lives=" + lives
                    + " -Dtiervec.stress.delayMs=" + delayMs
                    + " -Dtiervec.stress.longEvery=" + longEvery;
        }
    }

    /** what the runs did, so that a log shows that the kills landed where they are meant to */
    static final class Report {
        int lives, forgot, droppedAtOpen;
        long calls, searches, counted, rebuilds, checkpoints, generations;
        final Map<String, Integer> kills = new TreeMap<>();

        @Override
        public String toString() {
            return "lives=" + lives + " calls=" + calls + " searches=" + searches + " countChecks=" + counted
                    + " checkpoints=" + checkpoints + " rebuilds=" + rebuilds + " livesWithForgottenTransactions="
                    + forgot + " opensThatDroppedRows=" + droppedAtOpen + " generations=" + generations + " kills="
                    + kills;
        }
    }

    private static final String[] KINDS = {"delay", "step", "checkpoint", "step", "open", "step", "delay", "checkpoint"
    };

    /** where to kill: after the {@code count}-th line that starts with {@code marker}, {@code delayNanos} later */
    private record Plan(String marker, int count, long delayNanos, boolean steps) {}

    private static Plan plan(Options o, int life, SplittableRandom r) {
        if (o.longEvery() > 0 && life % o.longEvery() == o.longEvery() - 1)
            return new Plan("ready", 1, 8_000_000_000L + r.nextLong(4_000_000_000L), false);
        String kind = KINDS[life % KINDS.length];
        switch (kind) {
            case "open":
                return new Plan("opening", 1, r.nextLong(60_000_000L), false);
            case "checkpoint":
                return new Plan("ckpt ", 2 + r.nextInt(6), r.nextLong(8_000_000L), r.nextBoolean());
            case "step": {
                FaultHook.Step[] all = FaultHook.Step.values();
                return new Plan(
                        "step " + all[r.nextInt(all.length)],
                        1 + r.nextInt(5),
                        r.nextBoolean() ? 0 : r.nextLong(2_000_000L),
                        true);
            }
            default:
                return new Plan("ready", 1, 50_000_000L + r.nextLong(o.delayMs() * 1_000_000L), r.nextInt(4) == 0);
        }
    }

    static Report run(Options o, Path work, Report report) throws Exception {
        Path index = work.resolve("index");
        TierStressModel.Base base = TierStressModel.Base.empty();
        long generation = 0;
        for (int life = 0; life < o.lives(); life++) {
            Path dir = Files.createDirectories(work.resolve("life-" + life));
            Plan p = plan(o, life, new SplittableRandom(TierStressModel.mix(o.seed(), life, 9)));
            String what = o.mode() + " seed " + o.seed() + ", life " + life + " (kill " + p.delayNanos() / 1000
                    + " us after line " + p.count() + " '" + p.marker() + "')";
            try {
                base.write(dir.resolve("base.txt"));
                List<String> out = runAndKill(o, life, index, dir, p);
                report.lives++;
                countKill(report, out);
                generation = verify(o, life, index, dir, base, generation, report, what);
                base = TierStressModel.Base.read(dir.resolve("next.txt"));
                report.generations = Math.max(report.generations, generation);
            } catch (Throwable failure) {
                String kept = keep(o, life, index, dir);
                throw new AssertionError(
                        what + " failed: " + failure.getMessage() + "\nFiles: " + kept + "\nRun again: "
                                + o.reproduce(),
                        failure);
            }
            delete(work.resolve("life-" + life));
        }
        return report;
    }

    // ---- the child ----

    private static List<String> runAndKill(Options o, int life, Path index, Path dir, Plan p) throws Exception {
        List<String> cmd = new ArrayList<>(List.of(
                Path.of(System.getProperty("java.home"), "bin", "java").toString(),
                "-Xmx384m",
                "-ea",
                "--add-modules",
                "jdk.incubator.vector"));
        if (Boolean.getBoolean("ai.humem.tiervec.scalar")) cmd.add("-Dai.humem.tiervec.scalar=true");
        cmd.addAll(List.of(
                "-cp",
                System.getProperty("java.class.path"),
                TierStressChild.class.getName(),
                index.toString(),
                dir.toString(),
                o.mode().name(),
                Long.toString(o.seed()),
                Integer.toString(life),
                Boolean.toString(p.steps())));
        Process process = new ProcessBuilder(cmd).redirectErrorStream(true).start();
        List<String> lines = new ArrayList<>();
        boolean[] ended = {false};
        Thread pump = new Thread(
                () -> {
                    try (BufferedReader in = new BufferedReader(
                            new InputStreamReader(process.getInputStream(), StandardCharsets.UTF_8))) {
                        for (String line = in.readLine(); line != null; line = in.readLine()) {
                            synchronized (lines) {
                                lines.add(line);
                                lines.notifyAll();
                            }
                        }
                    } catch (IOException killed) {
                        // the stream of a killed process can end with an error: what was read is what there is
                    } finally {
                        synchronized (lines) {
                            ended[0] = true;
                            lines.notifyAll();
                        }
                    }
                },
                "child-output");
        pump.start();
        boolean reached;
        boolean aliveAtKill;
        try {
            reached = await(lines, ended, l -> l.startsWith(p.marker()), p.count(), 90_000_000_000L);
            if (reached) TimeUnit.NANOSECONDS.sleep(p.delayNanos());
            aliveAtKill = process.isAlive();
        } finally {
            process.destroyForcibly();
            assertTrue(process.waitFor(60, TimeUnit.SECONDS), "the killed child did not end");
            pump.join(60_000);
        }
        List<String> out;
        synchronized (lines) {
            out = new ArrayList<>(lines);
        }
        Files.write(dir.resolve("child.log"), out);
        int bad = 0;
        while (bad < out.size() && !out.get(bad).startsWith("VIOLATION")) bad++;
        if (bad < out.size())
            fail("the child reported:\n" + String.join("\n", out.subList(bad, Math.min(out.size(), bad + 120))));
        if (!reached || !aliveAtKill) {
            fail((reached ? "the child ended by itself" : "the child did not get to the line") + ", its last output:\n"
                    + String.join("\n", out.subList(Math.max(0, out.size() - 60), out.size())));
        }
        return out;
    }

    private static boolean await(List<String> lines, boolean[] ended, Predicate<String> match, int count, long nanos)
            throws InterruptedException {
        long deadline = System.nanoTime() + nanos;
        int seen = 0, next = 0;
        synchronized (lines) {
            while (true) {
                for (; next < lines.size(); next++) {
                    if (lines.get(next).startsWith("VIOLATION")) return false;
                    if (match.test(lines.get(next)) && ++seen == count) return true;
                }
                long left = deadline - System.nanoTime();
                if (ended[0] || left <= 0) return false;
                TimeUnit.NANOSECONDS.timedWait(lines, left);
            }
        }
    }

    private static void countKill(Report report, List<String> out) {
        boolean ready = false;
        String inside = null;
        long[] stats = new long[4];
        for (String line : out) {
            if (line.equals("ready")) ready = true;
            else if (line.startsWith("ckpt ")) inside = "inside a checkpoint";
            else if (line.startsWith("ckpt-done ")) {
                inside = null;
                report.checkpoints++;
            } else if (line.startsWith("step ")) {
                inside = "after " + line.substring(5);
            } else if (line.startsWith("stats ")) {
                String[] s = line.split(" ");
                for (int i = 0; i < stats.length && s.length == stats.length + 1; i++)
                    stats[i] = Long.parseLong(s[i + 1]);
            }
        }
        report.searches += stats[1];
        report.counted += stats[2];
        report.rebuilds += stats[3];
        report.kills.merge(
                !ready ? "during the open" : inside != null ? inside : "between checkpoints", 1, Integer::sum);
    }

    // ---- after the kill ----

    /**
     * Opens a copy of what the kill left, checks it, and writes what the next child must find to {@code next.txt}. Returns the generation that
     * the directory holds, which never goes back.
     */
    private static long verify(
            Options o,
            int life,
            Path index,
            Path dir,
            TierStressModel.Base base,
            long generation,
            Report report,
            String what)
            throws Exception {
        Path copy = dir.resolve("verify");
        copy(index, copy);
        boolean persisted = Files.isDirectory(copy) && Manifest.hasManifest(copy);
        long found = persisted ? Manifest.readLatest(copy).generation() : 0;
        assertTrue(
                found >= generation,
                "the directory held generation " + generation + " before this life and holds " + found + " now");
        TieredIndex.Config cfg = TierStressModel.config(o.seed(), life);
        TierStressModel.Shape shape = TierStressModel.shape(o.seed());
        List<TierStressModel.Entry> checkpoints = TierStressModel.Journal.read(dir.resolve("checkpoints.log"));
        List<List<TierStressModel.Entry>> writers = new ArrayList<>();
        if (o.mode() == TierStressModel.Mode.TIER) {
            for (int w = 0; w < TierStressModel.WRITERS; w++)
                writers.add(TierStressModel.Journal.read(dir.resolve("writer-" + w + ".log")));
        } else {
            writers.add(TierStressModel.Journal.read(dir.resolve("host.log")));
        }
        // every version that this life or the state before it knows of, by id
        Map<Long, Set<Long>> versions = new TreeMap<>();
        base.state()
                .forEach((id, ver) ->
                        versions.computeIfAbsent(id, x -> new LinkedHashSet<>()).add(ver));
        for (List<TierStressModel.Entry> w : writers) {
            report.calls += w.size();
            for (TierStressModel.Entry e : w) {
                for (int i = 0; i < e.op().addIds().length; i++)
                    versions.computeIfAbsent(e.op().addIds()[i], x -> new LinkedHashSet<>())
                            .add(e.op().addVers()[i]);
                for (long id : e.op().deletes()) versions.computeIfAbsent(id, x -> new LinkedHashSet<>());
            }
        }
        if (!persisted)
            assertTrue(
                    checkpoints.stream().allMatch(c -> c.end() == TierStressModel.OPEN),
                    "a checkpoint returned and there is no manifest");
        TierStressModel.Base next;
        if (o.mode() == TierStressModel.Mode.TIER) {
            TreeMap<Long, Long> state = new TreeMap<>();
            // the first open after a kill, with no step before it
            TieredIndex t = persisted ? TieredIndex.open(copy, cfg) : null;
            try {
                if (t != null)
                    state = TierStressModel.dump(t, o.seed(), id -> versions.getOrDefault(id, Set.of()), what);
                String why = TierStressModel.checkCut(base.state(), writers, state, checkpoints);
                if (why != null) fail(why);
                if (t != null) checkOpened(t, o, life, copy, true, cfg, state, 0, versions);
            } finally {
                if (t != null) t.close();
            }
            next = new TierStressModel.Base(0, state);
        } else {
            next = recoverHost(
                    base,
                    writers.get(0),
                    checkpoints,
                    new SplittableRandom(TierStressModel.mix(o.seed(), life, 10)),
                    report);
            TierStressModel.Records records = new TierStressModel.Records(o.seed(), next);
            try (TieredIndex t = TieredIndex.open(copy, shape.dim(), shape.metric(), cfg, records)) {
                Throwable cause = t.openFallbackCause();
                if (persisted && cause != null)
                    throw new AssertionError("open threw the files of generation " + found + " away: " + cause, cause);
                if (!persisted)
                    assertTrue(
                            cause instanceof NoSuchFileException,
                            "an open of a directory without a manifest: " + cause);
                if (persisted && Manifest.readLatest(copy).generation() > found) report.droppedAtOpen++;
                TreeMap<Long, Long> state =
                        TierStressModel.dump(t, o.seed(), id -> versions.getOrDefault(id, Set.of()), what);
                String differs = TierStressModel.difference(next.state(), state);
                if (differs != null) fail("the opened index is not the host's records: " + differs);
                checkOpened(t, o, life, copy, persisted, cfg, state, next.maxId(), versions);
            }
        }
        next.write(dir.resolve("next.txt"));
        return found;
    }

    /**
     * The recovery of the host's own log after the kill. Every batch was journaled before it was applied, so the host may recover all of them.
     * It may also have lost the end of its log, as long as it kept every delete that a checkpoint may have persisted: the library cannot bring
     * a deleted row back (a host error), but ids above the recovered maximum are dropped by the open, and the host mints them again.
     */
    private static TierStressModel.Base recoverHost(
            TierStressModel.Base base,
            List<TierStressModel.Entry> log,
            List<TierStressModel.Entry> checkpoints,
            SplittableRandom r,
            Report report) {
        int covered = 0; // the transactions that a published generation may hold
        if (!checkpoints.isEmpty()) {
            TierStressModel.Entry last = checkpoints.get(checkpoints.size() - 1);
            for (TierStressModel.Entry e : log)
                if (e.start() < last.end()) covered++; // all of them when the checkpoint did not return
        }
        int floor = 0;
        for (int i = 0; i < covered; i++) if (log.get(i).op().deletes().length > 0) floor = i + 1;
        int choice = r.nextInt(10);
        int kept = choice < 3 ? log.size() : choice < 8 ? floor : floor + r.nextInt(log.size() - floor + 1);
        if (kept < log.size()) report.forgot++;
        TreeMap<Long, Long> state = new TreeMap<>(base.state());
        long max = base.maxId();
        for (TierStressModel.Entry e : log.subList(0, kept)) {
            e.op().applyTo(state);
            for (long id : e.op().addIds()) max = Math.max(max, id);
        }
        return new TierStressModel.Base(max, state);
    }

    /** the files of the recovered index (when they were read), searches on it, and the next publish and open. It closes {@code t}. */
    private static void checkOpened(
            TieredIndex t,
            Options o,
            int life,
            Path dir,
            boolean persisted,
            TieredIndex.Config cfg,
            TreeMap<Long, Long> state,
            long maxId,
            Map<Long, Set<Long>> versions)
            throws Exception {
        if (persisted) {
            Manifest m = Manifest.readLatest(dir);
            Set<String> want = new TreeSet<>();
            want.add(Manifest.manifestName(m.generation()));
            want.add(Manifest.tombName(m.tombGeneration()));
            if (m.tailRows() > 0) want.add(Manifest.tailName(m.generation()));
            for (Manifest.Entry e : m.entries()) want.add(Manifest.segName(e.segId()));
            try (Stream<Path> s = Files.list(dir)) {
                // a mapped tier may have sealed or merged since the open: a segment file that it holds for the next
                // checkpoint (or has just
                // deleted again) is not one that the open left
                Set<String> have = s.map(f -> f.getFileName().toString())
                        .filter(n -> !n.equals(DirectoryLock.FILE))
                        .filter(n -> want.contains(n) || !builtSinceTheOpen(dir, n))
                        .collect(Collectors.toCollection(TreeSet::new));
                if (!want.equals(have))
                    fail("open left other files than those of generation " + m.generation() + ": " + have
                            + ", expected " + want);
            }
        }
        SplittableRandom r = new SplittableRandom(TierStressModel.mix(o.seed(), life, 11));
        t.filterScanBelow(TierStressModel.filterScanBelow(o.seed(), life));
        search(t, o.seed(), state, versions, r);

        // the recovered directory goes on: more writes, a checkpoint, and an open that gives them back
        TreeMap<Long, Long> want = new TreeMap<>(state);
        TierStressModel.Shape shape = TierStressModel.shape(o.seed());
        List<Long> held = new ArrayList<>(want.keySet());
        for (int i = 0; i < 10 && !held.isEmpty(); i++) {
            long id = held.remove(r.nextInt(held.size()));
            assertTrue(t.delete(id), "delete of the live id " + id);
            want.remove(id);
        }
        long first = Math.max(maxId, 1_000_000_000L) + 1;
        for (long id = first; id < first + 20; id++) {
            t.add(id, TierStressModel.vector(o.seed(), id, id, shape.dim()));
            want.put(id, id);
        }
        if (r.nextBoolean()) t.sealNow();
        t.checkpoint(dir);
        t.close();
        try (TieredIndex u = TieredIndex.open(dir, cfg)) {
            TreeMap<Long, Long> again = TierStressModel.dump(
                    u,
                    o.seed(),
                    id -> want.containsKey(id) ? List.of(want.get(id)) : List.of(),
                    "after the next checkpoint");
            String differs = TierStressModel.difference(want, again);
            if (differs != null) fail("the next checkpoint and open lost or revived rows: " + differs);
        }
    }

    /** searches on an index that nobody writes: only live ids, the scores of their current vectors, and k hits when k rows qualify */
    private static void search(
            TieredIndex t, long seed, TreeMap<Long, Long> state, Map<Long, Set<Long>> versions, SplittableRandom r) {
        TierStressModel.Shape shape = TierStressModel.shape(seed);
        List<Long> ids = new ArrayList<>(versions.keySet());
        if (ids.isEmpty()) return;
        for (int i = 0; i < 80; i++) {
            TierStressModel.Query q = TierStressModel.query(r, shape, () -> ids.get(r.nextInt(ids.size())), () -> {
                long id = ids.get(r.nextInt(ids.size()));
                List<Long> v = new ArrayList<>(versions.get(id));
                return v.isEmpty() ? null : TierStressModel.vector(seed, id, v.get(r.nextInt(v.size())), shape.dim());
            });
            Hit[] hits = q.run(t);
            String bad = q.badShape(hits);
            if (bad == null) bad = wrongHit(hits, q.q(), seed, shape, state);
            if (bad == null && q.freshness() == TieredIndex.Freshness.FRESH) {
                long qualify = state.keySet().stream()
                        .filter(id -> q.allow() == null || q.allow().test(id))
                        .count();
                if (hits.length != Math.min(q.k(), qualify)) bad = hits.length + " hits, " + qualify + " rows qualify";
            }
            if (bad != null) fail("search (" + q.what() + ") after the open: " + bad);
        }
        // searches that start right on a vector that was deleted or replaced
        List<long[]> gone = new ArrayList<>();
        versions.forEach((id, vs) -> vs.forEach(v -> {
            if (!v.equals(state.get(id))) gone.add(new long[] {id, v});
        }));
        for (int i = 0; i < 100 && !gone.isEmpty(); i++) {
            long[] old = gone.remove(r.nextInt(gone.size()));
            long id = old[0];
            float[] q = TierStressModel.vector(seed, id, old[1], shape.dim());
            Hit[] own = t.search(q, 2, x -> x == id);
            String bad = own.length != (state.containsKey(id) ? 1 : 0)
                    ? "a search for the id returns " + own.length + " hits"
                    : wrongHit(own, q, seed, shape, state);
            if (bad == null) bad = wrongHit(t.search(q, 5, null), q, seed, shape, state);
            if (bad != null)
                fail("id " + id + ", old version " + old[1] + ", " + TierStressModel.version(state.get(id)) + " now: "
                        + bad);
        }
    }

    private static String wrongHit(
            Hit[] hits, float[] q, long seed, TierStressModel.Shape shape, Map<Long, Long> state) {
        for (Hit h : hits) {
            Long ver = state.get(h.id());
            if (ver == null) return "returned id " + h.id() + ", which is not live";
            if (!TierStressModel.scores(
                    shape.metric(), q, TierStressModel.vector(seed, h.id(), ver, shape.dim()), h.score())) {
                return "id " + h.id() + " has the score " + h.score() + ", which its version " + ver + " does not have";
            }
        }
        return null;
    }

    // ---- files ----

    /** whether {@code name} is a segment file that a tier of this process wrote when it built the segment */
    private static boolean builtSinceTheOpen(Path dir, String name) {
        if (!name.startsWith("seg-") || !name.endsWith(".tvs")) return false;
        boolean held =
                PendingSegments.holds(PendingSegments.key(dir), Long.parseLong(name.substring(4, name.length() - 4)));
        return held || !Files.exists(dir.resolve(name));
    }

    private static void copy(Path from, Path to) throws Exception {
        if (!Files.isDirectory(from)) return;
        Files.createDirectories(to);
        try (Stream<Path> s = Files.list(from)) {
            for (Path f : s.toList()) {
                if (f.getFileName().toString().equals(DirectoryLock.FILE))
                    continue; // a lock is the operating system's, not the file's
                for (int attempt = 0; ; attempt++) {
                    try {
                        Files.copy(f, to.resolve(f.getFileName()), StandardCopyOption.REPLACE_EXISTING);
                        break;
                    } catch (IOException e) {
                        // Windows can keep a file of a killed process busy for a moment
                        if (attempt == 200 || !System.getProperty("os.name").startsWith("Windows")) throw e;
                        Thread.sleep(10);
                    }
                }
            }
        }
    }

    /** the directory as the kill left it (the checks work on a copy) and the journals of the life, for the report of the run */
    private static String keep(Options o, int life, Path index, Path dir) {
        Path to = Path.of("target", "surefire-reports", "tier-stress", o.mode() + "-seed-" + o.seed() + "-life-" + life)
                .toAbsolutePath();
        try {
            copy(index, to.resolve("index"));
            Files.createDirectories(to);
            try (Stream<Path> s = Files.list(dir)) {
                for (Path f : s.filter(Files::isRegularFile).toList())
                    Files.copy(f, to.resolve(f.getFileName()), StandardCopyOption.REPLACE_EXISTING);
            }
            return to.toString();
        } catch (Exception e) {
            return "not kept: " + e;
        }
    }

    private static void delete(Path dir) throws IOException {
        try (Stream<Path> s = Files.walk(dir)) {
            for (Path f : s.sorted(Comparator.reverseOrder()).toList()) {
                try {
                    Files.delete(f);
                } catch (IOException busy) {
                    // the temporary directory of the test removes what is left
                }
            }
        }
    }
}
