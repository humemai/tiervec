package ai.humem.tiervec;

import static org.junit.jupiter.api.Assertions.fail;

import java.io.IOException;
import java.nio.ByteBuffer;
import java.nio.channels.FileChannel;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.StandardOpenOption;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.HashMap;
import java.util.HashSet;
import java.util.LinkedHashSet;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.SplittableRandom;
import java.util.TreeMap;
import java.util.function.LongFunction;
import java.util.function.LongPredicate;
import java.util.function.Supplier;

/**
 * The exact model of the crash stress test (issue #60), shared by the parent ({@link TierStress}) and the child JVM
 * ({@link TierStressChild}): the settings of a run, the journals that the child writes before and after every call, the state of an index
 * as id to version, and the checks that compare an index with it.
 *
 * <p>A vector is a function of (seed, id, version), so a state is a map from id to version, and the score of a hit says which version the
 * index holds. Every call takes a stamp from one counter before it starts and after it returns, so the journals order the calls of all
 * threads as far as they were ordered.
 */
final class TierStressModel {
    private TierStressModel() {}

    /**
     * Who holds the truth after a crash. {@code TIER}: only the files. The writers call add, delete and apply without a lock of their own,
     * and after a kill {@code open(dir, config)} must give the state of one moment of the run. {@code HOST}: a host with records, which
     * journals a batch and then applies it, and after a kill {@code open} with a {@link RecordSource} must give exactly the host's records.
     */
    enum Mode {
        TIER,
        HOST
    }

    static final long EPOCH = 41;
    /** the end of a call that the journal has no end for */
    static final long OPEN = Long.MAX_VALUE;

    static final int WRITERS = 4;
    static final int IDS_PER_WRITER = 300;
    /** in TIER mode writer w owns the ids {@code w * ID_STRIDE + 0 .. IDS_PER_WRITER - 1}, so the calls on one id are in the order of one thread */
    static final long ID_STRIDE = 1_000_000L;

    private static final float TOLERANCE = 1e-4f;

    static long mix(long a, long b, long c) {
        return new SplittableRandom(a * 0x9E3779B97F4A7C15L + b * 0xBF58476D1CE4E5B9L + c * 0x94D049BB133111EBL)
                .nextLong();
    }

    // ---- settings ----

    /** what a stored directory is bound to, so it is drawn once per seed */
    record Shape(int dim, Metric metric, int m, int efConstruction, boolean sq8) {}

    static Shape shape(long seed) {
        SplittableRandom r = new SplittableRandom(mix(seed, 0, 1));
        int[] dims = {8, 16, 24};
        return new Shape(
                dims[r.nextInt(dims.length)],
                Metric.values()[r.nextInt(Metric.values().length)],
                r.nextBoolean() ? 8 : 16,
                r.nextBoolean() ? 40 : 64,
                r.nextInt(3) == 0);
    }

    /** everything else is drawn again for every life: small limits, so that seals and merges run all the time */
    static TieredIndex.Config config(long seed, int life) {
        Shape s = shape(seed);
        SplittableRandom r = new SplittableRandom(mix(seed, life, 2));
        int tailLimit = 32 + r.nextInt(160);
        int[] efs = {12, 40, 100};
        GraphIndex.Params graph =
                new GraphIndex.Params(s.m(), s.efConstruction(), efs[r.nextInt(efs.length)], 1.0f, s.sq8(), 42L, 0);
        long[] ages = {0, 20, 200};
        double[] dead = {0.1, 0.3, 0.6};
        int[] rates = {0, 3_000, 30_000};
        // a mapped file cannot always be deleted on Windows, and the other mapped tests do not run there either
        boolean windows = System.getProperty("os.name").startsWith("Windows");
        boolean mapped = r.nextInt(3) == 0 && !windows;
        return new TieredIndex.Config(
                tailLimit,
                ages[r.nextInt(ages.length)],
                1 + r.nextInt(tailLimit),
                1 + r.nextInt(4),
                2 + r.nextInt(3),
                dead[r.nextInt(dead.length)],
                rates[r.nextInt(rates.length)],
                r.nextBoolean() ? 2 : 4,
                r.nextInt(4) == 0 ? Quant.SQ8 : Quant.NONE,
                graph,
                1 + r.nextInt(2),
                r.nextInt(4) == 0,
                r.nextInt(4) == 0 ? 0.5 : 0.0,
                r.nextInt(3) == 0 ? TieredIndex.MergeMode.INSERT : TieredIndex.MergeMode.REBUILD,
                mapped ? TieredIndex.VectorStorage.MAPPED : TieredIndex.VectorStorage.HEAP);
    }

