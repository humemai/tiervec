package ai.humem.tiervec;

import java.io.IOException;
import java.io.PrintWriter;
import java.io.StringWriter;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.LinkedHashSet;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.SplittableRandom;
import java.util.TreeMap;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.ScheduledExecutorService;
import java.util.concurrent.ThreadFactory;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicLong;
import java.util.concurrent.atomic.AtomicLongArray;
import java.util.concurrent.locks.LockSupport;
import java.util.concurrent.locks.ReentrantLock;

/**
 * The child JVM of the crash stress test ({@link TierStress}): one life of an index. It opens the directory that the kill of the life before
 * left, compares what it finds with what the parent says it must find, and then runs until it is killed: {@value TierStressModel#WRITERS}
 * writer threads (add, replace, delete, apply), {@value #READERS} reader threads (searches with and without filters, each hit checked
 * against the versions that were live while it ran), one thread that checkpoints, and one that calls sealNow, mergeNow and, in HOST mode,
 * rebuildFrom, beside the seals and merges that the index starts itself. A writer journals a call before it makes it and after it returned.
 *
 * <p>A line that starts with {@code VIOLATION} reports something that must not happen, and the child halts. It is not a test.
 *
 * <p>Arguments: index directory, directory of this life (base state in, journals out), mode, seed, life, whether the publish steps of a
 * checkpoint are announced and slowed down.
 */
public final class TierStressChild {

    static final int READERS = 3;
    /** in HOST mode: above this many live records the host only deletes and replaces */
    private static final int HOST_ROWS = 900;
    /** a child that nobody kills stops by itself */
    private static final long LIFE_NANOS = 90_000_000_000L;
    /** a thread that finishes nothing for this long is stuck (an add may wait 10 s for room in the tail) */
    private static final long STALL_NANOS = 40_000_000_000L;

    private final Path dir, work;
    private final TierStressModel.Mode mode;
    private final long seed;
    private final int life;
    private final boolean steps;
    private final TierStressModel.Shape shape;
    private final AtomicLong clock = new AtomicLong();
    private final ConcurrentHashMap<Long, TierStressModel.Version> history = new ConcurrentHashMap<>();
    private final AtomicLongArray progress = new AtomicLongArray(TierStressModel.WRITERS + READERS + 2);
    private final AtomicLong writes = new AtomicLong(),
        searches = new AtomicLong(),
        counted = new AtomicLong(),
        rebuilds = new AtomicLong();
    private TieredIndex index;

    // the host of HOST mode, all under hostLock
    private final ReentrantLock hostLock = new ReentrantLock();
    private final TreeMap<Long, Long> records = new TreeMap<>();
    private final List<Long> liveIds = new ArrayList<>();
    private volatile long nextId;
    private long hostSerial;
    private TierStressModel.Journal hostJournal;

    private TierStressChild(String[] args) {
        dir = Path.of(args[0]);
        work = Path.of(args[1]);
        mode = TierStressModel.Mode.valueOf(args[2]);
        seed = Long.parseLong(args[3]);
        life = Integer.parseInt(args[4]);
        steps = Boolean.parseBoolean(args[5]);
        shape = TierStressModel.shape(seed);
    }

    public static void main(String[] args) {
        try {
            new TierStressChild(args).run();
        } catch (Throwable t) {
            violation("the child failed: " + trace(t));
        }
    }

    /** a line that the parent can read as soon as this returns */
    private static synchronized void say(String line) {
        System.out.println(line);
        System.out.flush();
    }

    private static void violation(String what) {
        say("VIOLATION in thread " + Thread.currentThread().getName() + ": " + what);
        Runtime.getRuntime().halt(3);
    }

    private static String trace(Throwable t) {
        StringWriter s = new StringWriter();
        t.printStackTrace(new PrintWriter(s));
        return s.toString();
    }

    private float[] vector(long id, long ver) {
        return TierStressModel.vector(seed, id, ver, shape.dim());
    }

