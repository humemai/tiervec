package ai.humem.tiervec;

import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.NoSuchFileException;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.Comparator;
import java.util.Iterator;
import java.util.List;
import java.util.Map;
import java.util.TreeMap;
import java.util.concurrent.Executor;
import java.util.stream.Collectors;
import java.util.stream.Stream;

/**
 * The record source, the open with a record source and the rebuild from a snapshot, as scripted scenarios with the outcomes written as lines for the
 * Rust test {@code java_open_and_rebuild_are_equal} (issue #418, phase 6, rows host-record-source, open-record-source and rebuild-from). A line is
 * {@code key value}, tab separated. The script is the same in {@code rust/tests/open_probe.rs}: change one and the other changes with it. No scenario
 * sleeps or counts anything that depends on timing: every write that "arrives during" a rebuild is made by the calling thread from inside the
 * snapshot, so its place in the order is fixed.
 * Argument: a directory for the scenarios' files.
 */
public final class OpenProbe {
    static final int DIM = 12;
    static final long NONE = Manifest.NONE;
    static final StringBuilder OUT = new StringBuilder();
    static Path base;

    static void obs(String key, Object value) {
        OUT.append(key).append('\t').append(value).append('\n');
    }

    static float[] vec(long id, long salt, int dim) {
        float[] v = new float[dim];
        for (int d = 0; d < dim; d++) v[d] = ((id * 31 + salt * 1009 + d * 7L) % 97) / 97.0f;
        return v;
    }

    static float[] vec(long id, long salt) {
        return vec(id, salt, DIM);
    }

    static TieredIndex.IdVector rec(long id, long salt) {
        return new TieredIndex.IdVector(id, vec(id, salt));
    }

    static TieredIndex.Config config() {
        return new TieredIndex.Config(1_000_000, 0L, 10, 8, 4, 0.3, 0, 4, Quant.NONE, GraphIndex.Params.defaults().withM(8).withEfConstruction(64), 1);
    }

    static Path dir(String name) throws IOException {
        return base.resolve(name); // the base is a fresh directory of this run: nothing is there
    }

    /** a host with its records, an epoch, and a log of what the library asked */
    static final class Host implements RecordSource {
        long epoch;
        final int dim;
        final TreeMap<Long, float[]> records = new TreeMap<>();
        Long pinned; // the recovered maximum when it is not the highest id; Manifest.NONE for none
        final List<Long> asked = new ArrayList<>();
        final List<Long> above = new ArrayList<>();
        int allLive, recoveredCalls, epochCalls;

        Host(long epoch) {
            this(epoch, DIM);
        }

        Host(long epoch, int dim) {
            this.epoch = epoch;
            this.dim = dim;
        }

        Host put(long from, long to, long salt) {
            for (long id = from; id <= to; id++) records.put(id, vec(id, salt, dim));
            return this;
        }

        /** vectors that no two ids share (the others repeat after 97 ids), so that a swap of two payloads is seen */
        Host putDistinct(long from, long to) {
            for (long id = from; id <= to; id++) {
                float[] v = new float[dim];
                for (int d = 0; d < dim; d++) v[d] = id * 13f + d;
                records.put(id, v);
            }
            return this;
        }

        Host put(long from, long to) {
            return put(from, to, 0);
        }

        Host del(long from, long to) {
            for (long id = from; id <= to; id++) records.remove(id);
            return this;
        }

        public long epoch() {
            epochCalls++;
            return epoch;
        }

        public long recoveredMax() {
            recoveredCalls++;
            if (pinned != null) return pinned;
            return records.isEmpty() ? NONE : records.lastKey();
        }

        public boolean isLive(long id) {
            asked.add(id);
            return records.containsKey(id);
        }

        public Iterable<TieredIndex.IdVector> liveAbove(long id) {
            above.add(id);
            List<TieredIndex.IdVector> out = new ArrayList<>();
            for (Map.Entry<Long, float[]> e : records.tailMap(id, false).entrySet()) out.add(new TieredIndex.IdVector(e.getKey(), e.getValue()));
            return out;
        }