    static double filterScanBelow(long seed, int life) {
        double[] f = {0, 0, 0.05, 0.5};
        return f[(int) Math.floorMod(mix(seed, life, 3), (long) f.length)];
    }

    static float[] vector(long seed, long id, long ver, int dim) {
        return TierT.vec(mix(seed, ver, 4), id, dim);
    }

    static boolean scores(Metric metric, float[] q, float[] v, float score) {
        return Math.abs(TierT.score(metric, q, v) - score) <= TOLERANCE;
    }

    // ---- calls and journals ----

    /** one call of a writer: the adds (id and version), then the deletes. Kind: 'a' add, 'd' delete, 'b' apply */
    record Op(char kind, long[] addIds, long[] addVers, long[] deletes) {
        static Op add(long id, long ver) {
            return new Op('a', new long[] {id}, new long[] {ver}, new long[0]);
        }

        static Op delete(long id) {
            return new Op('d', new long[0], new long[0], new long[] {id});
        }

        void applyTo(Map<Long, Long> state) {
            for (int i = 0; i < addIds.length; i++) state.put(addIds[i], addVers[i]);
            for (long id : deletes) state.remove(id);
        }

        long[] touched() {
            Set<Long> s = new LinkedHashSet<>();
            for (long id : addIds) s.add(id);
            for (long id : deletes) s.add(id);
            return s.stream().mapToLong(Long::longValue).toArray();
        }

        @Override
        public String toString() {
            StringBuilder a = new StringBuilder();
            for (int i = 0; i < addIds.length; i++)
                a.append(i == 0 ? "" : ",").append(addIds[i]).append('=').append(addVers[i]);
            StringBuilder d = new StringBuilder();
            for (int i = 0; i < deletes.length; i++) d.append(i == 0 ? "" : ",").append(deletes[i]);
            return kind + " " + (a.length() == 0 ? "-" : a) + " " + (d.length() == 0 ? "-" : d);
        }

        static Op parse(String kind, String adds, String dels) {
            String[] a = adds.equals("-") ? new String[0] : adds.split(",");
            String[] d = dels.equals("-") ? new String[0] : dels.split(",");
            long[] ids = new long[a.length], vers = new long[a.length], gone = new long[d.length];
            for (int i = 0; i < a.length; i++) {
                int eq = a[i].indexOf('=');
                ids[i] = Long.parseLong(a[i].substring(0, eq));
                vers[i] = Long.parseLong(a[i].substring(eq + 1));
            }
            for (int i = 0; i < d.length; i++) gone[i] = Long.parseLong(d[i]);
            return new Op(kind.charAt(0), ids, vers, gone);
        }
    }

    /** a call in a journal: {@code op} is null for a checkpoint; {@code end} is {@link #OPEN} when the process ended first */
    record Entry(Op op, long start, long end) {}

    /**
     * A journal of one thread. Every line is one write call before the next step, so it is in the page cache when the process is killed: a
     * call that touched the index has its first line.
     */
    static final class Journal implements AutoCloseable {
        private final FileChannel ch;

        Journal(Path file) throws IOException {
            ch = FileChannel.open(file, StandardOpenOption.CREATE_NEW, StandardOpenOption.WRITE);
        }

        void begin(long stamp, Op op) throws IOException {
            line("B " + stamp + (op == null ? "" : " " + op));
        }

        void end(long stamp) throws IOException {
            line("E " + stamp);
        }

        private void line(String s) throws IOException {
            ByteBuffer b = ByteBuffer.wrap((s + "\n").getBytes(StandardCharsets.US_ASCII));
            while (b.hasRemaining()) ch.write(b);
        }

        @Override
        public void close() throws IOException {
            ch.close();
        }

        static List<Entry> read(Path file) throws IOException {
            List<Entry> out = new ArrayList<>();
            if (!Files.exists(file)) return out;
            String text = Files.readString(file, StandardCharsets.US_ASCII);
            // a line that the kill cut off is not there: the call that it announces had not started
            text = text.substring(0, text.lastIndexOf('\n') + 1);
            for (String line : text.split("\n")) {
                if (line.isEmpty()) continue;
                String[] p = line.split(" ");
                if (p[0].equals("B")) {
                    out.add(new Entry(p.length > 2 ? Op.parse(p[2], p[3], p[4]) : null, Long.parseLong(p[1]), OPEN));
                } else {
                    Entry last = out.get(out.size() - 1);
                    out.set(out.size() - 1, new Entry(last.op(), last.start(), Long.parseLong(p[1])));
                }
            }
            return out;
        }
    }

