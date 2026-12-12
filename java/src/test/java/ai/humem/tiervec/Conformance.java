package ai.humem.tiervec;

import java.io.IOException;
import java.io.UncheckedIOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.security.MessageDigest;
import java.util.ArrayList;
import java.util.Comparator;
import java.util.HexFormat;
import java.util.LinkedHashMap;
import java.util.LinkedHashSet;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.Set;
import java.util.StringJoiner;
import java.util.function.LongPredicate;
import java.util.stream.Stream;

/**
 * The conformance set (issue #418, phase 1): the cases, the writer, and the reader. {@code main(outDir, commit)} writes every case of
 * {@link #cases()} under {@code outDir/cases/<name>/} (the directory of the index in {@code index/}, the description in {@code case.tsv}); the
 * test {@code ConformanceTest} reads them back; {@code rust/tests/conformance.rs} reads the same files. {@code conformance/README.md} gives
 * the format of {@code case.tsv}. Everything is seeded and runs in the scalar twin kernels ({@code -Dai.humem.tiervec.scalar=true}), whose
 * summation order the Rust build has too, so the files and the score bits are the same on every machine.
 */
final class Conformance {
    private Conformance() {}

    static final int FORMAT = 1;
    static final String COMMIT_KEY = "javaCommit";

    // ----------------------------------------------------------------------------------------------------------------
    // vectors

    /** splitmix64: the generator of every vector, small enough to repeat in any language */
    private static long mix(long z) {
        z += 0x9E3779B97F4A7C15L;
        z = (z ^ (z >>> 30)) * 0xBF58476D1CE4E5B9L;
        z = (z ^ (z >>> 27)) * 0x94D049BB133111EBL;
        return z ^ (z >>> 31);
    }

    /**
     * The vector of a row: component j is a whole number of 24 bits, less 2^23, divided by 2^23 (exact in fp32, in [-1, 1)), taken from
     * the splitmix64 stream that starts at {@code seed * 2^32 + id}, one draw per component, the high 24 bits.
     */
    static float[] vec(long seed, long id, int dim) {
        long state = (seed << 32) + id;
        float[] v = new float[dim];
        for (int j = 0; j < dim; j++) {
            state = mix(state);
            v[j] = (float) ((int) (state >>> 40) - (1 << 23)) / (float) (1 << 23);
        }
        return v;
    }

    // ----------------------------------------------------------------------------------------------------------------
    // cases

    /** what a case checks when Rust replays its operations from scratch: nothing, the same bits, or a recall bound */
    enum Replay {
        NONE,
        EXACT,
        BOUND
    }

    /** the shape of the searches of a case */
    enum Queries {
        PLAIN,
        ALLOWED,
        SCAN,
        SELECTIVE
    }

    static final class Case {
        final String name;
        final String row;
        String kind = "tier";
        int dim = 16;
        Metric metric = Metric.L2;
        boolean sq8;
        int outsideDraws;
        Quant tailQuant = Quant.NONE;
        Quant flatQuant = Quant.NONE;
        int mergeMaxSegmentRows;
        Replay replay = Replay.NONE;
        Queries queries = Queries.PLAIN;
        final List<String> ops = new ArrayList<>();
        final List<String> after = new ArrayList<>();
        long qseed;

        Case(String name, String row) {
            this.name = name;
            this.row = row;
        }

        Case dim(int d) {
            dim = d;
            return this;
        }

        Case metric(Metric m) {
            metric = m;
            return this;
        }

        Case sq8() {
            sq8 = true;
            return this;
        }

        Case outsideDraws(int n) {
            outsideDraws = n;
            return this;
        }

        Case tailQuant(Quant q) {
            tailQuant = q;
            return this;
        }

        Case replay(Replay r) {
            replay = r;
            return this;
        }

        Case queries(Queries q) {
            queries = q;
            return this;
        }

