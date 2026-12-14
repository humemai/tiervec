package ai.humem.tiervec;

import java.io.IOException;
import java.io.InputStream;
import java.io.InputStreamReader;
import java.lang.management.BufferPoolMXBean;
import java.lang.management.ManagementFactory;
import java.lang.ref.Reference;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.Comparator;
import java.util.List;
import java.util.Locale;
import java.util.Properties;
import java.util.SplittableRandom;
import java.util.concurrent.Executor;

/**
 * The memory that the live graph and the tier hold per row (issues #181 and #164). Counts and bytes only: nothing here reads a clock.
 *
 * <p>{@code graph DIM ROWS} builds a {@link GraphIndex} of ROWS rows with the library's default parameters, one thread, and prints one
 * {@code MEMROW} line: the constant {@link GraphIndex#CHUNK}, {@code bytesHeld} (the library's own count), and the heap that stays used after
 * three {@code System.gc()} calls, per row. {@code tier DIM ROWS} does the same for a {@link TieredIndex} on the library's defaults.
 * Each case is its own JVM, so that one case leaves nothing in the heap of the next.
 *
 * <p>{@code build DIM ROWS DIR} makes one rebuild of ROWS rows with the library's defaults (AUTO) and writes a checkpoint to DIR.
 * {@code layout DIM ROWS MODE DIR} opens that directory in a JVM that has done nothing else, as a tier with one setting, and prints one
 * {@code MEMLAYOUT} line with the heap that stays used after a full GC, the bytes that the JVM has mapped, and the layout of every segment.
 * MODE is {@code auto-room} (a budget that the rows fit in as fp32 on the heap), {@code auto-tight} (a budget that they do not fit in, so
 * that the tier turns compact), {@code heap}, or {@code mapped}. The budgets of the two {@code auto} modes are taken from
 * {@link Layout#tierBytes}, the arithmetic that the library's own choice rests on, and never from a number in this file: the line says
 * which layout the library took, and the check says whether that is the one the arithmetic gave.
 *
 * <p>{@code check BARS SHIPPED.txt CHANGED.txt} reads the {@code MEMROW} lines of the library as it is and of a copy whose
 * {@code CHUNK_SHIFT} is changed, and exits with 1 when a bar is missed (see results/memory-per-row/bars.properties).
 * {@code check-layout BARS FILE...} does the same for {@code MEMLAYOUT} lines. {@code self-check} runs the parsing and the bars on made-up lines.
 */
public final class MemoryPerRow {

    private MemoryPerRow() {}

    private static final Executor INLINE = Runnable::run;

    public static void main(String[] args) throws Exception {
        String mode = args.length == 0 ? "" : args[0];
        switch (mode) {
            case "graph" -> graph(Integer.parseInt(args[1]), Integer.parseInt(args[2]));
            case "tier" -> tier(Integer.parseInt(args[1]), Integer.parseInt(args[2]));
            case "build" -> build(Integer.parseInt(args[1]), Integer.parseInt(args[2]), Path.of(args[3]));
            case "layout" -> layout(Integer.parseInt(args[1]), Integer.parseInt(args[2]), args[3], Path.of(args[4]));
            case "check" -> System.exit(check(Path.of(args[1]), Path.of(args[2]), Path.of(args[3])));
            case "check-layout" -> {
                List<Path> files = new ArrayList<>();
                for (int i = 2; i < args.length; i++) files.add(Path.of(args[i]));
                System.exit(checkLayout(Path.of(args[1]), files));
            }
            case "self-check" -> System.exit(selfCheck());
            default -> {
                System.err.println(
                    "use: graph DIM ROWS | tier DIM ROWS | build DIM ROWS DIR | layout DIM ROWS MODE DIR | check BARS SHIPPED CHANGED | check-layout BARS FILE... | self-check"
                );
                System.exit(2);
            }
        }
    }

    // ---------------------------------------------------------------- the cases

    /** one unit vector of row i, the same in every run */
    static float[] vector(int dim, int i) {
        SplittableRandom r = new SplittableRandom(1_000_003L * (i + 1));
        float[] v = new float[dim];
        double n = 0;
        for (int d = 0; d < dim; d++) {
            v[d] = (float) r.nextGaussian();
            n += (double) v[d] * v[d];
        }
        float s = (float) (1 / Math.sqrt(n));
        for (int d = 0; d < dim; d++) v[d] *= s;
        return v;
    }