    private void run() throws Exception {
        final long start = System.nanoTime();
        TierStressModel.Base base = TierStressModel.Base.read(work.resolve("base.txt"));
        TieredIndex.Config cfg = TierStressModel.config(seed, life);
        // some lives run on a host environment: the seals and merges are tasks of the host's threads
        boolean hosted = Math.floorMod(TierStressModel.mix(seed, life, 6), 4L) == 0;
        HostEnv env = hosted ? hostEnv() : HostEnv.standalone();
        say("config " + cfg + (hosted ? " hosted" : ""));
        say("opening");
        index = open(base, cfg, env);
        index.filterScanBelow(TierStressModel.filterScanBelow(seed, life));
        TreeMap<Long, Long> found = TierStressModel.dump(
            index,
            seed,
            id -> base.state().containsKey(id) ? List.of(base.state().get(id)) : List.of(),
            "after the open"
        );
        String differs = TierStressModel.difference(base.state(), found);
        if (differs != null) violation("the opened index is not what the kill left: " + differs);
        for (Map.Entry<Long, Long> e : base.state().entrySet()) {
            TierStressModel.Version v = new TierStressModel.Version(e.getValue(), -2, null);
            v.writeEnd = -1;
            history.put(e.getKey(), v);
        }
        records.putAll(base.state());
        liveIds.addAll(base.state().keySet());
        nextId = base.maxId() + 1;
        if (mode == TierStressModel.Mode.HOST) hostJournal = new TierStressModel.Journal(work.resolve("host.log"));
        say("ready");

        List<Thread> threads = new ArrayList<>();
        for (int w = 0; w < TierStressModel.WRITERS; w++) {
            final int writer = w;
            threads.add(thread("writer-" + w, () -> write(writer)));
        }
        for (int i = 0; i < READERS; i++) {
            final int reader = i;
            threads.add(thread("reader-" + i, () -> read(reader)));
        }
        threads.add(thread("checkpoint", this::checkpoints));
        threads.add(thread("maintenance", this::maintain));
        long now = System.nanoTime();
        for (int i = 0; i < progress.length(); i++) progress.set(i, now);
        for (Thread t : threads) t.start();
        long reported = 0;
        while (System.nanoTime() - start < LIFE_NANOS) {
            Thread.sleep(50);
            now = System.nanoTime();
            for (int i = 0; i < threads.size(); i++) {
                if (now - progress.get(i) > STALL_NANOS) {
                    StringBuilder all = new StringBuilder();
                    Thread.getAllStackTraces().forEach((t, stack) -> {
                        all.append('\n').append(t.getName()).append(' ').append(t.getState());
                        for (StackTraceElement f : stack) all.append("\n    at ").append(f);
                    });
                    violation(threads.get(i).getName() + " has finished nothing for " + STALL_NANOS / 1_000_000_000L + " s" + all);
                }
            }
            if (now - reported > 100_000_000L) {
                reported = now;
                say("stats " + writes.get() + " " + searches.get() + " " + counted.get() + " " + rebuilds.get());
            }
        }
        say("nobody killed me");
        Runtime.getRuntime().halt(4);
    }

    private interface Body {
        void run() throws Exception;
    }

    private static Thread thread(String name, Body body) {
        Thread t = new Thread(() -> {
            try {
                body.run();
            } catch (Throwable e) {
                violation(trace(e));
            }
        }, name);
        t.setDaemon(true);
        return t;
    }

    private static HostEnv hostEnv() {
        ThreadFactory daemon = r -> {
            Thread t = new Thread(r, "host");
            t.setDaemon(true);
            return t;
        };
        ExecutorService pool = Executors.newFixedThreadPool(2, daemon);
        ScheduledExecutorService timer = Executors.newSingleThreadScheduledExecutor(daemon);
        return new HostEnv() {
            @Override
            public ExecutorService executor() {
                return pool;
            }

            @Override
            public Permit acquireBuild(BuildKind kind, long estimatedPeakBytes) {
                return () -> {};
            }

            @Override
            public boolean schedule(Runnable task, long delayNanos) {
                timer.schedule(task, delayNanos, TimeUnit.NANOSECONDS);
                return true;
            }
        };
    }

    /** recovery without a manual step: one call of open, whatever the kill left */
    private TieredIndex open(TierStressModel.Base base, TieredIndex.Config cfg, HostEnv env) throws Exception {
        boolean persisted = Files.isDirectory(dir) && Manifest.hasManifest(dir);
        long t0 = System.nanoTime();
        while (true) {
            try {
                if (mode == TierStressModel.Mode.HOST) {
                    TieredIndex t = TieredIndex.open(dir, shape.dim(), shape.metric(), cfg, new TierStressModel.Records(seed, base), env);
                    if (persisted && t.openFallbackCause() != null) violation("the open threw the files away: " + trace(t.openFallbackCause()));
                    return t;
                }
                if (persisted) return TieredIndex.open(dir, cfg, env);
                if (!base.state().isEmpty()) violation("the directory has no manifest any more, and it held " + base.state().size() + " rows");
                return new TieredIndex(shape.dim(), shape.metric(), cfg, env);
            } catch (DirectoryLockedException e) {
                // Windows releases the lock of a killed process at some point after the process has ended
                if (!System.getProperty("os.name").startsWith("Windows") || System.nanoTime() - t0 > 30_000_000_000L) throw e;
                Thread.sleep(5);
            }
        }
    }