        Case mergeRows(int rows) {
            mergeMaxSegmentRows = rows;
            return this;
        }

        Case ops(String... o) {
            ops.addAll(List.of(o));
            return this;
        }

        Case after(String... o) {
            after.addAll(List.of(o));
            return this;
        }

        Case flat(Quant q) {
            kind = "flat";
            flatQuant = q;
            return this;
        }
    }

    /**
     * The cases. {@code row} is the id of the capability in docs/RUST-PARITY.md that the case is about. A case passes in Rust when Rust has
     * that capability (and what the case needs besides); until then it is listed in conformance/rust-expected-fail.tsv.
     */
    static List<Case> cases() {
        List<Case> c = new ArrayList<>();
        for (Metric m : Metric.values()) {
            String n = m.name().toLowerCase(Locale.ROOT);
            c.add(new Case("sealed-fp32-" + n, "segment-read")
                    .metric(m)
                    .ops("add 0 150 1 11", "seal", "delete 5 20 7", "checkpoint"));
            c.add(new Case("sealed-sq8-" + n, "sq8-search")
                    .metric(m)
                    .sq8()
                    .ops("add 0 150 1 12", "seal", "delete 5 20 7", "checkpoint"));
        }
        c.add(new Case("dim-3", "kernel-fp32")
                .dim(3)
                .metric(Metric.COSINE)
                .ops("add -50 150 1 13", "seal", "checkpoint"));
        c.add(new Case("dim-37", "kernel-fp32").dim(37).ops("add -50 150 1 14", "seal", "checkpoint"));
        c.add(new Case("filter-allowed", "filter-allowed")
                .queries(Queries.ALLOWED)
                .metric(Metric.COSINE)
                .ops("add 0 200 1 15", "seal", "add 200 200 1 16", "seal", "checkpoint"));
        c.add(new Case("filter-scan-first", "filter-scan-first")
                .queries(Queries.SCAN)
                .ops("add 0 200 1 17", "seal", "delete 0 40 5", "checkpoint"));
        c.add(new Case("filter-selective", "filter-scan-first")
                .queries(Queries.SELECTIVE)
                .metric(Metric.DOT)
                .ops("add -200 400 1 18", "seal", "checkpoint"));
        c.add(new Case("hidden-deletes", "tombstones-read")
                .ops("add 0 150 1 19", "seal", "delete 3 30 4", "checkpoint", "delete 4 20 5", "checkpoint"));
        c.add(new Case("hidden-replaced", "tombstones-read")
                .ops("add 0 120 1 20", "seal", "add 100 60 1 21", "seal", "delete 0 30 4", "checkpoint"));
        c.add(new Case("hidden-all", "tombstones-read")
                .ops("add 0 100 1 22", "seal", "add 100 100 1 23", "seal", "delete 0 100 1", "checkpoint"));
        c.add(new Case("multi-segment", "open-generation")
                .metric(Metric.COSINE)
                .ops(
                        "add 0 100 1 24",
                        "seal",
                        "add 100 100 1 25",
                        "seal",
                        "add 200 100 1 26",
                        "seal",
                        "add 300 100 1 27",
                        "seal",
                        "delete 7 40 9",
                        "checkpoint"));
        c.add(new Case("after-merge", "open-generation")
                .mergeRows(150)
                .ops(
                        "add 0 80 1 28",
                        "seal",
                        "add 80 80 1 29",
                        "seal",
                        "add 160 80 1 30",
                        "seal",
                        "add 240 80 1 31",
                        "seal",
                        "add 320 80 1 32",
                        "seal",
                        "delete 2 60 6",
                        "merge",
                        "checkpoint"));
        c.add(new Case("empty", "open-generation").ops("checkpoint"));
        c.add(new Case("sq8-multi-hidden", "sq8-search")
                .sq8()
                .queries(Queries.ALLOWED)
                .metric(Metric.COSINE)
                .ops(
                        "add 0 120 1 33",
                        "seal",
                        "add 100 80 1 34",
                        "seal",
                        "add 200 120 1 35",
                        "seal",
                        "delete 150 30 3",
                        "checkpoint"));
        c.add(new Case("sq8-after-merge", "sq8-search")
                .sq8()
                .mergeRows(150)
                .ops(
                        "add 0 80 1 36",
                        "seal",
                        "add 80 80 1 37",
                        "seal",
                        "add 160 80 1 38",
                        "seal",
                        "add 240 80 1 39",
                        "seal",
                        "delete 2 60 6",
                        "merge",
                        "checkpoint"));

        // a persisted tail: Rust refuses the directory today
        c.add(new Case("tail-reopen", "tail-read")
                .ops("add 0 120 1 40", "seal", "add 120 120 1 41", "seal", "add 240 30 1 42", "checkpoint"));
        c.add(new Case("tail-only", "tail-read").ops("add 0 30 1 43", "checkpoint"));
        c.add(new Case("tail-deleted", "tail-read")
                .ops(
                        "add 0 120 1 44",
                        "seal",
                        "add 120 120 1 45",
                        "seal",
                        "add 240 30 1 46",
                        "delete 10 20 3",
                        "delete 245 5 2",
                        "checkpoint"));
        c.add(new Case("tail-sq8", "sq8-build")
                .sq8()
                .tailQuant(Quant.SQ8)
                .metric(Metric.COSINE)
                .ops("add 0 120 1 47", "seal", "add 120 60 1 48", "checkpoint"));

        // writes after a reopen: the index of Rust is one immutable value today
        c.add(new Case("add-after-open", "add")
                .ops("add 0 120 1 49", "seal", "checkpoint")
                .after("add 500 20 1 50"));
        c.add(new Case("delete-after-open", "delete")
                .ops("add 0 120 1 51", "seal", "checkpoint")
                .after("delete 0 20 2"));
        c.add(new Case("replace-after-open", "marks")
                .ops("add 0 120 1 52", "seal", "checkpoint")
                .after("add 10 20 1 53"));
        c.add(new Case("apply-after-open", "apply")
                .ops("add 0 120 1 54", "seal", "checkpoint")
                .after("apply 600 20 1 55 | 5 20 3"));

        // Rust replays the operation list itself: the same bits for a flat scan, a recall bound for a graph that it
        // builds
        c.add(new Case("replay-flat-tail", "tail-scan")
                .replay(Replay.EXACT)
                .ops("add 0 100 1 56", "delete 3 10 7", "checkpoint"));
        c.add(new Case("replay-seal", "seal-freeze")
                .replay(Replay.BOUND)
                .ops("add 0 200 1 57", "seal", "add 200 200 1 58", "seal", "delete 5 40 9", "checkpoint"));
        c.add(new Case("replay-merge", "merge-now")
                .replay(Replay.BOUND)
                .mergeRows(150)
                .ops(
                        "add 0 80 1 59",
                        "seal",
                        "add 80 80 1 60",
                        "seal",
                        "add 160 80 1 61",
                        "seal",
                        "delete 2 40 6",
                        "merge",
                        "checkpoint"));
        c.add(new Case("replay-checkpoint-reopen", "checkpoint-write")
                .replay(Replay.EXACT)
                .ops("add 0 60 1 62", "checkpoint", "reopen", "add 60 20 1 63", "delete 3 10 5", "checkpoint"));

        // the flat index keeps no files; the case is its answers
        c.add(new Case("flat-fp32", "flat-index")
                .flat(Quant.NONE)
                .metric(Metric.COSINE)
                .replay(Replay.EXACT)
                .ops("add 0 200 1 64", "delete 5 20 3"));
        c.add(new Case("flat-binary", "binary-codes")
                .flat(Quant.BINARY)
                .metric(Metric.COSINE)
                .replay(Replay.EXACT)
                .ops("add 0 200 1 65", "delete 5 20 3"));
        // the seal as a tier does it (phase 3 of the Rust port): Rust replays the list, builds the same graphs and
        // writes the same files
        c.add(new Case("build-layers-cosine-sq8", "graph-build")
                .dim(24)
                .metric(Metric.COSINE)
                .sq8()
                .ops("add 0 600 1 70", "seal", "delete 10 50 7", "checkpoint"));
        c.add(new Case("seal-two-segments-l2", "segment-write")
                .dim(9)
                .ops("add 0 150 1 71", "seal", "add 150 150 1 72", "seal", "checkpoint"));
        c.add(new Case("seal-between-writes-dot", "seal-now")
                .metric(Metric.DOT)
                .ops(
                        "add 0 120 1 73",
                        "seal",
                        "add 100 60 1 74",
                        "delete 3 20 5",
                        "seal",
                        "apply 300 20 1 75 | 0 10 3",
                        "seal",
                        "checkpoint"));
        // the outside slot (graph.outsideDraws above 0): the entry of each layer 0 list that pruning never removes
        c.add(new Case("build-outside-slot", "graph-outside-slot")
                .dim(12)
                .outsideDraws(3)
                .ops("add 0 500 1 76", "seal", "delete 10 40 7", "checkpoint"));
        c.add(new Case("build-outside-slot-sq8", "graph-outside-slot")
                .dim(12)
                .metric(Metric.COSINE)
                .sq8()
                .outsideDraws(8)
                .ops("add 0 400 1 77", "seal", "add 400 150 1 78", "seal", "checkpoint"));
        long q = 9000;
        for (Case k : c) k.qseed = q++;
        return c;
    }