    /** what a life starts from: the live ids with their versions, and the highest id that the host ever minted in its log (0 for none) */
    record Base(long maxId, TreeMap<Long, Long> state) {
        static Base empty() {
            return new Base(0, new TreeMap<>());
        }

        void write(Path file) throws IOException {
            List<String> lines = new ArrayList<>(state.size() + 1);
            lines.add(Long.toString(maxId));
            for (Map.Entry<Long, Long> e : state.entrySet()) lines.add(e.getKey() + " " + e.getValue());
            Files.write(file, lines);
        }

        static Base read(Path file) throws IOException {
            List<String> lines = Files.readAllLines(file);
            TreeMap<Long, Long> state = new TreeMap<>();
            for (String line : lines.subList(1, lines.size())) {
                int sp = line.indexOf(' ');
                state.put(Long.parseLong(line.substring(0, sp)), Long.parseLong(line.substring(sp + 1)));
            }
            return new Base(Long.parseLong(lines.get(0)), state);
        }
    }

    /** the records of the host in HOST mode, as they are after its own recovery from the log: what {@code open} reconciles the files with */
    static final class Records implements RecordSource {
        private final long seed;
        private final int dim;
        private final Base base;

        Records(long seed, Base base) {
            this.seed = seed;
            this.dim = shape(seed).dim();
            this.base = base;
        }

        @Override
        public long epoch() {
            return EPOCH;
        }

        @Override
        public long recoveredMax() {
            return base.maxId() == 0 ? Manifest.NONE : base.maxId();
        }

        @Override
        public boolean isLive(long id) {
            return base.state().containsKey(id);
        }

        @Override
        public List<TieredIndex.IdVector> liveAbove(long id) {
            return vectors(base.state().tailMap(id, false));
        }

        @Override
        public List<TieredIndex.IdVector> allLive() {
            return vectors(base.state());
        }

        private List<TieredIndex.IdVector> vectors(Map<Long, Long> rows) {
            List<TieredIndex.IdVector> out = new ArrayList<>(rows.size());
            for (Map.Entry<Long, Long> e : rows.entrySet())
                out.add(new TieredIndex.IdVector(e.getKey(), vector(seed, e.getKey(), e.getValue(), dim)));
            return out;
        }
    }

    // ---- the reopened state against the journals (TIER mode) ----

