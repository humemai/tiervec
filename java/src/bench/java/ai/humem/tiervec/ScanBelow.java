package ai.humem.tiervec;

import java.io.IOException;
import java.io.PrintWriter;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.Arrays;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.function.LongPredicate;
import java.util.stream.IntStream;

/**
 * The Java half of issue #298: times {@code filterScanBelow} 0 against 0.02, and 0 again as an A/A arm, with the filters of the Rust check
 * of issue #280 ({@code rust/examples/scan_below.rs}), on the graphs and tiers that {@code results/12/below/prep.sh} built. It takes the
 * options of the Rust program and writes its output format, so that one analysis reads both. It changes nothing in the library. The rules
 * and how a run is read are in {@code results/298/README.md}.
 *
 * <pre>
 * java --add-modules jdk.incubator.vector -cp CLASSES ai.humem.tiervec.ScanBelow --index PATH --data DIR --metric l2|dot --rows N
 *     --round R --label L --out FILE [--dim D] [--queries 100] [--passes 2] [--shares 0.001,0.01,0.02,0.05,0.5]
 *     [--kinds random,positive,negative] [--seed 1] [--below 0.02] [--warmup 2] [--walk-first 0]
 * </pre>
 *
 * <p>{@code --index} is a segment file (one sealed graph) or the directory of a tier's checkpoint. {@code --data} is a directory of
 * {@link RealData}; its first {@code --rows} vectors are the rows of the index, and {@code --dim} below the set's dimension cuts a cosine set
 * and scales it to length 1 again, as {@code FilterRange --dim} did when the graphs were built. {@code --metric} must name the set's metric.
 *
 * <p>Filters, per query and share, {@code m = round(share * rows)} allowed rows: {@code random} draws them with the generator and the seeds
 * of the Rust program (the same rows); {@code positive} allows the {@code m} rows nearest the query and {@code negative} the {@code m}
 * farthest, by an exact scan in float (ties by id). The filter is a lookup in an array that counts its calls, and gives no count hint.
 *
 * <p>Before the first cell, every arm searches every query with the first and the last share of each kind, {@code --warmup} times, so that
 * the JIT has compiled both plans; none of it is counted. Then per cell (kind and share): one pass of arm A that is not counted, and
 * {@code --passes} passes in which every arm searches every query, the order of the arms turning with the round and the pass ({@code ABZ},
 * rotated, reversed on odd turns). Each line of the output is one cell, arm, and pass: the per-search p50, mean, and p95 in microseconds,
 * recall@10 against the exact top 10 of the allowed rows, the share of searches that asked the filter about every row, and the filter calls
 * per search. A hit that the filter does not allow stops the program with exit 1; a wrong option exits 2.
 *
 * <p>Every pass sets walk first for its arm. With {@code --walk-first 0}, the default here, arm B takes the sample before the walk, the plan
 * that {@code results/298} timed. With {@code --walk-first 1}, arm B walks first ({@link FilterPlan#walkFirst}, issue #298,
 * {@code results/298w}): the sample and the scan wait for a walk that has not ended. That is the library's default since #298.
 */
public final class ScanBelow {

    private static final int K = 10,
        EF = 100;
    private static final List<String> KINDS = List.of("random", "positive", "negative");

    private ScanBelow() {}

    /** a filtered search of what is measured, one graph or a tier, with the scan-first threshold of the arm */
    private interface Index {
        Hit[] search(float[] q, LongPredicate allow, double scanBelow);
    }

    /** the filter of one query: a lookup in an array that counts its calls */
    private static final class Counting implements LongPredicate {

        final boolean[] ok;
        long calls;

        Counting(boolean[] ok) {
            this.ok = ok;
        }

        @Override
        public boolean test(long id) {
            calls++;
            return ok[(int) id];
        }
    }

    private record Arm(String name, double below, boolean walkFirst) {}

    /** the filters of one cell, one per query, and the exact top K of the allowed rows of each query */
    private record Cell(String kind, double share, int m, Counting[] filters, long[][] truth) {}