    // ----------------------------------------------------------------------------------------------------------------
    // running operations

    /** the open index of a case while its operations run, and the rows that are live */
    static final class Run implements AutoCloseable {
        final Case c;
        final Path dir;
        final Map<Long, Long> live = new LinkedHashMap<>();
        TieredIndex tier;
        FlatIndex flat;

        Run(Case c, Path dir) {
            this.c = c;
            this.dir = dir;
            if (c.kind.equals("flat")) {
                flat = new FlatIndex(c.dim, c.metric, c.flatQuant);
            } else {
                tier = new TieredIndex(c.dim, c.metric, config(c, false));
            }
        }

        void play(List<String> ops) throws IOException {
            for (String op : ops) step(op);
        }

        void step(String op) throws IOException {
            String[] w = op.split(" ");
            switch (w[0]) {
                case "add" -> {
                    long first = Long.parseLong(w[1]), stride = Long.parseLong(w[3]), seed = Long.parseLong(w[4]);
                    for (int i = 0; i < Integer.parseInt(w[2]); i++) add(first + i * stride, seed);
                }
                case "delete" -> {
                    long first = Long.parseLong(w[1]), stride = Long.parseLong(w[3]);
                    for (int i = 0; i < Integer.parseInt(w[2]); i++) delete(first + i * stride);
                }
                case "apply" -> {
                    // apply <first> <count> <stride> <seed> | <first> <count> <stride>
                    List<TieredIndex.IdVector> adds = new ArrayList<>();
                    List<Long> deletes = new ArrayList<>();
                    long first = Long.parseLong(w[1]), stride = Long.parseLong(w[3]), seed = Long.parseLong(w[4]);
                    for (int i = 0; i < Integer.parseInt(w[2]); i++) {
                        adds.add(new TieredIndex.IdVector(first + i * stride, vec(seed, first + i * stride, c.dim)));
                        live.put(first + i * stride, seed);
                    }
                    long dfirst = Long.parseLong(w[6]), dstride = Long.parseLong(w[8]);
                    for (int i = 0; i < Integer.parseInt(w[7]); i++) {
                        deletes.add(dfirst + i * dstride);
                        live.remove(dfirst + i * dstride);
                    }
                    tier.apply(new TieredIndex.Batch(adds, deletes));
                }
                case "seal" -> {
                    tier.sealNow();
                    settle();
                }
                case "checkpoint" -> tier.checkpoint(dir);
                case "reopen" -> {
                    tier.close();
                    tier = TieredIndex.open(dir, config(c, false));
                    settle();
                }
                case "merge" -> {
                    tier.checkpoint(dir);
                    tier.close();
                    tier = TieredIndex.open(dir, config(c, true));
                    tier.mergeNow();
                    settle();
                }
                default -> throw new IllegalArgumentException("unknown operation " + op);
            }
        }

