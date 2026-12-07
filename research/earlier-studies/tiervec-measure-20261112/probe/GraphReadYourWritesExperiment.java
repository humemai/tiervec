package ai.humem.tiervec;

import static org.junit.jupiter.api.Assertions.assertTrue;

import java.lang.invoke.MethodHandles;
import java.lang.invoke.VarHandle;
import java.lang.reflect.Field;
import java.util.ArrayDeque;
import java.util.ArrayList;
import java.util.BitSet;
import java.util.Collections;
import java.util.List;
import java.util.SplittableRandom;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.ConcurrentLinkedQueue;
import java.util.concurrent.atomic.AtomicInteger;
import java.util.concurrent.atomic.AtomicLong;
import java.util.concurrent.locks.LockSupport;
import org.junit.jupiter.api.Tag;
import org.junit.jupiter.api.Test;

/**
 * Experiment, not a test of a contract: the insert-then-search-for-itself probe of GraphConcurrencyTest, run for a fixed number of
 * probes in four modes, to tell an inherent approximate miss from a race. It prints numbers and fails only on an infrastructure error
 * (an exception in a thread, a thread that does not finish), never on a miss.
 *
 * Modes (ryw.modes, comma separated):
 *  1  8 writers + 8 readers as in GraphConcurrencyTest (with the same delete churn), no consolidation
 *  2  as 1, with a consolidation thread (first after ryw.consFirstMs, then ryw.consEveryMs after each one ended)
 *  3  one thread, insert, probe, same delete churn, no consolidation (nothing runs beside the probe)
 *  4  as 3 without deletes (the graph as insert built it)
 *
 * The diagnostics read the private state of the index through reflection and VarHandles; nothing here writes to the index.
 * Properties: ryw.probes (200000), ryw.seed (31), ryw.every (1 = probe after every insert), ryw.maxSeconds (300 per mode), ryw.modes.
 */
@Tag("experiment")
class GraphReadYourWritesExperiment {
    static final int DIM = 128, WRITERS = 8, READERS = 8, EF = 100, K = 10;
    static final int PROBES = Integer.getInteger("ryw.probes", 200_000);
    static final long SEED = Long.getLong("ryw.seed", 31L);
    static final int EVERY = Math.max(1, Integer.getInteger("ryw.every", 1));
    static final int MAX_SECONDS = Integer.getInteger("ryw.maxSeconds", 300);
    static final int MAX_LOGGED = Integer.getInteger("ryw.maxLogged", 40);
    static final int DIAG_CAP = Integer.getInteger("ryw.diagCap", 100);
    static final String MODES = System.getProperty("ryw.modes", "1,2,3,4");
    static final long CONS_FIRST_MS = Long.getLong("ryw.consFirstMs", 2000L), CONS_EVERY_MS = Long.getLong("ryw.consEveryMs", 3000L);

    private static final VarHandle VH_INT = MethodHandles.arrayElementVarHandle(int[].class);
    private static final VarHandle VH_OUTER = MethodHandles.arrayElementVarHandle(int[][][].class);
    private static final VarHandle VH_LAYERS = MethodHandles.arrayElementVarHandle(int[][].class);

    // ------------------------------------------------------------------ read-only view of the index internals

    static final class Peek {
        final GraphIndex idx;
        final Field fChunks, fEntry, fIdMap;

        Peek(GraphIndex idx) throws Exception {
            this.idx = idx;
            fChunks = GraphIndex.class.getDeclaredField("chunks"); fChunks.setAccessible(true);
            fEntry = GraphIndex.class.getDeclaredField("entry"); fEntry.setAccessible(true);
            fIdMap = GraphIndex.class.getDeclaredField("idMap"); fIdMap.setAccessible(true);
        }