    // ---- writers ----

    /** one journaled call: the versions that the readers look at, the call itself, and the two journal lines around it */
    private void call(TierStressModel.Op op, TierStressModel.Journal journal) throws IOException {
        long start = clock.getAndIncrement();
        journal.begin(start, op);
        List<TierStressModel.Version> written = new ArrayList<>(),
            removed = new ArrayList<>();
        boolean deletesALiveId = false;
        for (int i = 0; i < op.addIds().length; i++) {
            long id = op.addIds()[i];
            TierStressModel.Version before = history.get(id);
            if (before != null && before.goneStart == TierStressModel.OPEN) {
                before.goneStart = start;
                removed.add(before);
            }
            TierStressModel.Version v = new TierStressModel.Version(op.addVers()[i], start, before);
            history.put(id, v);
            written.add(v);
        }
        for (long id : op.deletes()) {
            TierStressModel.Version v = history.get(id);
            if (v != null && v.goneStart == TierStressModel.OPEN) {
                v.goneStart = start;
                removed.add(v);
                deletesALiveId = true;
            }
        }
        if (op.kind() == 'a') {
            index.add(op.addIds()[0], vector(op.addIds()[0], op.addVers()[0]));
        } else if (op.kind() == 'd') {
            boolean was = index.delete(op.deletes()[0]);
            if (was != deletesALiveId) violation(
                "delete(" + op.deletes()[0] + ") returned " + was + TierStressModel.Version.history(history.get(op.deletes()[0]))
            );
        } else {
            List<TieredIndex.IdVector> adds = new ArrayList<>();
            for (int i = 0; i < op.addIds().length; i++) adds.add(new TieredIndex.IdVector(op.addIds()[i], vector(op.addIds()[i], op.addVers()[i])));
            List<Long> deletes = new ArrayList<>();
            for (long id : op.deletes()) deletes.add(id);
            index.apply(new TieredIndex.Batch(adds, deletes));
        }
        long end = clock.getAndIncrement();
        for (TierStressModel.Version v : written) v.writeEnd = end;
        for (TierStressModel.Version v : removed) v.goneEnd = end;
        journal.end(end);
        writes.incrementAndGet();
    }

    /** the writer of an id sees its own call at once (only that thread writes the id while it looks) */
    private void readBack(TierStressModel.Op op, SplittableRandom r) {
        if (op.deletes().length > 0) {
            long id = op.deletes()[r.nextInt(op.deletes().length)];
            Hit[] h = index.search(vector(id, r.nextLong()), 3, x -> x == id);
            if (h.length != 0) violation("id " + id + " is returned after its delete returned" + TierStressModel.Version.history(history.get(id)));
        }
        if (op.addIds().length > 0) {
            int i = r.nextInt(op.addIds().length);
            long id = op.addIds()[i];
            for (long d : op.deletes()) if (d == id) return;
            float[] v = vector(id, op.addVers()[i]);
            Hit[] h = index.search(v, 3, x -> x == id);
            if (h.length != 1 || h[0].id() != id || !TierStressModel.scores(shape.metric(), v, v, h[0].score())) {
                violation(
                    "after " +
                        op +
                        " returned, a search for id " +
                        id +
                        " gives " +
                        java.util.Arrays.toString(h) +
                        TierStressModel.Version.history(history.get(id))
                );
            }
        }
    }