        private void add(long id, long seed) {
            float[] v = vec(seed, id, c.dim);
            if (flat != null) {
                // a flat index of this library has no replace: the second add of an id is a second row, so the cases
                // never reuse an id
                if (live.containsKey(id)) throw new IllegalStateException("flat case reuses id " + id);
                flat.add(id, v);
            } else {
                tier.add(id, v);
            }
            live.put(id, seed);
        }

        private void delete(long id) {
            if (flat != null) {
                // FlatIndex has no delete: the case filters the ids out of its searches
                live.remove(id);
                return;
            }
            tier.delete(id);
            live.remove(id);
        }

        void settle() {
            if (!tier.awaitIdle(60_000)) throw new IllegalStateException(c.name + ": the tier did not settle");
        }

        Hit[] search(Query q) {
            LongPredicate allow = q.filter().equals("none") ? null : filter(q.filter());
            if (flat != null) {
                LongPredicate alive = live::containsKey;
                LongPredicate both = allow == null ? alive : id -> alive.test(id) && allow.test(id);
                return flat.search(vec(c.qseed, q.index(), c.dim), q.k(), both);
            }
            tier.filterScanBelow(q.scanBelow());
            return tier.search(vec(c.qseed, q.index(), c.dim), q.k(), allow, q.ef());
        }