        public Iterable<TieredIndex.IdVector> allLive() {
            allLive++;
            List<TieredIndex.IdVector> out = new ArrayList<>();
            for (Map.Entry<Long, float[]> e : records.entrySet()) out.add(new TieredIndex.IdVector(e.getKey(), e.getValue()));
            return out;
        }

        void forget() {
            asked.clear();
            above.clear();
            allLive = 0;
            recoveredCalls = 0;
            epochCalls = 0;
        }
    }

    static String list(List<Long> l) {
        return l.stream().map(x -> x == NONE ? "none" : x.toString()).collect(Collectors.joining(","));
    }

    static String kind(Throwable e) {
        if (e == null) return "none";
        if (e instanceof NoSuchFileException n) return "nomanifest";
        if (e instanceof SegmentFormat.MismatchException) return "mismatch";
        if (e instanceof SegmentFormat.CorruptException) return "corrupt";
        if (e instanceof SegmentFormat.UnsupportedException) return "unsupported";
        if (e instanceof BuildRefusedException) return "refused";
        if (e instanceof DirectoryLockedException) return "locked";
        if (e instanceof ClosedException) return "closed";
        if (e instanceof IllegalArgumentException) return "argument";
        if (e instanceof IOException) return "io";
        return e.getClass().getSimpleName();
    }

    /** what the tier is, and what it holds against the records that it should hold ('=' the same vector, '!' a vector that is not in the records, '.' not held) */
    static void tier(String key, TieredIndex t, Map<Long, float[]> expected, long maxId) {
        obs(key + ".epoch", t.epoch() == NONE ? "none" : t.epoch());
        obs(key + ".live", t.size());
        obs(key + ".segments", t.stats().segments());
        obs(key + ".tail", t.pendingTail());
        obs(key + ".cause", kind(t.openFallbackCause()));
        if (expected != null) {
            StringBuilder s = new StringBuilder();
            for (long id = 1; id <= maxId; id++) {
                float[] q = expected.containsKey(id) ? expected.get(id) : vec(id, 0);
                final long target = id;
                Hit[] r = t.search(q, 1, x -> x == target);
                s.append(r.length == 0 ? '.' : expected.containsKey(id) && Math.abs(r[0].score()) < 1e-6f ? '=' : '!');
            }
            obs(key + ".ids", s);
        }
    }

    static void calls(String key, Host h) {
        List<Long> sorted = new ArrayList<>(h.asked);
        sorted.sort(null);
        obs(key + ".asked", sorted.size() + ":" + list(sorted)); // the ids that isLive got, sorted, a repeated one repeated
        obs(key + ".above", list(h.above));
        obs(key + ".allLive", h.allLive);
        obs(key + ".recoveredMax", h.recoveredCalls);
        h.forget();
    }

    /** the directory as it was persisted, read without a record source: what the files hold, whatever the host holds now */
    static void raw(String key, Path d, Map<Long, float[]> expected, long maxId) throws IOException {
        try (TieredIndex t = TieredIndex.open(d, config())) {
            tier(key, t, expected, maxId);
        }
    }

    static Map<Long, float[]> upTo(Map<Long, float[]> m, long max) {
        return new TreeMap<>(((TreeMap<Long, float[]>) m).headMap(max, true));
    }

    /** the vectors of some ids, each against its own: '=' the same, '!' another vector, '.' not held */
    static void spot(String key, TieredIndex t, Map<Long, float[]> expected, long... ids) {
        StringBuilder s = new StringBuilder();
        for (long id : ids) {
            Hit[] r = t.search(expected.get(id), 1, x -> x == id);
            s.append(id).append(r.length == 0 ? '.' : Math.abs(r[0].score()) < 1e-6f ? '=' : '!').append(',');
        }
        obs(key + ".spot", s);
    }

    static TieredIndex open(Path d, Host h) {
        return TieredIndex.open(d, h.dim, Metric.L2, config(), h);
    }

    /** an open that may fail: the tier, or null with the kind of the failure on the line */
    static TieredIndex tryOpen(String key, Path d, Host h, int dim, Metric metric, HostEnv env) {
        try {
            TieredIndex t = TieredIndex.open(d, dim, metric, config(), h, env == null ? HostEnv.standalone() : env);
            obs(key + ".outcome", "ok");
            return t;
        } catch (RuntimeException e) {
            obs(key + ".outcome", kind(e));
            return null;
        }
    }