        GraphIndex.Chunk[] chunks() {
            try { return (GraphIndex.Chunk[]) fChunks.get(idx); } catch (IllegalAccessException e) { throw new IllegalStateException(e); }
        }
        GraphIndex.Entry entry() {
            try { return (GraphIndex.Entry) fEntry.get(idx); } catch (IllegalAccessException e) { throw new IllegalStateException(e); }
        }
        @SuppressWarnings("unchecked")
        Integer ordinalOf(long id) {
            try { return ((ConcurrentHashMap<Long, Integer>) fIdMap.get(idx)).get(id); } catch (IllegalAccessException e) { throw new IllegalStateException(e); }
        }
        GraphIndex.Chunk chunk(int o) {
            GraphIndex.Chunk[] cs = chunks(); int ci = o >>> GraphIndex.CHUNK_SHIFT;
            return ci < cs.length ? cs[ci] : null;
        }
        int state(int o) {
            GraphIndex.Chunk c = chunk(o);
            return c == null ? -1 : (int) VH_INT.getAcquire(c.state, o & GraphIndex.MASK);
        }
        int[] list0(int o) {
            GraphIndex.Chunk c = chunk(o);
            if (c == null) return GraphIndex.EMPTY;
            int[][] ls = (int[][]) VH_OUTER.getAcquire(c.links, o & GraphIndex.MASK);
            if (ls == null || ls.length == 0) return GraphIndex.EMPTY;
            int[] a = (int[]) VH_LAYERS.getAcquire(ls, 0);
            return a == null ? GraphIndex.EMPTY : a;
        }
        int level(int o) {
            GraphIndex.Chunk c = chunk(o);
            if (c == null) return -1;
            int[][] ls = (int[][]) VH_OUTER.getAcquire(c.links, o & GraphIndex.MASK);
            return ls == null ? -1 : ls.length - 1;
        }
        int indegCounter(int o) {
            GraphIndex.Chunk c = chunk(o);
            return c == null ? -1 : (int) VH_INT.getAcquire(c.indeg, o & GraphIndex.MASK);
        }
        static String stateName(int st) {
            switch (st) {
                case GraphIndex.INIT: return "INIT";
                case GraphIndex.LIVE: return "LIVE";
                case GraphIndex.DELETED: return "DELETED";
                case GraphIndex.REMOVED: return "REMOVED";
                case GraphIndex.FREE: return "FREE";
                default: return "?" + st;
            }
        }

        /** layer-0 breadth-first walk from the entry point with the traversal rule of the beam search (INIT and removed nodes are not entered) */
        int[] bfs(int target) {
            GraphIndex.Entry e = entry();
            if (e == null) return new int[] {0, 0};
            BitSet seen = new BitSet(); ArrayDeque<Integer> q = new ArrayDeque<>();
            seen.set(e.node()); q.add(e.node());
            boolean reached = e.node() == target; int visited = 0;
            while (!q.isEmpty()) {
                int u = q.poll(); visited++;
                for (int x : list0(u)) {
                    if (seen.get(x)) continue;
                    seen.set(x);
                    int sx = state(x);
                    if (sx == GraphIndex.INIT || sx >= GraphIndex.REMOVED) continue;
                    if (x == target) reached = true;
                    q.add(x);
                }
            }
            return new int[] {reached ? 1 : 0, visited};
        }
    }

    // ------------------------------------------------------------------ one mode

    static final class Run {
        final String name; final GraphIndex idx; final GraphT.Gen gen; final Peek peek;
        final AtomicLong probes = new AtomicLong(), misses = new AtomicLong(), inserts = new AtomicLong(), diagnosed = new AtomicLong(),
                retryFound = new AtomicLong(), largeFound = new AtomicLong(), unreachable = new AtomicLong(), noLiveInEdge = new AtomicLong(),
                overlapProbes = new AtomicLong(), overlapMisses = new AtomicLong(), recycledMisses = new AtomicLong();
        final AtomicInteger consStarted = new AtomicInteger(), consFinished = new AtomicInteger();
        volatile boolean consRunning, writersDone, stop;
        volatile long lastConsEndNanos;
        final ConcurrentLinkedQueue<Throwable> errors = new ConcurrentLinkedQueue<>();
        final ConcurrentLinkedQueue<Long> missedIds = new ConcurrentLinkedQueue<>();
        final List<String> consLog = Collections.synchronizedList(new ArrayList<>());
        long start, deadline;