        @Override
        public void close() {
            if (tier != null) tier.close();
        }
    }

    static TieredIndex.Config config(Case c, boolean merging) {
        GraphIndex.Params p = GraphIndex.Params.defaults()
                .withM(8)
                .withEfConstruction(48)
                .withSq8(c.sq8)
                .withOutsideDraws(c.outsideDraws);
        // no seal and no merge but the ones asked for: the age rule is off, the limits are far away, and no share of
        // hidden rows compacts
        TieredIndex.Config cfg = new TieredIndex.Config(1_000_000, 0L, 0, 100, 4, 2.0, 0, 4, c.tailQuant, p, 1);
        return merging ? cfg.withMaxSegmentRows(c.mergeMaxSegmentRows) : cfg;
    }

    /** a filter that says how many ids it allows */
    record Allowed(Set<Long> ids) implements SizedIdFilter {
        @Override
        public boolean test(long id) {
            return ids.contains(id);
        }

        @Override
        public long allowedCount() {
            return ids.size();
        }
    }

    /** {@code none}, {@code eq:m:r}, {@code ne:m:r} (floorMod of the id by m is, or is not, r) or {@code set:a;b;c} */
    static LongPredicate filter(String spec) {
        String[] p = spec.split(":");
        return switch (p[0]) {
            case "eq" -> id -> Math.floorMod(id, Long.parseLong(p[1])) == Long.parseLong(p[2]);
            case "ne" -> id -> Math.floorMod(id, Long.parseLong(p[1])) != Long.parseLong(p[2]);
            case "set" -> {
                Set<Long> ids = new LinkedHashSet<>();
                for (String s : p[1].split(";")) ids.add(Long.parseLong(s));
                yield new Allowed(ids);
            }
            default -> throw new IllegalArgumentException("unknown filter " + spec);
        };
    }

    record Query(int index, int k, int ef, double scanBelow, String filter) {}