    /** a directory with the host's records as a cold tier would checkpoint them, after the given extra step */
    static void persist(Path d, Host h) throws IOException {
        TieredIndex t = open(d, h);
        t.checkpoint(d);
        t.close();
        h.forget();
    }

    static long count(Path d, String prefix) throws IOException {
        try (Stream<Path> s = Files.list(d)) {
            return s.filter(p -> p.getFileName().toString().startsWith(prefix)).count();
        }
    }

    static Path file(Path d, String prefix) throws IOException {
        try (Stream<Path> s = Files.list(d)) {
            return s.filter(p -> p.getFileName().toString().startsWith(prefix)).sorted().reduce((a, b) -> b).orElseThrow();
        }
    }

    /** a host that grants every build, or none */
    static final class Env implements HostEnv {
        boolean refuse;

        public Executor executor() {
            return Runnable::run;
        }

        public Permit acquireBuild(BuildKind kind, long bytes) {
            return refuse ? null : () -> {};
        }
    }

    static void opens() throws Exception {
        Path d = dir("o");
        Host h = new Host(7).put(1, 30);
        // a directory that is not there: a cold build from all_live, with the host's epoch
        TieredIndex t = open(d, h);
        tier("O1.cold", t, h.records, 40);
        calls("O1.cold", h);
        t.checkpoint(d);
        t.close();
        // the same records: nothing dropped, nothing replayed
        t = open(d, h);
        tier("O2.same", t, h.records, 40);
        calls("O2.same", h);
        t.close();
        // records above the high-water id go to the tail; checkpoint writes them
        h.put(31, 35);
        t = open(d, h);
        tier("O3.replay", t, h.records, 40);
        calls("O3.replay", h);
        t.checkpoint(d);
        t.close();
        // the host forgot id 33 and holds no longer 5 and 6: hidden or removed in memory, and not written
        h.del(33, 33).del(5, 6);
        t = open(d, h);
        tier("O4.liveness", t, h.records, 40);
        calls("O4.liveness", h);
        t.close();
        t = open(d, h);
        tier("O4.again", t, h.records, 40);
        calls("O4.again", h);
        t.checkpoint(d);
        t.close();
        // the host recovered to 32 only, and minted 33 and 34 again for other vectors: the tail rows above 32 are dropped for good
        h.del(34, 35).put(33, 34, 1);
        h.pinned = 32L;
        t = open(d, h);
        tier("O5.dropTail", t, h.records, 40);
        calls("O5.dropTail", h);
        t.close();
        raw("O5.raw", d, upTo(h.records, 32), 40); // the rows above 32 are gone from the files, not only from memory
        h.del(33, 34);
        t = open(d, h);
        tier("O5.durable", t, h.records, 40);
        calls("O5.durable", h);
        t.checkpoint(d);
        t.close();
        // recovered to 27: the segment holds rows above it, which are rebuilt away before the call returns
        h.del(28, 32).put(28, 29, 2);
        h.pinned = 27L;
        t = open(d, h);
        tier("O6.dropSegment", t, h.records, 40);
        calls("O6.dropSegment", h);
        t.close();
        raw("O6.raw", d, upTo(h.records, 27), 40);
        h.del(28, 29);
        t = open(d, h);
        tier("O6.durable", t, h.records, 40);
        calls("O6.durable", h);
        t.close();
        // the host holds no record and recovered none
        h.records.clear();
        h.pinned = null;
        t = open(d, h);
        tier("O7.none", t, h.records, 40);
        calls("O7.none", h);
        t.checkpoint(d);
        t.close();
        // a persisted tier without rows: the high-water id is none
        h.put(1, 3);
        t = open(d, h);
        tier("O7.afterNone", t, h.records, 40);
        calls("O7.afterNone", h);
        t.close();

        // a host at another epoch: cold, with the host's epoch
        d = dir("o-epoch");
        h = new Host(7).put(1, 30);
        persist(d, h);
        h.epoch = 8;
        h.put(31, 33);
        t = open(d, h);
        tier("O8.epoch", t, h.records, 40);
        calls("O8.epoch", h);
        t.checkpoint(d);
        t.close();
        t = open(d, h);
        tier("O8.afterCheckpoint", t, h.records, 40);
        calls("O8.afterCheckpoint", h);
        t.close();
        // a persisted state that never had an epoch
        d = dir("o-noepoch");
        t = new TieredIndex(DIM, Metric.L2, config());
        for (long id = 1; id <= 20; id++) t.add(id, vec(id, 0));
        t.checkpoint(d);
        t.close();
        h = new Host(7).put(1, 20);
        t = open(d, h);
        tier("O9.noEpoch", t, h.records, 25);
        calls("O9.noEpoch", h);
        t.close();
        // a dimension and a metric that are not the persisted ones
        d = dir("o-shape");
        h = new Host(7).put(1, 30);
        persist(d, h);
        Host h13 = new Host(7, 13).put(1, 15);
        t = tryOpen("O10.dim", d, h13, 13, Metric.L2, null);
        tier("O10.dim", t, null, 0);
        calls("O10.dim", h13);
        t.close();
        t = tryOpen("O10.metric", d, h, DIM, Metric.COSINE, null);
        tier("O10.metric", t, null, 0);
        calls("O10.metric", h);
        t.close();
        // a manifest with a changed byte
        d = dir("o-damaged");
        h = new Host(7).put(1, 30);
        persist(d, h);
        Path m = file(d, "manifest-");
        byte[] b = Files.readAllBytes(m);
        b[b.length / 2] ^= 0x55;
        Files.write(m, b);
        t = open(d, h);
        tier("O11.damaged", t, h.records, 40);
        calls("O11.damaged", h);
        t.checkpoint(d);
        t.close();
        t = open(d, h);
        tier("O11.repaired", t, h.records, 40);
        calls("O11.repaired", h);
        t.close();
        // the tail section cut off (one byte short: the generation file no longer has the length its body says), and a segment file lost
        d = dir("o-lost");
        h = new Host(7).put(1, 30);
        persist(d, h);
        h.put(31, 36);
        t = open(d, h);
        t.checkpoint(d);
        t.close();
        h.forget();
        Path gen = file(d, "manifest-");
        byte[] genBytes = Files.readAllBytes(gen);
        Files.write(gen, java.util.Arrays.copyOf(genBytes, genBytes.length - 1));
        t = open(d, h);
        tier("O12.lostTail", t, h.records, 40);
        calls("O12.lostTail", h);
        t.close();
        d = dir("o-lostseg");
        h = new Host(7).put(1, 30);
        persist(d, h);
        Files.delete(file(d, "seg-"));
        t = open(d, h);
        tier("O12.lostSegment", t, h.records, 40);
        calls("O12.lostSegment", h);
        t.close();
        // (the lock of the directory is not compared here: the tiers of one process share it in Java and exclude each other in this crate, row directory-lock)
        // a hidden row above the recovered maximum counts too: it must not stay in a segment under an id that the host may mint again
        d = dir("o-hidden");
        h = new Host(7).put(1, 28);
        persist(d, h);
        h.del(28, 28);
        h.pinned = 28L; // the recovered maximum would be 27 now: pinned at 28, the open that hides row 28 keeps it as a hidden row
        t = open(d, h);
        t.checkpoint(d);
        t.close();
        h.forget();
        h.pinned = 27L; // the hidden row 28 is the only one above it
        t = open(d, h);
        tier("O17.hiddenAbove", t, h.records, 40);
        calls("O17.hiddenAbove", h);
        t.close();
        raw("O17.raw", d, upTo(h.records, 27), 40);
        t = open(d, h);
        tier("O17.durable", t, h.records, 40);
        calls("O17.durable", h);
        t.close();
        // mapped vectors: the cold tier writes its segments into the directory as a seal does, and no manifest before the first checkpoint
        d = dir("o-mapped");
        Files.createDirectories(d);
        h = new Host(7).put(1, 30);
        TieredIndex.Config mapped = config().withVectorStorage(TieredIndex.VectorStorage.MAPPED);
        t = TieredIndex.open(d, DIM, Metric.L2, mapped, h);
        tier("O18.cold", t, h.records, 40);
        calls("O18.cold", h);
        obs("O18.cold.segFiles", count(d, "seg-"));
        obs("O18.cold.manifests", count(d, "manifest-"));
        t.checkpoint(d);
        obs("O18.checkpoint.segFiles", count(d, "seg-"));
        obs("O18.checkpoint.manifests", count(d, "manifest-"));
        t.close();
        h.put(31, 33);
        t = TieredIndex.open(d, DIM, Metric.L2, mapped, h);
        tier("O18.reopen", t, h.records, 40);
        calls("O18.reopen", h);
        t.close();
        // a host that refuses the build: a cold build, and a rebuild after a drop
        d = dir("o-refused");
        h = new Host(7).put(1, 30);
        Env env = new Env();
        env.refuse = true;
        t = tryOpen("O14.cold", d, h, DIM, Metric.L2, env);
        obs("O14.coldIsNull", t == null);
        env.refuse = false;
        t = TieredIndex.open(d, DIM, Metric.L2, config(), h, env);
        t.checkpoint(d);
        t.close();
        env.refuse = true;
        h.del(25, 30);
        t = tryOpen("O14.drop", d, h, DIM, Metric.L2, env);
        obs("O14.dropIsNull", t == null);
        env.refuse = false;
        t = tryOpen("O14.afterRefusal", d, h, DIM, Metric.L2, env);
        tier("O14.afterRefusal", t, h.records, 40);
        t.close();
        // no epoch
        h = new Host(NONE).put(1, 3);
        t = tryOpen("O15.noEpoch", dir("o-none"), h, DIM, Metric.L2, null);
        obs("O15.isNull", t == null);
        // a replay of more than one batch of 1024
        d = dir("o-batches");
        h = new Host(7).putDistinct(1, 30);
        persist(d, h);
        h.putDistinct(31, 2600);
        // the replay goes in batches of 1024 above id 30: 31 to 1054, 1055 to 2078, 2079 to 2600
        t = open(d, h);
        tier("O16.batches", t, null, 0);
        spot("O16.batches", t, h.records, 1, 30, 31, 1054, 1055, 2078, 2079, 2600);
        calls("O16.batches", h);
        t.checkpoint(d);
        t.close();
        t = open(d, h);
        tier("O16.again", t, null, 0);
        spot("O16.again", t, h.records, 1, 30, 31, 1054, 1055, 2078, 2079, 2600);
        calls("O16.again", h);
        t.close();
    }