        Run(String name) throws Exception {
            this.name = name;
            this.gen = new GraphT.Gen(DIM, SEED, 60, 0.4f);
            this.idx = new GraphIndex(DIM, Metric.COSINE, new GraphIndex.Params(16, 200, 100, 1.0f, false, SEED == 31L ? 42L : SEED + 42L));
            this.peek = new Peek(idx);
        }
    }

    static boolean has(Hit[] h, long id) {
        for (Hit x : h) if (x.id() == id) return true;
        return false;
    }

    static String jdk() { return System.getProperty("java.version"); }

    /** add id, and (when probe is set) search for the same vector with the arguments of GraphConcurrencyTest and require the id in the answer */
    static void addAndProbe(Run r, long id, boolean probe) {
        float[] v = r.gen.vec(id);
        int started0 = r.consStarted.get(); boolean running0 = r.consRunning; int ords0 = r.idx.ordinalsAllocated();
        r.idx.add(id, v); r.inserts.incrementAndGet();
        if (!probe) return;
        long pn = r.probes.incrementAndGet();
        Hit[] h = r.idx.search(v, K, null, EF);
        int started1 = r.consStarted.get(), finished1 = r.consFinished.get(); boolean running1 = r.consRunning;
        boolean overlap = running0 || running1 || started0 != started1;
        if (overlap) r.overlapProbes.incrementAndGet();
        if (has(h, id)) return;
        long mn = r.misses.incrementAndGet();
        if (overlap) r.overlapMisses.incrementAndGet();
        r.missedIds.add(id);
        if (r.diagnosed.get() >= DIAG_CAP) return;
        r.diagnosed.incrementAndGet();
        // the first things after the miss: the same search again, the same search with ten times the ef
        boolean retry = has(r.idx.search(v, K, null, EF), id);
        boolean large = has(r.idx.search(v, K, null, EF * 10), id);
        if (retry) r.retryFound.incrementAndGet();
        if (large) r.largeFound.incrementAndGet();
        Integer oi = r.peek.ordinalOf(id);
        StringBuilder sb = new StringBuilder();
        sb.append(String.format("RYW MISS mode=%s jdk=%s seed=%d probe=%d (miss %d) id=%d", r.name, jdk(), SEED, pn, mn, id));
        if (oi == null) {
            sb.append(" ord=none");
        } else {
            int o = oi, hi = r.idx.ordinalsAllocated();
            boolean recycled = o < ords0 - 32;
            if (recycled) r.recycledMisses.incrementAndGet();
            int st = r.peek.state(o); int[] out = r.peek.list0(o);
            int fromLive = 0, fromDeleted = 0, fromOther = 0; StringBuilder srcs = new StringBuilder();
            for (int u = 0; u < hi; u++) {
                if (u == o) continue;
                boolean in = false; for (int x : r.peek.list0(u)) if (x == o) { in = true; break; }
                if (!in) continue;
                int su = r.peek.state(u);
                if (su == GraphIndex.LIVE) fromLive++; else if (su == GraphIndex.DELETED) fromDeleted++; else fromOther++;
                if (srcs.length() < 120) srcs.append(' ').append(u).append(':').append(Peek.stateName(su));
            }
            int[] b = r.peek.bfs(o);
            if (b[0] == 0) r.unreachable.incrementAndGet();
            if (fromLive + fromDeleted == 0) r.noLiveInEdge.incrementAndGet();
            GraphIndex.Entry e = r.peek.entry();
            sb.append(String.format(" ord=%d recycledLikely=%b size=%d ordsAllocated=%d level=%d state=%s indegCounter=%d outdeg=%d",
                    o, recycled, r.idx.size(), hi, r.peek.level(o), Peek.stateName(st), r.peek.indegCounter(o), out.length));
            sb.append(String.format(" inEdgesFromLive=%d fromDeleted=%d fromOther=%d bfsReached=%b bfsVisited=%d entry=%d entryLevel=%d",
                    fromLive, fromDeleted, fromOther, b[0] == 1, b[1], e == null ? -1 : e.node(), e == null ? -1 : e.level()));
            sb.append(" inSources[").append(srcs.toString().trim()).append(']');
        }
        sb.append(String.format(" retrySameEfFound=%b largeEfFound=%b top1=%s tenth=%s", retry, large,
                h.length == 0 ? "none" : h[0].id() + "@" + h[0].score(), h.length == 0 ? "none" : "" + h[h.length - 1].score()));
        long sinceCons = r.lastConsEndNanos == 0 ? -1 : (System.nanoTime() - r.lastConsEndNanos) / 1_000_000L;
        sb.append(String.format(" cons[atAddStart started=%d running=%b; atProbeEnd started=%d finished=%d running=%b] overlapsConsolidation=%b msSinceLastConsEnd=%d",
                started0, running0, started1, finished1, running1, overlap, sinceCons));
        if (mn <= MAX_LOGGED) System.out.println(sb);
    }