    static long usedHeap() {
        for (int i = 0; i < 3; i++) System.gc();
        return ManagementFactory.getMemoryMXBean().getHeapMemoryUsage().getUsed();
    }

    static long mappedBytes() {
        for (BufferPoolMXBean pool : ManagementFactory.getPlatformMXBeans(BufferPoolMXBean.class)) {
            if (pool.getName().equals("mapped")) return pool.getMemoryUsed();
        }
        return 0;
    }

    private static void graph(int dim, int rows) {
        // the classes are loaded before the first count, by a graph of 3 rows that is closed
        try (GraphIndex warm = new GraphIndex(dim, Metric.COSINE)) {
            for (int i = 0; i < 3; i++) warm.add(i, vector(dim, i));
        }
        long before = usedHeap();
        GraphIndex g = new GraphIndex(dim, Metric.COSINE);
        for (int i = 0; i < rows; i++) g.add(i, vector(dim, i));
        long used = usedHeap() - before;
        line("graph", dim, rows, g.bytesHeld(), used);
        Reference.reachabilityFence(g);
        g.close();
    }

    private static void tier(int dim, int rows) {
        TieredIndex.Config cfg = TieredIndex.Config.defaults();
        HostEnv env = inline(Long.MAX_VALUE);
        try (TieredIndex warm = new TieredIndex(dim, Metric.COSINE, cfg, env)) {
            for (int i = 0; i < 3; i++) warm.add(i, vector(dim, i));
        }
        long before = usedHeap();
        TieredIndex t = new TieredIndex(dim, Metric.COSINE, cfg, env);
        for (int i = 0; i < rows; i++) t.add(i, vector(dim, i));
        t.maintain();
        long used = usedHeap() - before;
        line("tier", dim, rows, t.bytesHeld(), used);
        Reference.reachabilityFence(t);
        t.close();
    }

    private static void line(String kind, int dim, int rows, long held, long heap) {
        System.out.println(
            "MEMROW kind=" +
                kind +
                " chunk=" +
                GraphIndex.CHUNK +
                " dim=" +
                dim +
                " rows=" +
                rows +
                " bytesHeld=" +
                held +
                " bytesHeldPerRow=" +
                held / rows +
                " heapBytes=" +
                heap +
                " heapBytesPerRow=" +
                heap / rows +
                " java=" +
                Runtime.version().feature()
        );
    }

    private static HostEnv inline(long budget) {
        return new HostEnv() {
            @Override
            public Executor executor() {
                return INLINE;
            }

            @Override
            public Permit acquireBuild(BuildKind kind, long estimatedPeakBytes) {
                return () -> {};
            }

            @Override
            public long memoryBudgetBytes() {
                return budget;
            }
        };
    }

    /** a pool for the parallel part of a build, which a host gives the tier as its executor */
    private static final class Pool implements Executor, AutoCloseable {

        final java.util.concurrent.ExecutorService pool;

        Pool(int threads) {
            pool = java.util.concurrent.Executors.newFixedThreadPool(threads, r -> {
                Thread t = new Thread(r, "host");
                t.setDaemon(true);
                return t;
            });
        }

        @Override
        public void execute(Runnable r) {
            pool.execute(r);
        }

        @Override
        public void close() {
            pool.shutdownNow();
        }
    }