    private void write(int w) throws IOException {
        SplittableRandom r = new SplittableRandom(TierStressModel.mix(seed, life, 20 + w));
        TierStressModel.Journal journal = mode == TierStressModel.Mode.TIER ? new TierStressModel.Journal(work.resolve("writer-" + w + ".log")) : null;
        long serial = (life + 1) * 1_000_000_000_000L + w * 10_000_000_000L;
        while (true) {
            if (mode == TierStressModel.Mode.TIER) {
                TierStressModel.Op op = tierOp(r, w, serial);
                serial += op.addIds().length;
                if (op.kind() == 'b') index.awaitCapacity(System.nanoTime() + 1_000_000_000L);
                call(op, journal);
                if (r.nextInt(40) == 0) readBack(op, r);
            } else {
                // a host serializes the calls of apply: it mints the ids and journals the batch in the order in which it applies them
                index.awaitCapacity(System.nanoTime() + 200_000_000L);
                hostLock.lock();
                try {
                    TierStressModel.Op op = hostOp(r);
                    op.applyTo(records);
                    call(op, hostJournal);
                    if (r.nextInt(40) == 0) readBack(op, r);
                } finally {
                    hostLock.unlock();
                }
            }
            progress.set(w, System.nanoTime());
            if (r.nextInt(16) == 0) LockSupport.parkNanos(r.nextInt(2_000_000));
        }
    }

    /** a call of writer w on its own ids: add or replace, delete (of a live id or not), or a batch of both */
    private TierStressModel.Op tierOp(SplittableRandom r, int w, long serial) {
        long first = w * TierStressModel.ID_STRIDE;
        int kind = r.nextInt(10);
        if (kind < 5) return TierStressModel.Op.add(first + r.nextInt(TierStressModel.IDS_PER_WRITER), serial);
        if (kind < 7) return TierStressModel.Op.delete(first + r.nextInt(TierStressModel.IDS_PER_WRITER));
        Set<Long> adds = new LinkedHashSet<>(),
            deletes = new LinkedHashSet<>();
        for (int i = 1 + r.nextInt(8); i > 0; i--) adds.add(first + r.nextInt(TierStressModel.IDS_PER_WRITER));
        for (int i = r.nextInt(5); i > 0; i--) deletes.add(first + r.nextInt(TierStressModel.IDS_PER_WRITER));
        long[] ids = adds.stream().mapToLong(Long::longValue).toArray();
        long[] vers = new long[ids.length];
        for (int i = 0; i < ids.length; i++) vers[i] = serial + i;
        return new TierStressModel.Op('b', ids, vers, deletes.stream().mapToLong(Long::longValue).toArray());
    }

    /** under hostLock: a transaction of new records, or one that deletes records and replaces some of them under new ids */
    private TierStressModel.Op hostOp(SplittableRandom r) {
        boolean onlyAdds = r.nextInt(10) < 8 && liveIds.size() < HOST_ROWS;
        List<Long> deletes = new ArrayList<>();
        if (!onlyAdds) {
            for (int i = liveIds.size() < HOST_ROWS ? 1 + r.nextInt(3) : 6; i > 0 && !liveIds.isEmpty(); i--) {
                int at = r.nextInt(liveIds.size());
                deletes.add(liveIds.get(at));
                liveIds.set(at, liveIds.get(liveIds.size() - 1));
                liveIds.remove(liveIds.size() - 1);
            }
        }
        int adds = onlyAdds ? 1 + r.nextInt(5) : liveIds.size() < HOST_ROWS ? r.nextInt(3) : 0;
        if (adds == 0 && deletes.size() == 1) return TierStressModel.Op.delete(deletes.get(0));
        long[] ids = new long[adds],
            vers = new long[adds];
        for (int i = 0; i < adds; i++) {
            ids[i] = nextId;
            nextId = ids[i] + 1; // under hostLock; volatile so that the readers can pick ids
            vers[i] = (life + 1) * 1_000_000_000_000L + hostSerial++;
            liveIds.add(ids[i]);
        }
        return new TierStressModel.Op('b', ids, vers, deletes.stream().mapToLong(Long::longValue).toArray());
    }

    // ---- readers ----

    private Long someId(SplittableRandom r) {
        if (mode == TierStressModel.Mode.TIER) return (
            r.nextInt(TierStressModel.WRITERS) * TierStressModel.ID_STRIDE + r.nextInt(TierStressModel.IDS_PER_WRITER)
        );
        long max = nextId;
        // half of the picks are among the newest ids, where the writes are
        return max <= 1 ? 1L : r.nextBoolean() ? 1 + r.nextLong(max) : Math.max(1, max - r.nextInt(200));
    }

    private float[] someVector(SplittableRandom r) {
        long id = someId(r);
        TierStressModel.Version v = history.get(id);
        if (v == null) return null;
        while (v.before != null && r.nextInt(3) == 0) v = v.before;
        return vector(id, v.ver);
    }