    static void churn(Run r, long base, int seq) {
        if (seq % 5 == 0 && seq > 400) { // as GraphConcurrencyTest: delete an id older than the last 300
            long victim = base + (seq - 300 - (seq / 5) % 50);
            r.idx.delete(victim);
        }
    }

    static void runConcurrent(Run r, boolean consolidate, boolean churn) throws Exception {
        int perWriter = (PROBES * EVERY + WRITERS - 1) / WRITERS;
        List<Thread> writers = new ArrayList<>(), others = new ArrayList<>();
        r.start = System.nanoTime(); r.deadline = r.start + MAX_SECONDS * 1_000_000_000L;
        for (int w = 0; w < WRITERS; w++) {
            final long base = (long) w * 1_000_000L;
            writers.add(new Thread(() -> {
                try {
                    int seq = 0;
                    while (!r.stop && System.nanoTime() < r.deadline && seq < perWriter) {
                        addAndProbe(r, base + seq, (seq + 1) % EVERY == 0);
                        seq++;
                        if (churn) churn(r, base, seq);
                    }
                } catch (Throwable e) { r.errors.add(e); }
            }, "writer-" + w));
        }
        for (int i = 0; i < READERS; i++) {
            final int ri = i;
            others.add(new Thread(() -> {
                try {
                    SplittableRandom rnd = new SplittableRandom(1000 + ri + SEED);
                    long n = 0;
                    while (!r.writersDone && !r.stop) {
                        n++;
                        float[] q = r.gen.vec(5_000_000L + rnd.nextInt(100000));
                        if (n % 10 == 0) r.idx.search(q, K, id -> id % 7 == 0, EF); else r.idx.search(q, K, null, EF);
                    }
                } catch (Throwable e) { r.errors.add(e); }
            }, "reader-" + i));
        }
        if (consolidate) {
            others.add(new Thread(() -> {
                try {
                    long next = r.start + CONS_FIRST_MS * 1_000_000L;
                    while (!r.writersDone && !r.stop) {
                        while (System.nanoTime() < next && !r.writersDone && !r.stop) LockSupport.parkNanos(10_000_000L);
                        if (r.writersDone || r.stop) break;
                        r.consStarted.incrementAndGet(); r.consRunning = true; long a = System.nanoTime();
                        int rec = r.idx.consolidate();
                        r.consRunning = false; r.lastConsEndNanos = System.nanoTime(); r.consFinished.incrementAndGet();
                        r.consLog.add(String.format("t=%.1fs recycled=%d took=%.0f ms tombstonesLeft=%d size=%d", (a - r.start) / 1e9, rec,
                                (r.lastConsEndNanos - a) / 1e6, r.idx.tombstoneCount(), r.idx.size()));
                        next = System.nanoTime() + CONS_EVERY_MS * 1_000_000L;
                    }
                } catch (Throwable e) { r.errors.add(e); }
            }, "consolidator"));
        }
        for (Thread t : others) t.start();
        for (Thread t : writers) t.start();
        for (Thread t : writers) t.join((MAX_SECONDS + 120) * 1000L);
        r.writersDone = true;
        for (Thread t : others) t.join(120_000L);
        r.stop = true;
        for (Thread t : writers) if (t.isAlive()) r.errors.add(new IllegalStateException("thread did not finish: " + t.getName()));
        for (Thread t : others) if (t.isAlive()) r.errors.add(new IllegalStateException("thread did not finish: " + t.getName()));
    }