    /** {@code build DIM ROWS DIR}: one rebuild of ROWS rows with the library's defaults, a checkpoint in DIR, and the line of what it took */
    private static void build(int dim, int rows, Path dir) throws IOException {
        TieredIndex.Config cfg = TieredIndex.Config.defaults();
        int threads = Math.max(1, Runtime.getRuntime().availableProcessors() - 1);
        try (Pool pool = new Pool(threads)) {
            HostEnv env = new HostEnv() {
                @Override
                public Executor executor() {
                    return pool;
                }

                @Override
                public Permit acquireBuild(BuildKind kind, long estimatedPeakBytes) {
                    return () -> {};
                }
            };
            TieredIndex t = new TieredIndex(dim, Metric.COSINE, cfg, env);
            t.rebuildFrom(() ->
                new java.util.Iterator<TieredIndex.IdVector>() {
                    int next;

                    @Override
                    public boolean hasNext() {
                        return next < rows;
                    }

                    @Override
                    public TieredIndex.IdVector next() {
                        int i = next++;
                        return new TieredIndex.IdVector(i, vector(dim, i));
                    }
                }
            );
            t.checkpoint(dir);
            System.out.println(
                "MEMBUILD dim=" +
                    dim +
                    " rows=" +
                    rows +
                    " live=" +
                    t.stats().live() +
                    " segments=" +
                    java.util.Arrays.toString(t.segmentSizes()).replace(" ", "") +
                    " threads=" +
                    threads +
                    " java=" +
                    Runtime.version().feature()
            );
            t.close();
        }
    }

    /**
     * {@code layout DIM ROWS MODE DIR}: opens the checkpoint of {@code build} in a JVM that has done nothing else, as a tier with one setting
     * of the library, and prints what it holds
     */
    private static void layout(int dim, int rows, String mode, Path dir) throws IOException {
        TieredIndex.Config base = TieredIndex.Config.defaults();
        int m = base.graph().M();
        int part = base.maxSegmentRows() == 0 ? 100_000 : Math.min(base.maxSegmentRows(), 100_000);
        // the two sizes that the library's own arithmetic compares: what the rows need as fp32 on the heap, and in the compact layout
        long needHeap = new Layout(base.graph().sq8(), false, base.graph().fp16()).tierBytes(rows, part, dim, m);
        long needCompact = Layout.compact(base.graph().fp16()).tierBytes(rows, part, dim, m);
        long budget;
        String expected;
        TieredIndex.Config cfg = base;
        switch (mode) {
            case "auto-room" -> {
                budget = needHeap + (needHeap >> 3);
                expected = "heap";
            }
            case "auto-tight" -> {
                // above what the compact layout needs and below what fp32 on the heap needs
                if (needCompact >= needHeap) throw new IllegalStateException("the compact layout does not need less than fp32 on the heap");
                budget = needCompact + (needHeap - needCompact) / 2;
                expected = "compact";
            }
            case "heap" -> {
                budget = Long.MAX_VALUE;
                expected = "heap";
                cfg = with(base, TieredIndex.VectorStorage.HEAP, false);
            }
            case "mapped" -> {
                budget = Long.MAX_VALUE;
                expected = "compact";
                cfg = with(base, TieredIndex.VectorStorage.MAPPED, true);
            }
            default -> throw new IllegalArgumentException("MODE is auto-room, auto-tight, heap, or mapped");
        }
        HostEnv env = inline(budget);
        // the classes of the library are loaded before the first count, by a tier of 3 rows that is closed
        try (TieredIndex warm = new TieredIndex(dim, Metric.COSINE, cfg, env)) {
            for (int i = 0; i < 3; i++) warm.add(i, vector(dim, i));
        }
        long before = usedHeap();
        TieredIndex t = TieredIndex.open(dir, cfg, env);
        t.maintain();
        t.awaitIdle(60_000);
        long used = usedHeap() - before;
        long mapped = mappedBytes();
        List<TieredIndex.SegmentLayout> segs = t.segmentLayouts();
        boolean allMapped = !segs.isEmpty() && segs.stream().allMatch(TieredIndex.SegmentLayout::mapped);
        boolean noneMapped = segs.stream().noneMatch(TieredIndex.SegmentLayout::mapped);
        String took = allMapped ? "compact" : noneMapped ? "heap" : "mixed";
        StringBuilder sb = new StringBuilder();
        for (TieredIndex.SegmentLayout s : segs)
            sb.append(s.rows())
                .append(s.mapped() ? "m" : "h")
                .append(s.sq8() ? "q" : "f")
                .append(',');
        System.out.println(
            "MEMLAYOUT mode=" +
                mode +
                " dim=" +
                dim +
                " rows=" +
                rows +
                " live=" +
                t.stats().live() +
                " budget=" +
                (budget == Long.MAX_VALUE ? "none" : budget) +
                " needHeap=" +
                needHeap +
                " needCompact=" +
                needCompact +
                " expected=" +
                expected +
                " took=" +
                took +
                " segments=" +
                sb +
                " bytesHeld=" +
                t.bytesHeld() +
                " bytesHeldPerRow=" +
                t.bytesHeld() / rows +
                " heapBytes=" +
                used +
                " heapBytesPerRow=" +
                used / rows +
                " mappedBytes=" +
                mapped +
                " mappedBytesPerRow=" +
                mapped / rows +
                " java=" +
                Runtime.version().feature()
        );
        Reference.reachabilityFence(t);
        t.close();
    }