    public static void main(String[] args) throws IOException {
        Map<String, String> o = new LinkedHashMap<>();
        String[][] defaults = {
            { "index", "" },
            { "data", "" },
            { "metric", "" },
            { "rows", "0" },
            { "dim", "0" },
            { "queries", "100" },
            { "passes", "2" },
            { "shares", "0.001,0.01,0.02,0.05,0.5" },
            { "kinds", "random,positive,negative" },
            { "seed", "1" },
            { "below", "0.02" },
            { "round", "1" },
            { "label", "" },
            { "out", "" },
            { "warmup", "2" },
            { "walk-first", "0" }
        };
        for (String[] kv : defaults) o.put(kv[0], kv[1]);
        for (int i = 0; i < args.length; i += 2) {
            String name = args[i].startsWith("--") ? args[i].substring(2) : "";
            if (!o.containsKey(name) || i + 1 >= args.length) {
                System.err.println("scan_below: unknown option or missing value: " + args[i]);
                System.exit(2);
            }
            o.put(name, args[i + 1]);
        }
        int code;
        try {
            code = run(o);
        } catch (IllegalStateException e) {
            System.err.println("scan_below: " + e.getMessage());
            code = 1;
        }
        System.exit(code);
    }

    private static int usage(String what) {
        System.err.println("scan_below: " + what);
        return 2;
    }