    /**
     * Whether {@code found}, the state of the reopened index, is the state of one moment L of the run that a kill ended: for every writer its
     * calls up to some point applied to {@code base}, all points belonging to the same L. A checkpoint holds the write lock, so the calls it
     * persists are those that took effect before it. So L lies after the start of the last checkpoint that returned (every call that
     * returned before that start is in the state), and before its end unless a later checkpoint was running at the kill. A call that is in
     * the state started before L, and a call that is not in the state returned after L. With no checkpoint at all the state is the base.
     * A batch is one call, so half a batch matches no point.
     *
     * @return null when the state is explained, otherwise why not
     */
    static String checkCut(
            Map<Long, Long> base, List<List<Entry>> writers, Map<Long, Long> found, List<Entry> checkpoints) {
        long lo = Long.MIN_VALUE, hi = Long.MAX_VALUE; // L = x + 0.5 for an integer x in [lo, hi]
        if (!checkpoints.isEmpty()) {
            for (Entry c : checkpoints) {
                if (c.end() != OPEN) lo = c.start();
            }
            Entry last = checkpoints.get(checkpoints.size() - 1);
            if (last.end() != OPEN) hi = last.end() - 1;
        }
        for (long id : found.keySet()) {
            if (Math.floorDiv(id, ID_STRIDE) < 0 || Math.floorDiv(id, ID_STRIDE) >= writers.size())
                return "id " + id + " belongs to no writer";
        }
        List<List<long[]>> feasible =
                new ArrayList<>(); // per writer: the ranges of x for the numbers of calls that give the found state
        for (int w = 0; w < writers.size(); w++) {
            List<Entry> ops = writers.get(w);
            Map<Long, Long> state = own(base, w);
            Map<Long, Long> want = own(found, w);
            Set<Long> differ = new HashSet<>();
            for (long id : state.keySet()) if (!state.get(id).equals(want.get(id))) differ.add(id);
            for (long id : want.keySet()) if (!want.get(id).equals(state.get(id))) differ.add(id);
            List<long[]> ranges = new ArrayList<>();
            int best = 0;
            List<Long> bestDiffer = new ArrayList<>(differ);
            int applicable = checkpoints.isEmpty() ? 0 : ops.size();
            for (int p = 0; ; p++) {
                if (differ.size() < bestDiffer.size()) {
                    best = p;
                    bestDiffer = new ArrayList<>(differ);
                }
                if (differ.isEmpty()) {
                    long from = p > 0 ? ops.get(p - 1).start() : Long.MIN_VALUE;
                    long to = p < ops.size() && ops.get(p).end() != OPEN
                            ? ops.get(p).end() - 1
                            : Long.MAX_VALUE;
                    ranges.add(new long[] {from, to});
                }
                if (p == applicable) break;
                Op op = ops.get(p).op();
                op.applyTo(state);
                for (long id : op.touched()) {
                    Long a = state.get(id), b = want.get(id);
                    if (a == null ? b == null : a.equals(b)) differ.remove(id);
                    else differ.add(id);
                }
            }
            if (ranges.isEmpty()) {
                StringBuilder why = new StringBuilder("writer " + w + ": no number of its " + ops.size() + " calls ("
                        + applicable + " can be persisted) gives the reopened state. Closest after " + best + " calls, "
                        + bestDiffer.size() + " ids differ:");
                Map<Long, Long> closest = own(base, w);
                for (int p = 0; p < best; p++) ops.get(p).op().applyTo(closest);
                for (long id : bestDiffer.subList(0, Math.min(6, bestDiffer.size()))) {
                    why.append("\n  id ")
                            .append(id)
                            .append(": model ")
                            .append(version(closest.get(id)))
                            .append(", index ")
                            .append(version(want.get(id)))
                            .append(", base ")
                            .append(version(base.get(id)))
                            .append(", calls:");
                    for (int p = 0; p < ops.size(); p++) {
                        for (long t : ops.get(p).op().touched()) {
                            if (t == id)
                                why.append("\n    #").append(p).append(' ').append(describe(ops.get(p)));
                        }
                    }
                }
                return why + "\n  checkpoints: " + tail(checkpoints);
            }
            feasible.add(ranges);
        }
        List<Long> candidates = new ArrayList<>();
        candidates.add(lo);
        for (List<long[]> ranges : feasible) {
            for (long[] range : ranges) if (range[0] >= lo) candidates.add(range[0]);
        }
        for (long x : candidates) {
            if (x <= hi && feasible.stream().allMatch(ranges -> ranges.stream().anyMatch(g -> g[0] <= x && x <= g[1])))
                return null;
        }
        StringBuilder why =
                new StringBuilder("the reopened state belongs to no single moment inside the checkpoint window [" + lo
                        + ", " + hi + "]:");
        for (int w = 0; w < feasible.size(); w++) {
            why.append("\n  writer ").append(w).append(" fits in");
            for (long[] g : feasible.get(w)) why.append(' ').append(Arrays.toString(g));
        }
        return why + "\n  checkpoints: " + tail(checkpoints);
    }

    private static Map<Long, Long> own(Map<Long, Long> state, int w) {
        Map<Long, Long> out = new TreeMap<>();
        for (Map.Entry<Long, Long> e : state.entrySet()) {
            if (Math.floorDiv(e.getKey(), ID_STRIDE) == w) out.put(e.getKey(), e.getValue());
        }
        return out;
    }

    static String version(Long v) {
        return v == null ? "no row" : "version " + v;
    }

    private static String describe(Entry e) {
        return e.op() + " [" + e.start() + ", " + (e.end() == OPEN ? "open" : Long.toString(e.end())) + "]";
    }

    private static String tail(List<Entry> checkpoints) {
        StringBuilder s = new StringBuilder(checkpoints.size() + " started");
        for (Entry c : checkpoints.subList(Math.max(0, checkpoints.size() - 3), checkpoints.size())) {
            s.append(" [")
                    .append(c.start())
                    .append(", ")
                    .append(c.end() == OPEN ? "open" : Long.toString(c.end()))
                    .append(']');
        }
        return s.toString();
    }