    private static TieredIndex.Config with(TieredIndex.Config c, TieredIndex.VectorStorage storage, boolean sq8) {
        GraphIndex.Params p = c.graph();
        return new TieredIndex.Config(
            c.tailLimit(),
            c.tailAgeMs(),
            c.smallLimit(),
            c.maxSegments(),
            c.mergeFan(),
            c.deadFraction(),
            c.mergeRatePerSec(),
            c.hardTailFactor(),
            c.tailQuant(),
            new GraphIndex.Params(p.M(), p.efConstruction(), p.efSearch(), p.alpha(), sq8, p.seed(), p.outsideDraws(), p.fp16()),
            c.buildThreads(),
            c.splitBeam(),
            c.mergeTriggerRatio(),
            c.mergeMode(),
            storage,
            c.maxSegmentRows(),
            c.compactEfSearch()
        );
    }

    // ---------------------------------------------------------------- the bars

    /** the key=value words of a MEMROW or MEMLAYOUT line */
    static java.util.Map<String, String> words(String line) {
        java.util.Map<String, String> m = new java.util.LinkedHashMap<>();
        for (String w : line.split(" ")) {
            int eq = w.indexOf('=');
            if (eq > 0) m.put(w.substring(0, eq), w.substring(eq + 1));
        }
        return m;
    }

    static List<java.util.Map<String, String>> read(Path file, String tag) throws IOException {
        List<java.util.Map<String, String>> out = new ArrayList<>();
        for (String l : Files.readAllLines(file, StandardCharsets.UTF_8)) if (l.startsWith(tag + " ")) out.add(words(l));
        return out;
    }

    static Properties bars(Path file) throws IOException {
        Properties p = new Properties();
        try (InputStream in = Files.newInputStream(file)) {
            p.load(new InputStreamReader(in, StandardCharsets.UTF_8));
        }
        return p;
    }

    static double bar(Properties p, String key) {
        String v = p.getProperty(key);
        if (v == null) throw new IllegalArgumentException("the bars file has no key " + key);
        return Double.parseDouble(v.trim());
    }

    private static int failures;
    /** the self-check runs the checks on made-up lines and prints no CHECK line of them */
    private static boolean quiet;

    private static void check(String name, boolean ok, String detail) {
        if (!quiet) System.out.println("CHECK " + name + " " + detail + " status=" + (ok ? "PASS" : "FAIL"));
        if (!ok) failures++;
    }

    static java.util.Map<String, String> pick(List<java.util.Map<String, String>> rows, String kind, int dim, int n) {
        java.util.Map<String, String> found = null;
        for (java.util.Map<String, String> r : rows) {
            if (r.get("kind").equals(kind) && Integer.parseInt(r.get("dim")) == dim && Integer.parseInt(r.get("rows")) == n) {
                if (found != null) throw new IllegalStateException("two lines for " + kind + " " + dim + " " + n);
                found = r;
            }
        }
        if (found == null) throw new IllegalStateException("no line for " + kind + " dim=" + dim + " rows=" + n);
        return found;
    }