    private static int run(Map<String, String> o) throws IOException {
        long started = System.nanoTime();
        int rows, dim, nq, passes, round, warmup;
        long seed;
        double below;
        double[] shares;
        try {
            rows = Integer.parseInt(o.get("rows"));
            dim = Integer.parseInt(o.get("dim"));
            nq = Integer.parseInt(o.get("queries"));
            passes = Integer.parseInt(o.get("passes"));
            round = Integer.parseInt(o.get("round"));
            warmup = Integer.parseInt(o.get("warmup"));
            seed = Long.parseLong(o.get("seed"));
            below = Double.parseDouble(o.get("below"));
            shares = Arrays.stream(o.get("shares").split(",")).mapToDouble(Double::parseDouble).toArray();
        } catch (NumberFormatException e) {
            return usage("a number option is not a number: " + e.getMessage());
        }
        String[] kinds = o.get("kinds").split(",");
        String metricName = o.get("metric"),
            label = o.get("label");
        if (o.get("index").isEmpty() || o.get("data").isEmpty() || o.get("out").isEmpty() || label.isEmpty() || rows < 1) {
            return usage("--index, --data, --rows, --label and --out are required");
        }
        if (
            passes < 1 ||
            nq < 1 ||
            round < 0 ||
            warmup < 0 ||
            dim < 0 ||
            !(below >= 0 && below <= 1) ||
            Arrays.stream(shares).anyMatch(x -> !(x > 0 && x <= 1)) ||
            !KINDS.containsAll(List.of(kinds)) ||
            !(metricName.equals("l2") || metricName.equals("dot"))
        ) {
            return usage(
                "--passes and --queries are at least 1, --shares above 0 and at most 1, --below from 0 to 1, --kinds of " + KINDS + ", --metric l2 or dot"
            );
        }
        RealData set = RealData.open(Path.of(o.get("data")));
        Metric metric = set.metric();
        if ((metric == Metric.L2) != metricName.equals("l2")) return usage("--metric " + metricName + " for a set of the metric " + metric);
        if (rows > set.count || nq > set.queries) return usage(rows + " rows and " + nq + " queries asked, the set holds " + set.count + " and " + set.queries);
        float[][] data = set.readVectors(rows),
            asked = set.readQueries(nq);
        if (dim != 0 && dim != set.dim) {
            if (dim > set.dim || metric != Metric.COSINE) return usage("--dim cuts a cosine set only, to fewer dimensions than " + set.dim);
            cut(data, dim);
            cut(asked, dim);
        }
        int d = data[0].length;
        System.out.println(
            "RUN label=" +
                label +
                " round=" +
                round +
                " jdk=" +
                System.getProperty("java.runtime.version") +
                " vm=" +
                System.getProperty("java.vm.name") +
                " kernels=" +
                (Kernels.VECTOR ? "vector" : "scalar") +
                " lanes=" +
                Kern.lanes() +
                " processors=" +
                Runtime.getRuntime().availableProcessors() +
                " maxHeapMiB=" +
                (Runtime.getRuntime().maxMemory() >> 20)
        );
        System.out.println("DATASET " + set.describe() + " rows=" + rows + " dim=" + d);

        String wf = o.get("walk-first");
        if (!wf.equals("0") && !wf.equals("1")) return usage("--walk-first is 0 or 1");
        boolean walkFirst = wf.equals("1");
        System.out.println("ARMS A=0 B=" + below + (walkFirst ? " walk-first" : "") + " Z=0");
        long t = System.nanoTime();
        Path p = Path.of(o.get("index"));
        Index index;
        TieredIndex tier = null;
        if (Files.isDirectory(p)) {
            // the configuration of FilterRange when it built the tier: no seal by size or age, no merge, one build thread
            TieredIndex.Config cfg = new TieredIndex.Config(rows + 1, 0L, 1000, 8, 4, 0.3, 0, 4, Quant.NONE, GraphIndex.Params.defaults(), 1);
            TieredIndex many = TieredIndex.open(p, cfg);
            TieredIndex.Stats st = many.stats();
            if (many.dim() != d || st.tailSize() != 0 || st.segments() < 1) {
                many.close();
                throw new IllegalStateException(
                    p + " holds " + st.segments() + " segments of dimension " + many.dim() + " and " + st.tailSize() + " rows in the tail"
                );
            }
            System.out.println("INDEX tier=" + p + " segments=" + st.segments() + " tail=" + st.tailSize() + " bytesHeld=" + st.bytesHeld());
            tier = many;
            index = (q, allow, scanBelow) -> {
                many.filterScanBelow(scanBelow);
                return many.search(q, K, allow, EF);
            };
        } else {
            SealedGraph one = SealedGraph.load(p);
            if (one.size() != rows || one.dim != d || one.metric != metric) {
                throw new IllegalStateException(p + " holds " + one.size() + " rows of dimension " + one.dim + " and the metric " + one.metric);
            }
            System.out.println("INDEX graph=" + p + " rows=" + one.size() + " M=" + one.params.M() + " bytesHeld=" + one.bytesHeld());
            index = (q, allow, scanBelow) -> one.search(q, K, allow, EF, scanBelow);
        }
        long loadMs = (System.nanoTime() - t) / 1_000_000;

        // the exact ranking of every row per query, best first
        t = System.nanoTime();
        int[][] order = rankings(asked, data, metric == Metric.L2);
        long exactMs = (System.nanoTime() - t) / 1_000_000;
        data = null;

        Arm[] arms = { new Arm("A", 0.0, false), new Arm("B", below, walkFirst), new Arm("Z", 0.0, false) };
        for (int w = 0; w < warmup; w++) {
            for (int ki = 0; ki < kinds.length; ki++) {
                for (int si : new int[] { 0, shares.length - 1 }) {
                    Cell c = cell(kinds[ki], ki, si, shares[si], rows, order, seed);
                    for (Arm arm : arms) pass(index, c, arm, asked, rows, null, null, 0);
                }
            }
        }
        int cells = 0;
        try (PrintWriter out = new PrintWriter(Files.newBufferedWriter(Path.of(o.get("out")), StandardCharsets.UTF_8))) {
            out.println("label\tround\trows\tkind\tshare\tallowed\tarm\tpass\tp50_us\tmean_us\tp95_us\trecall\tscanned\tcalls_per_search");
            for (int ki = 0; ki < kinds.length; ki++) {
                for (int si = 0; si < shares.length; si++) {
                    Cell c = cell(kinds[ki], ki, si, shares[si], rows, order, seed);
                    String head = label + "\t" + round + "\t" + rows + "\t" + kinds[ki] + "\t" + shares[si] + "\t" + c.m();
                    pass(index, c, arms[0], asked, rows, null, null, 0);
                    for (int pass = 1; pass <= passes; pass++) {
                        int turn = round + pass;
                        Arm[] turned = new Arm[arms.length];
                        for (int i = 0; i < arms.length; i++) turned[i] = arms[(i + turn) % arms.length];
                        if (turn % 2 == 1) java.util.Collections.reverse(Arrays.asList(turned));
                        for (Arm arm : turned) pass(index, c, arm, asked, rows, out, head, pass);
                    }
                    cells++;
                }
            }
            if (out.checkError()) throw new IllegalStateException("writing " + o.get("out") + " failed");
        } finally {
            if (tier != null) tier.close();
        }
        System.out.println(
            "DONE label=" +
                label +
                " round=" +
                round +
                " rows=" +
                rows +
                " dim=" +
                d +
                " cells=" +
                cells +
                " load_ms=" +
                loadMs +
                " exact_ms=" +
                exactMs +
                " wall_ms=" +
                (System.nanoTime() - started) / 1_000_000
        );
        return 0;
    }

    private static void cut(float[][] v, int dim) {
        for (int i = 0; i < v.length; i++) {
            v[i] = Arrays.copyOf(v[i], dim);
            Bench.Gen.norm(v[i]);
        }
    }