    /** a host's records for a rebuild: the snapshot with the writes that arrive while it is read */
    static Iterable<TieredIndex.IdVector> whileReading(List<TieredIndex.IdVector> in, Runnable during) {
        return () -> new Iterator<>() {
            private final Iterator<TieredIndex.IdVector> it = in.iterator();
            private boolean fired;

            public boolean hasNext() {
                if (!fired) {
                    fired = true;
                    during.run();
                }
                return it.hasNext();
            }

            public TieredIndex.IdVector next() {
                return it.next();
            }
        };
    }

    static List<TieredIndex.IdVector> recs(long from, long to, long salt) {
        List<TieredIndex.IdVector> l = new ArrayList<>();
        for (long id = from; id <= to; id++) l.add(rec(id, salt));
        return l;
    }

    static Map<Long, float[]> map(List<TieredIndex.IdVector> l) {
        Map<Long, float[]> m = new TreeMap<>();
        for (TieredIndex.IdVector iv : l) m.put(iv.id(), iv.v());
        return m;
    }

    static TieredIndex.Batch batch(List<TieredIndex.IdVector> adds, Long... deletes) {
        return new TieredIndex.Batch(adds, List.of(deletes));
    }

    static void rebuilds() throws Exception {
        TieredIndex t = new TieredIndex(DIM, Metric.L2, config());
        for (long id = 1; id <= 20; id++) t.add(id, vec(id, 0));
        // the one-argument form: a later duplicate replaces an earlier one; the epoch that the tier had stays
        t.rebuildFrom(recs(1, 20, 0), 3, 20);
        tier("R1.epochSet", t, null, 0);
        List<TieredIndex.IdVector> in = recs(1, 40, 0);
        in.add(rec(3, 5));
        t.rebuildFrom(in);
        Map<Long, float[]> want = map(in);
        tier("R1.plain", t, want, 50);
        // fewer rows than the small limit: the exact tail
        in = recs(1, 5, 0);
        t.rebuildFrom(in);
        tier("R1.small", t, map(in), 50);
        t.rebuildFrom(List.of());
        tier("R1.empty", t, Map.of(), 50);
        // an epoch and a position
        in = recs(1, 40, 0);
        t.rebuildFrom(in, 9, 40);
        tier("R2.epoch", t, map(in), 50);
        final TieredIndex u = t;
        final List<TieredIndex.IdVector> same = in;
        tryRun("R2.noEpoch", () -> u.rebuildFrom(same, NONE, 40));
        tier("R2.afterRefusal", t, map(in), 50);
        t.close();

        // writes that arrive while the rebuild runs, with a position: an add at or below it is the snapshot's own
        t = new TieredIndex(DIM, Metric.L2, config());
        for (long id = 1; id <= 20; id++) t.add(id, vec(id, 0));
        final TieredIndex w = t;
        List<TieredIndex.IdVector> snap = recs(1, 40, 0);
        Map<Long, float[]> expect = map(snap);
        t.rebuildFrom(() -> {
            // a write after the recording started and before the snapshot: the snapshot does not cover it
            w.apply(batch(List.of(rec(41, 0), rec(42, 0))));
            expect.put(41L, vec(41, 0));
            expect.put(42L, vec(42, 0));
            return new TieredIndex.Snapshot(40, whileReading(snap, () -> {
                w.apply(batch(List.of(rec(43, 0), rec(44, 0)), 7L, 41L));
                expect.put(43L, vec(43, 0));
                expect.put(44L, vec(44, 0));
                expect.remove(7L);
                expect.remove(41L);
                // the old state serves reads while the build runs
                Hit[] r = w.search(vec(43, 0), 1, null);
                obs("R3.during.seesNewAdd", r.length == 1 && r[0].id() == 43);
                // a batch that the host committed before its snapshot reaches the tier late: its ids are at or below the position
                w.apply(batch(List.of(rec(38, 3), rec(45, 0)), 43L));
                expect.put(45L, vec(45, 0));
                expect.remove(43L);
                // an update of a snapshot id with the old position (kept: a change of a held id, the add is skipped), and a replace above it
                w.apply(batch(List.of(rec(44, 4)), 40L));
                expect.put(44L, vec(44, 4));
                expect.remove(40L);
            }));
        }, 9);
        tier("R3.writes", t, expect, 50);
        // after the rebuild a write goes to the new state directly
        t.add(60, vec(60, 0));
        t.delete(1);
        expect.put(60L, vec(60, 0));
        expect.remove(1L);
        tier("R3.after", t, expect, 62);
        t.close();

        // a snapshot without a position: every recorded add is applied, whatever its id
        t = new TieredIndex(DIM, Metric.L2, config());
        final TieredIndex x = t;
        List<TieredIndex.IdVector> snap2 = recs(1, 30, 0);
        Map<Long, float[]> expect2 = map(snap2);
        t.rebuildFrom(() -> new TieredIndex.Snapshot(NONE, whileReading(snap2, () -> {
            x.apply(batch(List.of(rec(3, 6), rec(31, 0)), 9L));
            expect2.put(3L, vec(3, 6));
            expect2.put(31L, vec(31, 0));
            expect2.remove(9L);
            // arrival order: a delete, then an add of the same id, and the other way round; and the single-row writes
            x.apply(batch(List.of(), 5L));
            x.apply(batch(List.of(rec(5, 7))));
            expect2.put(5L, vec(5, 7));
            x.add(70, vec(70, 0));
            x.delete(8);
            x.add(71, vec(71, 0));
            x.delete(71);
            expect2.put(70L, vec(70, 0));
            expect2.remove(8L);
        })), 4);
        tier("R4.noPosition", t, expect2, 72);
        t.close();

        // a failure: a record of another dimension. Nothing changes, the recording ends, a write goes to the held state
        t = new TieredIndex(DIM, Metric.L2, config());
        for (long id = 1; id <= 20; id++) t.add(id, vec(id, 0));
        final TieredIndex y = t;
        Map<Long, float[]> before = map(recs(1, 20, 0));
        List<TieredIndex.IdVector> bad = recs(1, 25, 0);
        bad.add(new TieredIndex.IdVector(26, new float[DIM + 1]));
        tryRun("R5.failure", () -> y.rebuildFrom(() -> new TieredIndex.Snapshot(25, whileReading(bad, () -> y.apply(batch(List.of(rec(30, 0)), 2L)))), 11));
        before.put(30L, vec(30, 0));
        before.remove(2L);
        tier("R5.after", t, before, 40);
        t.add(31, vec(31, 0));
        before.put(31L, vec(31, 0));
        tier("R5.write", t, before, 40);
        t.rebuildFrom(recs(1, 12, 0), 12, 12);
        tier("R5.next", t, map(recs(1, 12, 0)), 40);
        t.close();

        // close during the rebuild
        // the epoch of a rebuild is what a checkpoint keeps: the same epoch opens from files, another one is cold
        Path d = dir("r-epoch");
        t = new TieredIndex(DIM, Metric.L2, config());
        t.rebuildFrom(recs(1, 30, 0), 9, 30);
        t.checkpoint(d);
        t.close();
        Host h9 = new Host(9).put(1, 30);
        t = open(d, h9);
        tier("R7.same", t, h9.records, 40);
        calls("R7.same", h9);
        t.close();
        Host h10 = new Host(10).put(1, 30);
        t = open(d, h10);
        tier("R7.other", t, h10.records, 40);
        calls("R7.other", h10);
        t.close();
        // a refused permit: nothing changes, and the recording ends
        Env env = new Env();
        t = new TieredIndex(DIM, Metric.L2, config(), env);
        for (long id = 1; id <= 20; id++) t.add(id, vec(id, 0));
        env.refuse = true;
        final TieredIndex v = t;
        tryRun("R8.rebuild", () -> v.rebuildFrom(recs(1, 40, 0)));
        tryRun("R8.snapshot", () -> v.rebuildFrom(() -> new TieredIndex.Snapshot(40, whileReading(recs(1, 40, 0), () -> v.add(50, vec(50, 0)))), 5));
        Map<Long, float[]> kept = map(recs(1, 20, 0));
        kept.put(50L, vec(50, 0));
        tier("R8.after", t, kept, 60);
        env.refuse = false;
        t.rebuildFrom(recs(1, 40, 0), 5, 40);
        tier("R8.next", t, map(recs(1, 40, 0)), 60);
        t.close();

        t = new TieredIndex(DIM, Metric.L2, config());
        for (long id = 1; id <= 20; id++) t.add(id, vec(id, 0));
        final TieredIndex z = t;
        List<TieredIndex.IdVector> snap3 = recs(1, 30, 0);
        tryRun("R6.close", () -> z.rebuildFrom(() -> new TieredIndex.Snapshot(30, whileReading(snap3, z::close)), 13));
        tryRun("R6.add", () -> z.add(99, vec(99, 0)));
        tryRun("R6.rebuild", () -> z.rebuildFrom(snap3));
        tryRun("R6.rebuildEpoch", () -> z.rebuildFrom(snap3, 14, 30));
        obs("R6.epoch", z.epoch() == NONE ? "none" : z.epoch());
        obs("R6.health", z.health());
    }

    static void tryRun(String key, Runnable r) {
        try {
            r.run();
            obs(key + ".outcome", "ok");
        } catch (RuntimeException e) {
            obs(key + ".outcome", kind(e));
        }
    }

    public static void main(String[] a) throws Exception {
        Path parent = Path.of(a[0]);
        Files.createDirectories(parent);
        base = Files.createTempDirectory(parent, "open-probe-"); // a fresh child: nothing that was there before is touched or deleted
        try {
            opens();
            rebuilds();
        } finally {
            try (Stream<Path> w = Files.walk(base)) {
                for (Path p : w.sorted(Comparator.reverseOrder()).toList()) Files.delete(p);
            }
        }
        System.out.print(OUT);
    }
}