    static int check(Path barsFile, Path shippedFile, Path changedFile) throws IOException {
        failures = 0;
        Properties p = bars(barsFile);
        List<java.util.Map<String, String>> shipped = read(shippedFile, "MEMROW"),
            changed = read(changedFile, "MEMROW");
        int dim = (int) bar(p, "dim");
        String[] sizes = p.getProperty("rows").trim().split(",");
        long shippedChunk = Long.parseLong(shipped.get(0).get("chunk")),
            changedChunk = Long.parseLong(changed.get(0).get("chunk"));
        check(
            "chunks",
            shippedChunk == (long) bar(p, "shipped.chunk") && changedChunk == (long) bar(p, "changed.chunk"),
            "shipped=" + shippedChunk + " changed=" + changedChunk + " bars=" + (long) bar(p, "shipped.chunk") + "," + (long) bar(p, "changed.chunk")
        );
        for (String s : sizes) {
            int n = Integer.parseInt(s.trim());
            for (String kind : new String[] { "graph", "tier" }) {
                java.util.Map<String, String> a = pick(shipped, kind, dim, n);
                long held = Long.parseLong(a.get("bytesHeldPerRow"));
                double max = bar(p, "shipped." + kind + ".maxBytesHeldPerRow." + n);
                check("shipped-" + kind + "-" + n, held <= max, "bytesHeldPerRow=" + held + " bar<=" + (long) max);
                if (kind.equals("graph")) {
                    double heapOverHeld = (double) Long.parseLong(a.get("heapBytes")) / Long.parseLong(a.get("bytesHeld"));
                    check(
                        "honest-" + kind + "-" + n,
                        heapOverHeld >= bar(p, "heapOverHeld.min") && heapOverHeld <= bar(p, "heapOverHeld.max"),
                        "heapOverBytesHeld=" +
                            String.format(Locale.ROOT, "%.3f", heapOverHeld) +
                            " bar=" +
                            p.getProperty("heapOverHeld.min") +
                            ".." +
                            p.getProperty("heapOverHeld.max")
                    );
                }
            }
            // the tier does not hold a live graph while its rows are in the tail or in sealed graphs, so the constant does not change what it holds
            String t1 = pick(shipped, "tier", dim, n).get("bytesHeld"),
                t2 = pick(changed, "tier", dim, n).get("bytesHeld");
            check("tier-unchanged-" + n, t1.equals(t2), "bytesHeld=" + t1 + " and " + t2);
            long a = Long.parseLong(pick(shipped, "graph", dim, n).get("bytesHeld")),
                b = Long.parseLong(pick(changed, "graph", dim, n).get("bytesHeld"));
            double ratio = (double) b / a,
                max = bar(p, "changed.graph.maxOverShipped." + n);
            check("changed-over-shipped-" + n, ratio <= max, "bytesHeld=" + b + "/" + a + "=" + String.format(Locale.ROOT, "%.4f", ratio) + " bar<=" + max);
        }
        if (!quiet) System.out.println("MEMROW-SUMMARY failed=" + failures);
        return failures == 0 ? 0 : 1;
    }

    static int checkLayout(Path barsFile, List<Path> files) throws IOException {
        failures = 0;
        Properties p = bars(barsFile);
        List<java.util.Map<String, String>> all = new ArrayList<>();
        for (Path f : files) all.addAll(read(f, "MEMLAYOUT"));
        if (all.isEmpty()) throw new IllegalStateException("no MEMLAYOUT line");
        for (java.util.Map<String, String> r : all) {
            String name = r.get("mode") + "-" + r.get("dim");
            check(
                "layout-" + name,
                r.get("took").equals(r.get("expected")),
                "took=" + r.get("took") + " expected=" + r.get("expected") + " segments=" + r.get("segments")
            );
            check("live-" + name, r.get("live").equals(r.get("rows")), "live=" + r.get("live") + " rows=" + r.get("rows"));
            long rows = Long.parseLong(r.get("rows")),
                dim = Long.parseLong(r.get("dim"));
            double heapPerRow = Double.parseDouble(r.get("heapBytesPerRow"));
            // a layout holds its vectors in the heap or in the file, never in both: the fp32 bytes of a row are 4 * dim
            if (r.get("took").equals("compact")) {
                double max = bar(p, "compact.maxHeapPerRowOverFp32") * 4 * dim;
                check("compact-heap-" + name, heapPerRow <= max, "heapBytesPerRow=" + (long) heapPerRow + " bar<=" + (long) max);
                double mapped = Double.parseDouble(r.get("mappedBytesPerRow"));
                check(
                    "compact-mapped-" + name,
                    mapped >= bar(p, "compact.minMappedPerRowOverFp32") * 4 * dim,
                    "mappedBytesPerRow=" + (long) mapped + " fp32=" + 4 * dim
                );
            } else if (r.get("mode").equals("auto-room") || r.get("mode").equals("heap")) {
                double min = bar(p, "heap.minHeapPerRowOverFp32") * 4 * dim;
                check("heap-heap-" + name, heapPerRow >= min, "heapBytesPerRow=" + (long) heapPerRow + " bar>=" + (long) min);
                check("heap-mapped-" + name, Long.parseLong(r.get("mappedBytes")) == 0, "mappedBytes=" + r.get("mappedBytes"));
            }
            if (rows < 1) throw new IllegalStateException("no rows");
        }
        System.out.println("MEMLAYOUT-SUMMARY failed=" + failures);
        return failures == 0 ? 0 : 1;
    }