    /** the searches of a case, from the shape and the ids that are live at the end */
    static List<Query> queries(Case c, Map<Long, Long> live) {
        List<Long> ids = new ArrayList<>(live.keySet());
        List<Query> out = new ArrayList<>();
        int[] ks = {1, 5, 10, 40, 500};
        int[] efs = {10, 50, 200};
        int n = c.queries == Queries.PLAIN ? 10 : 16;
        for (int i = 0; i < n; i++) {
            int k = ks[i % ks.length], ef = efs[i % efs.length];
            String some = "none";
            if (!ids.isEmpty()) {
                StringJoiner j = new StringJoiner(";", "set:", "");
                for (int s = 0; s < 12; s++)
                    j.add(Long.toString(
                            ids.get((int) (Long.remainderUnsigned(mix(c.qseed * 1000 + i * 31 + s), ids.size())))));
                some = j.toString();
            }
            Query q = switch (c.queries) {
                case PLAIN -> new Query(i, k, ef, 0, "none");
                case ALLOWED -> new Query(i, k, ef, 0, new String[] {"none", "ne:3:0", "eq:7:0", some}[i % 4]);
                case SCAN ->
                    new Query(
                            i,
                            k,
                            ef,
                            new double[] {0.8, 0.2, 0.5, 0.5}[i % 4],
                            new String[] {"ne:3:0", "eq:13:0", some, "none"}[i % 4]);
                case SELECTIVE ->
                    new Query(
                            i,
                            k,
                            ef,
                            new double[] {0, 0.02, 0.2, 0}[i % 4],
                            new String[] {"eq:53:0", "eq:101:0", "eq:211:0", some}[i % 4]);
            };
            out.add(q);
        }
        return out;
    }

    static String hex(float f) {
        return Integer.toHexString(Float.floatToRawIntBits(f));
    }

    static String shown(Hit[] hits) {
        StringJoiner j = new StringJoiner(",");
        for (Hit h : hits) j.add(h.id() + ":" + hex(h.score()));
        return j.toString();
    }

    /** the exact top k of the live rows, ids only, by the flat index of the library (an exact scan in fp32) */
    static String truth(Case c, Run run, Query q) {
        FlatIndex f = new FlatIndex(c.dim, c.metric);
        for (Map.Entry<Long, Long> e : run.live.entrySet()) f.add(e.getKey(), vec(e.getValue(), e.getKey(), c.dim));
        LongPredicate allow = q.filter().equals("none") ? null : filter(q.filter());
        StringJoiner j = new StringJoiner(",");
        for (Hit h : f.search(vec(c.qseed, q.index(), c.dim), q.k(), allow)) j.add(Long.toString(h.id()));
        return j.toString();
    }

    // ----------------------------------------------------------------------------------------------------------------
    // files

    static String sha256(Path file) throws IOException {
        try {
            return HexFormat.of().formatHex(MessageDigest.getInstance("SHA-256").digest(Files.readAllBytes(file)));
        } catch (java.security.NoSuchAlgorithmException e) {
            throw new IllegalStateException(e);
        }
    }

    static List<Path> files(Path dir) throws IOException {
        if (!Files.isDirectory(dir)) return List.of();
        try (Stream<Path> s = Files.list(dir)) {
            return s.sorted(Comparator.comparing(p -> p.getFileName().toString()))
                    .toList();
        }
    }

    static void copy(Path from, Path to) throws IOException {
        Files.createDirectories(to);
        for (Path f : files(from)) Files.copy(f, to.resolve(f.getFileName()));
    }

    static void deleteTree(Path dir) throws IOException {
        if (!Files.exists(dir)) return;
        try (Stream<Path> s = Files.walk(dir)) {
            for (Path p : s.sorted(Comparator.reverseOrder()).toList()) Files.delete(p);
        }
    }

    // ----------------------------------------------------------------------------------------------------------------
    // writer