    // ---- the whole state of an index, through its public search ----

    /** a filter with a count of 0: the search scans every row exactly instead of walking a graph */
    private static final SizedIdFilter EVERY_ID_BY_SCAN = new SizedIdFilter() {
        @Override
        public boolean test(long id) {
            return true;
        }

        @Override
        public long allowedCount() {
            return 0;
        }
    };

    /**
     * Every id that the index returns, with the version whose vector gives its score for two probe queries. Fails when an id comes twice,
     * when the number is not {@code size()}, and when a row holds none of the versions that {@code versions} lists for its id. Nothing may
     * write the index meanwhile.
     */
    static TreeMap<Long, Long> dump(TieredIndex t, long seed, LongFunction<Iterable<Long>> versions, String what) {
        Shape s = shape(seed);
        float[] p1 = TierT.vec(mix(seed, 0, 5), 1, s.dim()), p2 = TierT.vec(mix(seed, 0, 5), 2, s.dim());
        int cap = t.size() + 4096;
        Hit[] a = t.search(p1, cap, EVERY_ID_BY_SCAN);
        Hit[] b = t.search(p2, cap, EVERY_ID_BY_SCAN);
        Map<Long, Float> second = new HashMap<>();
        for (Hit h : b) second.put(h.id(), h.score());
        if (a.length != t.size() || b.length != t.size() || second.size() != b.length) {
            fail(what + ": size() is " + t.size() + ", a scan returns " + a.length + " hits, another " + b.length
                    + " with " + second.size() + " ids");
        }
        TreeMap<Long, Long> out = new TreeMap<>();
        for (Hit h : a) {
            Float other = second.get(h.id());
            if (other == null) fail(what + ": id " + h.id() + " is in one scan only");
            Long found = null;
            for (long ver : versions.apply(h.id())) {
                float[] v = vector(seed, h.id(), ver, s.dim());
                if (scores(s.metric(), p1, v, h.score()) && scores(s.metric(), p2, v, other)) found = ver;
            }
            if (found == null) {
                List<Long> known = new ArrayList<>();
                versions.apply(h.id()).forEach(known::add);
                fail(what + ": the index returns id " + h.id() + " with a vector of none of the versions it may hold "
                        + known);
            }
            if (out.put(h.id(), found) != null) fail(what + ": id " + h.id() + " comes twice");
        }
        return out;
    }

    /** the first differences between two states, or null when they are equal */
    static String difference(Map<Long, Long> want, Map<Long, Long> got) {
        if (want.equals(got)) return null;
        Set<Long> ids = new LinkedHashSet<>(want.keySet());
        ids.addAll(got.keySet());
        StringBuilder s = new StringBuilder();
        int n = 0;
        for (long id : ids) {
            Long a = want.get(id), b = got.get(id);
            if (a == null ? b == null : a.equals(b)) continue;
            if (n++ < 8)
                s.append("\n  id ")
                        .append(id)
                        .append(": model ")
                        .append(version(a))
                        .append(", index ")
                        .append(version(b));
        }
        return n + " ids differ (" + want.size() + " in the model, " + got.size() + " in the index):" + s;
    }

    // ---- searches ----

    /** one search: {@code ef} 0 stands for the default beam */
    record Query(float[] q, int k, LongPredicate allow, TieredIndex.Freshness freshness, int ef, String what) {
        Hit[] run(TieredIndex t) {
            if (freshness == TieredIndex.Freshness.SEALED_ONLY)
                return t.search(q, k, allow, freshness).hits();
            return ef > 0 ? t.search(q, k, allow, ef) : t.search(q, k, allow);
        }

        /** what holds for the hits whatever the index holds: at most k, best first, no id twice, none that the filter rejects */
        String badShape(Hit[] hits) {
            if (hits.length > k) return "more than k hits: " + hits.length;
            Set<Long> seen = new HashSet<>();
            for (int i = 0; i < hits.length; i++) {
                if (!seen.add(hits[i].id())) return "id " + hits[i].id() + " twice";
                if (allow != null && !allow.test(hits[i].id()))
                    return "id " + hits[i].id() + " does not pass the filter";
                if (i > 0 && hits[i].score() > hits[i - 1].score())
                    return "the hits are not in the order of their scores";
            }
            return null;
        }
    }