    // ---------------------------------------------------------------- the check of the program

    private static int selfCheck() throws IOException {
        int bad = 0;
        quiet = true;
        // the vectors are the same in every run and have unit length
        float[] a = vector(8, 5),
            b = vector(8, 5),
            c = vector(8, 6);
        double n = 0;
        for (float x : a) n += (double) x * x;
        if (!java.util.Arrays.equals(a, b) || java.util.Arrays.equals(a, c) || Math.abs(n - 1) > 1e-5) {
            System.out.println("SELF-CHECK vectors FAIL");
            bad++;
        }
        // a line is read back, and a bars file with one number too low is refused
        Path dir = Files.createTempDirectory("memory-per-row-self");
        try {
            String bars =
                "dim=4\nrows=10\nshipped.chunk=1024\nchanged.chunk=64\nheapOverHeld.min=0.5\nheapOverHeld.max=2\n" +
                "shipped.graph.maxBytesHeldPerRow.10=1000\nshipped.tier.maxBytesHeldPerRow.10=1000\nchanged.graph.maxOverShipped.10=0.5\n";
            String ship =
                "MEMROW kind=graph chunk=1024 dim=4 rows=10 bytesHeld=9000 bytesHeldPerRow=900 heapBytes=9100 heapBytesPerRow=910 java=21\n" +
                "MEMROW kind=tier chunk=1024 dim=4 rows=10 bytesHeld=9000 bytesHeldPerRow=900 heapBytes=9100 heapBytesPerRow=910 java=21\n";
            String chg =
                "MEMROW kind=graph chunk=64 dim=4 rows=10 bytesHeld=3000 bytesHeldPerRow=300 heapBytes=3100 heapBytesPerRow=310 java=21\n" +
                "MEMROW kind=tier chunk=64 dim=4 rows=10 bytesHeld=9000 bytesHeldPerRow=900 heapBytes=9100 heapBytesPerRow=910 java=21\n";
            Files.writeString(dir.resolve("bars"), bars);
            Files.writeString(dir.resolve("ship"), ship);
            Files.writeString(dir.resolve("chg"), chg);
            if (check(dir.resolve("bars"), dir.resolve("ship"), dir.resolve("chg")) != 0) {
                System.out.println("SELF-CHECK passing lines FAIL");
                bad++;
            }
            Files.writeString(dir.resolve("bars"), bars.replace("changed.graph.maxOverShipped.10=0.5", "changed.graph.maxOverShipped.10=0.2"));
            if (check(dir.resolve("bars"), dir.resolve("ship"), dir.resolve("chg")) != 1) {
                System.out.println("SELF-CHECK a missed bar FAIL");
                bad++;
            }
            Files.writeString(dir.resolve("bars"), bars.replace("shipped.chunk=1024", "shipped.chunk=2048"));
            if (check(dir.resolve("bars"), dir.resolve("ship"), dir.resolve("chg")) != 1) {
                System.out.println("SELF-CHECK a wrong chunk FAIL");
                bad++;
            }
        } finally {
            try (var walk = Files.walk(dir)) {
                walk.sorted(Comparator.reverseOrder()).forEach(q -> q.toFile().delete());
            }
        }
        quiet = false;
        System.out.println("SELF-CHECK " + (bad == 0 ? "OK" : "FAILED"));
        return bad == 0 ? 0 : 1;
    }
}