    static void runSingle(Run r, boolean churn) {
        r.start = System.nanoTime(); r.deadline = r.start + MAX_SECONDS * 1_000_000_000L;
        int total = PROBES * EVERY;
        try {
            int seq = 0;
            while (System.nanoTime() < r.deadline && seq < total) {
                addAndProbe(r, seq, (seq + 1) % EVERY == 0);
                seq++;
                if (churn) churn(r, 0L, seq);
            }
        } catch (Throwable e) { r.errors.add(e); }
        r.writersDone = true;
    }

    static String modeName(int m) {
        switch (m) {
            case 1: return "1-concurrent-no-consolidation";
            case 2: return "2-concurrent-with-consolidation";
            case 3: return "3-single-thread-churn";
            default: return "4-single-thread-no-churn";
        }
    }

    static void runMode(int m) throws Exception {
        Run r = new Run(modeName(m));
        System.out.println("RYW START mode=" + r.name + " jdk=" + jdk() + " seed=" + SEED + " probesTarget=" + PROBES + " every=" + EVERY + " cpus="
                + Runtime.getRuntime().availableProcessors());
        if (m == 1) runConcurrent(r, false, true);
        else if (m == 2) runConcurrent(r, true, true);
        else runSingle(r, m == 3);
        double elapsed = (System.nanoTime() - r.start) / 1e9;
        for (String c : r.consLog) System.out.println("RYW   consolidate " + c);
        for (Throwable e : r.errors) { System.out.println("RYW   ERROR " + e); e.printStackTrace(System.out); }
        // quiescent re-check of every missed id (a persistent miss is an orphan, a transient one is not)
        int quiet = 0, quietStill = 0;
        for (long id : r.missedIds) { quiet++; if (!has(r.idx.search(r.gen.vec(id), K, null, EF), id)) quietStill++; }
        int afterCons = -1;
        if (m == 2 && quietStill > 0) {
            r.idx.consolidate();
            afterCons = 0;
            for (long id : r.missedIds) if (!has(r.idx.search(r.gen.vec(id), K, null, EF), id)) afterCons++;
        }
        long pr = r.probes.get(), ms = r.misses.get();
        System.out.println(String.format("RYW SUMMARY mode=%s jdk=%s seed=%d probes=%d misses=%d rate=%.2e inserts=%d size=%d tombstones=%d ordinals=%d elapsed=%.1fs",
                r.name, jdk(), SEED, pr, ms, pr == 0 ? 0.0 : (double) ms / pr, r.inserts.get(), r.idx.size(), r.idx.tombstoneCount(), r.idx.ordinalsAllocated(), elapsed));
        System.out.println(String.format("RYW SUMMARY2 mode=%s jdk=%s seed=%d diagnosed=%d foundByRetrySameEf=%d foundByLargeEf=%d bfsUnreachable=%d noLiveOrDeletedInEdge=%d recycledOrdinalLikely=%d"
                        + " stillMissingQuiescent=%d/%d stillMissingAfterExtraConsolidate=%d consolidations=%d probesOverlappingConsolidation=%d missesOverlappingConsolidation=%d",
                r.name, jdk(), SEED, r.diagnosed.get(), r.retryFound.get(), r.largeFound.get(), r.unreachable.get(), r.noLiveInEdge.get(), r.recycledMisses.get(),
                quietStill, quiet, afterCons, r.consFinished.get(), r.overlapProbes.get(), r.overlapMisses.get()));
        assertTrue(r.errors.isEmpty(), "mode " + r.name + ": " + r.errors.size() + " infrastructure errors, see the ERROR lines");
    }

    @Test
    void readYourWrites() throws Exception {
        Checks.embedded();
        AssertionError first = null;
        for (String tok : MODES.split(",")) {
            int m = Integer.parseInt(tok.trim());
            try { runMode(m); } catch (AssertionError e) { if (first == null) first = e; }
            System.gc();
        }
        if (first != null) throw first;
    }
}