    /**
     * A random search. {@code someIds} gives an id that was written at some time, {@code someVector} the vector of some version, the current
     * one or an old one, so that a search often starts right where a removed row was.
     */
    static Query query(SplittableRandom r, Shape s, Supplier<Long> someIds, Supplier<float[]> someVector) {
        float[] q = r.nextBoolean() ? someVector.get() : null;
        if (q == null) q = TierT.vec(r.nextLong(), 3, s.dim());
        int k = r.nextInt(4) == 0 ? 1 : 1 + r.nextInt(20);
        LongPredicate allow = null;
        String what = "no filter";
        int kind = r.nextInt(10);
        if (kind == 0 || kind == 1) {
            long odd = r.nextInt(2);
            allow = id -> Math.floorMod(id, 2L) == odd;
            what = "half of the ids";
        } else if (kind == 2) {
            long c = r.nextInt(10);
            allow = id -> Math.floorMod(id, 10L) == c;
            what = "a tenth of the ids";
        } else if (kind == 3) {
            long c = r.nextInt(97);
            allow = id -> Math.floorMod(id, 97L) == c;
            what = "a hundredth of the ids";
        } else if (kind == 4 || kind == 5) {
            Set<Long> set = new HashSet<>();
            for (int i = 1 + r.nextInt(kind == 4 ? 1 : 150); i > 0; i--) {
                Long id = someIds.get();
                if (id != null) set.add(id);
            }
            long count =
                    r.nextInt(4) == 0 ? r.nextInt(300) - 1 : set.size(); // now and then a wrong or an unknown count
            allow = new SizedIdFilter() {
                @Override
                public boolean test(long id) {
                    return set.contains(id);
                }

                @Override
                public long allowedCount() {
                    return count;
                }
            };
            what = "a set of " + set.size() + " ids that says " + count;
        }
        TieredIndex.Freshness f = r.nextInt(8) == 0 ? TieredIndex.Freshness.SEALED_ONLY : TieredIndex.Freshness.FRESH;
        int ef = f == TieredIndex.Freshness.FRESH && r.nextInt(5) == 0 ? 1 + r.nextInt(30) : 0;
        return new Query(q, k, allow, f, ef, "k=" + k + ", " + what + ", " + f + (ef > 0 ? ", ef=" + ef : ""));
    }

    // ---- searches beside writers ----

    /**
     * One version of one id as a running child sees it: the stamps of the call that wrote it and of the call that removed it (a delete, or
     * the add of a newer version). A writer sets the start of a removal before it makes the call and the ends after the call has returned.
     */
    static final class Version {
        final long ver;
        final long writeStart;
        final Version before;
        volatile long writeEnd = OPEN, goneStart = OPEN, goneEnd = OPEN;

        Version(long ver, long writeStart, Version before) {
            this.ver = ver;
            this.writeStart = writeStart;
            this.before = before;
        }

        /**
         * Whether a search that ran from stamp s0 to stamp s1 may return this id with this score: some version of it had started to be written
         * before the search ended, had not been removed by a call that returned before the search started, and has that score.
         */
        static boolean explains(
                Version newest,
                Metric metric,
                float[] q,
                LongFunction<float[]> vectorOf,
                float score,
                long s0,
                long s1) {
            for (Version v = newest; v != null; v = v.before) {
                if (v.writeStart < s1 && v.goneEnd > s0 && scores(metric, q, vectorOf.apply(v.ver), score)) return true;
                if (v.goneEnd < s0) return false; // the older ones were gone earlier still
            }
            return false;
        }

        /** whether one version of the id was there for the whole of a search that ran from s0 to s1, so a search must be able to find it */
        static boolean thereThroughout(Version newest, long s0, long s1) {
            Version v = newest;
            while (v != null && v.writeStart > s1) v = v.before;
            return v != null && v.writeEnd < s0 && v.goneStart > s1;
        }

        static String history(Version newest) {
            StringBuilder s = new StringBuilder();
            int n = 0;
            for (Version v = newest; v != null && n < 8; v = v.before, n++) {
                s.append("\n  version ")
                        .append(v.ver)
                        .append(" written [")
                        .append(v.writeStart)
                        .append(", ")
                        .append(stamp(v.writeEnd))
                        .append("], removed [")
                        .append(stamp(v.goneStart))
                        .append(", ")
                        .append(stamp(v.goneEnd))
                        .append(']');
            }
            return s.toString();
        }

        private static String stamp(long s) {
            return s == OPEN ? "-" : Long.toString(s);
        }
    }
}