    /** per query, the rows from the nearest to the farthest: the similarity of the Rust program in float, ties by id */
    private static int[][] rankings(float[][] asked, float[][] data, boolean l2) {
        int[][] order = new int[asked.length][];
        IntStream.range(0, asked.length)
            .parallel()
            .forEach(i -> {
                float[] q = asked[i];
                long[] keys = new long[data.length];
                for (int r = 0; r < data.length; r++) {
                    float[] x = data[r];
                    float s = 0;
                    if (l2) {
                        for (int j = 0; j < q.length; j++) {
                            float e = q[j] - x[j];
                            s += e * e;
                        }
                        s = -s;
                    } else {
                        for (int j = 0; j < q.length; j++) s += q[j] * x[j];
                    }
                    int b = Float.floatToRawIntBits(s);
                    b ^= (b >> 31) & 0x7fffffff; // an int in the order of the floats (Rust's total_cmp)
                    keys[r] = ((long) ~b << 32) | r; // ascending: the highest similarity first, then the lower id
                }
                Arrays.sort(keys);
                int[] rank = new int[data.length];
                for (int r = 0; r < keys.length; r++) rank[r] = (int) keys[r];
                order[i] = rank;
            });
        return order;
    }

    /** the filters of a cell; {@code ki} and {@code si} are the positions of the kind and the share in their lists, which seed the draw */
    private static Cell cell(String kind, int ki, int si, double share, int n, int[][] order, long seed) {
        int m = (int) Math.min(n, Math.max(1, Math.round(share * n)));
        Counting[] filters = new Counting[order.length];
        long[][] truth = new long[order.length][];
        for (int qi = 0; qi < order.length; qi++) {
            boolean[] ok = new boolean[n];
            int[] rank = order[qi];
            switch (kind) {
                case "positive" -> {
                    for (int r = 0; r < m; r++) ok[rank[r]] = true;
                }
                case "negative" -> {
                    for (int r = n - m; r < n; r++) ok[rank[r]] = true;
                }
                default -> {
                    // splitmix64 as in the Rust program, with its seed per kind, share, and query: the same rows
                    long state = seed ^ ((long) ki << 48) ^ ((long) si << 32) ^ qi;
                    for (int left = m; left > 0; ) {
                        int r = (int) Long.remainderUnsigned(Bench.mix(state), n);
                        state += 0x9E3779B97F4A7C15L;
                        if (!ok[r]) {
                            ok[r] = true;
                            left--;
                        }
                    }
                }
            }
            long[] top = new long[Math.min(K, m)];
            for (int r = 0, found = 0; found < top.length; r++) if (ok[rank[r]]) top[found++] = rank[r];
            filters[qi] = new Counting(ok);
            truth[qi] = top;
        }
        return new Cell(kind, share, m, filters, truth);
    }

    /** one pass of an arm over every query; with {@code out}, one line of the output */
    private static void pass(Index index, Cell c, Arm arm, float[][] asked, int n, PrintWriter out, String head, int pass) {
        int nq = asked.length,
            scanned = 0;
        FilterPlan.walkFirst = arm.walkFirst();
        long[] ns = new long[nq];
        long calls = 0;
        double recall = 0;
        for (int qi = 0; qi < nq; qi++) {
            Counting f = c.filters()[qi];
            f.calls = 0;
            long t0 = System.nanoTime();
            Hit[] hits = index.search(asked[qi], f, arm.below());
            ns[qi] = System.nanoTime() - t0;
            long[] want = c.truth()[qi];
            int found = 0;
            for (Hit h : hits) {
                if (!f.ok[(int) h.id()]) {
                    throw new IllegalStateException(
                        "arm " + arm.name() + " returned a row that the filter does not allow (" + c.kind() + " " + c.share() + ")"
                    );
                }
                for (long id : want) {
                    if (id == h.id()) {
                        found++;
                        break;
                    }
                }
            }
            recall += want.length == 0 ? 1.0 : (double) found / want.length;
            calls += f.calls;
            if (f.calls >= n) scanned++;
        }
        if (out == null) return;
        double mean = Arrays.stream(ns).asDoubleStream().sum() / nq / 1e3;
        Arrays.sort(ns);
        out.println(
            String.format(
                Locale.ROOT,
                "%s\t%s\t%d\t%.3f\t%.3f\t%.3f\t%.4f\t%.4f\t%.1f",
                head,
                arm.name(),
                pass,
                quantile(ns, 0.5) / 1e3,
                mean,
                quantile(ns, 0.95) / 1e3,
                recall / nq,
                (double) scanned / nq,
                (double) calls / nq
            )
        );
    }

    /** the quantile of the Rust program: the value at the rounded position */
    private static double quantile(long[] sorted, double q) {
        return sorted[(int) Math.round((sorted.length - 1) * q)];
    }
}