    private void read(int reader) {
        SplittableRandom r = new SplittableRandom(TierStressModel.mix(seed, life, 40 + reader));
        while (true) {
            TierStressModel.Query q = TierStressModel.query(r, shape, () -> someId(r), () -> someVector(r));
            long s0 = clock.getAndIncrement();
            Hit[] hits = q.run(index);
            long s1 = clock.getAndIncrement();
            String bad = q.badShape(hits);
            if (bad != null) violation("search (" + q.what() + "): " + bad);
            for (Hit h : hits) {
                TierStressModel.Version newest = history.get(h.id());
                if (newest == null || !TierStressModel.Version.explains(newest, shape.metric(), q.q(), ver -> vector(h.id(), ver), h.score(), s0, s1)) {
                    violation(
                        "search (" +
                            q.what() +
                            ") from stamp " +
                            s0 +
                            " to " +
                            s1 +
                            " returned id " +
                            h.id() +
                            " with score " +
                            h.score() +
                            ", which no version of the id that was live then has" +
                            TierStressModel.Version.history(newest)
                    );
                }
            }
            // fewer than k hits only when fewer than k rows qualify: every row that was there for the whole search counts
            if (q.freshness() == TieredIndex.Freshness.FRESH && hits.length < q.k() && r.nextInt(2) == 0) {
                int there = 0;
                List<Long> some = new ArrayList<>();
                for (Map.Entry<Long, TierStressModel.Version> e : history.entrySet()) {
                    if ((q.allow() == null || q.allow().test(e.getKey())) && TierStressModel.Version.thereThroughout(e.getValue(), s0, s1)) {
                        there++;
                        if (some.size() < 10) some.add(e.getKey());
                    }
                }
                counted.incrementAndGet();
                if (hits.length < Math.min(q.k(), there)) {
                    violation(
                        "search (" +
                            q.what() +
                            ") from stamp " +
                            s0 +
                            " to " +
                            s1 +
                            " returned " +
                            hits.length +
                            " hits while " +
                            there +
                            " rows that pass the filter were there throughout, for example " +
                            some +
                            ", hits " +
                            java.util.Arrays.toString(hits)
                    );
                }
            }
            searches.incrementAndGet();
            progress.set(TierStressModel.WRITERS + reader, System.nanoTime());
        }
    }

    // ---- checkpoints and maintenance ----

    private void checkpoints() throws Exception {
        SplittableRandom r = new SplittableRandom(TierStressModel.mix(seed, life, 60));
        try (TierStressModel.Journal journal = new TierStressModel.Journal(work.resolve("checkpoints.log"))) {
            for (int k = 1; ; k++) {
                Thread.sleep(r.nextInt(60));
                say("ckpt " + k);
                long start = clock.getAndIncrement();
                journal.begin(start, null);
                if (steps) {
                    index.checkpoint(dir, step -> {
                        say("step " + step);
                        LockSupport.parkNanos(r.nextInt(3_000_000));
                    });
                } else {
                    index.checkpoint(dir);
                }
                journal.end(clock.getAndIncrement());
                say("ckpt-done " + k);
                progress.set(TierStressModel.WRITERS + READERS, System.nanoTime());
            }
        }
    }

    private void maintain() throws Exception {
        SplittableRandom r = new SplittableRandom(TierStressModel.mix(seed, life, 61));
        while (true) {
            Thread.sleep(1 + r.nextInt(40));
            int what = r.nextInt(12);
            if (what < 4) {
                index.sealNow();
            } else if (what < 6) {
                index.mergeNow();
            } else if (what == 6 && mode == TierStressModel.Mode.HOST) {
                // the rebuild takes the lock of the host inside the library's work lock, so no thread may call into a checkpoint with that
                // lock held; the snapshot is taken under it
                index.rebuildFrom(() -> {
                    hostLock.lock();
                    try {
                        return new TieredIndex.Snapshot(
                            nextId - 1,
                            new TierStressModel.Records(seed, new TierStressModel.Base(0, new TreeMap<>(records))).allLive()
                        );
                    } finally {
                        hostLock.unlock();
                    }
                }, TierStressModel.EPOCH);
                rebuilds.incrementAndGet();
            }
            if (index.lastError() != null) violation("a seal or a merge failed: " + trace(index.lastError()));
            if (index.health() != TieredIndex.Health.OK) violation("health " + index.health());
            progress.set(TierStressModel.WRITERS + READERS + 1, System.nanoTime());
        }
    }
}