    public static void main(String[] args) throws Exception {
        Path out = Path.of(args[0]);
        String commit = args[1];
        if (Kern.lanes() != 0)
            throw new IllegalStateException(
                    "run with -Dai.humem.tiervec.scalar=true: the files hold the scores of the scalar twins");
        Path cases = out.resolve("cases");
        deleteTree(cases);
        int n = 0;
        for (Case c : cases()) {
            write(c, cases.resolve(c.name), commit);
            n++;
        }
        System.out.println("Conformance: " + n + " cases written to " + cases);
    }

    private static void write(Case c, Path dir, String commit) throws IOException {
        Path index = dir.resolve("index");
        Files.createDirectories(dir);
        List<String> head = new ArrayList<>();
        List<String> body = new ArrayList<>();
        // the golden directory: the operations up to the last checkpoint, and the live rows at that point
        List<String> golden = new ArrayList<>();
        Map<Long, Long> liveAtGolden;
        try (Run run = new Run(c, index)) {
            run.play(c.ops);
            liveAtGolden = new LinkedHashMap<>(run.live);
        }
        Files.deleteIfExists(index.resolve("LOCK"));
        List<String> fileLines = new ArrayList<>();
        for (Path f : files(index)) fileLines.add("file\t" + f.getFileName() + "\t" + Files.size(f) + "\t" + sha256(f));

        // the answers come from a copy of the golden directory that is opened, so they are what a reader of the files
        // gets
        Path work = Files.createTempDirectory("conformance-" + c.name);
        try {
            int segments = 0;
            Run run;
            if (c.kind.equals("flat")) {
                run = new Run(c, null);
                run.play(c.ops);
            } else {
                copy(index, work);
                run = new Run(c, work);
                run.tier.close();
                run.tier = TieredIndex.open(work, config(c, false));
                run.settle();
                run.live.putAll(liveAtGolden);
                segments = run.tier.segmentCount();
                run.play(c.after);
            }
            try (run) {
                head.add("conformance\t" + FORMAT);
                head.add("case\t" + c.name);
                head.add("row\t" + c.row);
                head.add("kind\t" + c.kind);
                head.add("dim\t" + c.dim);
                head.add("metric\t" + c.metric);
                head.add("sq8\t" + c.sq8);
                if (c.outsideDraws > 0)
                    head.add("outsideDraws\t"
                            + c.outsideDraws); // written only when set, so that the other cases keep their bytes
                head.add("tailQuant\t" + c.tailQuant);
                head.add("flatQuant\t" + c.flatQuant);
                head.add("mergeMaxSegmentRows\t" + c.mergeMaxSegmentRows);
                head.add("replay\t" + c.replay.name().toLowerCase(Locale.ROOT));
                head.add("qseed\t" + c.qseed);
                head.add("lanes\t" + Kern.lanes());
                head.add(COMMIT_KEY + "\t" + commit);
                if (!c.kind.equals("flat")) head.add("segments\t" + segments);
                head.add("rows\t" + run.live.size());
                for (String op : c.ops) head.add("op\t" + op);
                for (String op : c.after) head.add("after\t" + op);
                head.addAll(fileLines);
                for (Query q : queries(c, run.live)) {
                    String base = q.k() + "\t" + q.ef() + "\t" + q.scanBelow() + "\t" + q.filter() + "\t" + q.index();
                    body.add("exact\t" + base + "\t" + shown(run.search(q)));
                    if (c.replay == Replay.BOUND) body.add("bound\t" + base + "\t0.9\t" + truth(c, run, q));
                }
            }
        } finally {
            deleteTree(work);
        }
        List<String> all = new ArrayList<>(head);
        all.addAll(body);
        Files.writeString(dir.resolve("case.tsv"), String.join("\n", all) + "\n", StandardCharsets.UTF_8);
    }

    static UncheckedIOException unchecked(IOException e) {
        return new UncheckedIOException(e);
    }
}
