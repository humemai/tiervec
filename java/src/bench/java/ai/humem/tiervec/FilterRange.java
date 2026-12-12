package ai.humem.tiervec;

import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.time.Instant;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.HashSet;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.SplittableRandom;
import java.util.function.LongPredicate;
import java.util.stream.IntStream;

/**
 * The filter range screen (docs/SCREEN-IDEAS.md, "The filter range screen", idea S19, issue #12): one sealed graph of a real embedding set,
 * searched with filters over a range of allowed shares that are random, or correlated positively or negatively with the query, by the shipped
 * walk, the shipped scan-first plan ({@code filterScanBelow} 1) and the shipped plan for a filter with a count ({@link SizedIdFilter}). It
 * changes nothing in the library.
 *
 * <p>With {@code --passes 0}, the default, nothing is timed: it reports recall against a brute force scan of the allowed rows, distance
 * computations, those computed before a scan, filter calls and how often a scan answered, and it needs the copy of the library that
 * scripts/instrument_distances.py makes. With {@code --passes} above 0 it reports latency per search instead, and it refuses that copy.
 *
 * <p>A timed run has a fourth arm, {@code below}, the search with {@code filterScanBelow} at the value of {@code --below}, and it can search a
 * {@link TieredIndex} of {@code --segments} equal sealed segments (rows in the order of their ids, an empty tail) in place of one graph. It
 * also reports, from one more pass per cell that is not timed, how often a segment was scanned from the start and how often it ended in a scan.
 *
 * <p>Options, each with a value: {@code --seed}, {@code --data} (a directory of {@link RealData}; empty: generated vectors), {@code --rows},
 * {@code --dim} (0: the dimension of the data, 128 for generated vectors; below the dimension of a cosine set: the first coordinates, scaled to
 * length 1 again), {@code --clusters}, {@code --queries}, {@code --shares}, {@code --kinds}, {@code --arms}, {@code --passes}, {@code --graph}
 * (a segment file, or with more than one segment the directory of a checkpoint: read when it exists, else written after the build),
 * {@code --build-only} (true: stop after the graph), {@code --below}, {@code --segments}, {@code --walk-first}, {@code --out}.
 *
 * <p>{@code --walk-first} is 0 by default: the arms {@code scanfirst} and {@code below} take the sample before the walk, the plan that
 * results/12 measured. With 1 they walk first ({@link FilterPlan#walkFirst}, the library's default since issue #298, results/298w).
 */
public final class FilterRange {

    private static final String SHARES = "0.5,0.3,0.2,0.1,0.05,0.03,0.02,0.01,0.005,0.002,0.001";
    private static final List<String> KINDS = List.of("random", "positive", "negative");
    private static final List<String> ARMS = List.of("walk", "scanfirst", "hint", "below");
    private static final int K = 10,
        EF = 100,
        NEIGHBOURS = 100,
        ITERATIONS = 5;

    /** a filtered search of what is measured, one graph or a tier, with the scan-first threshold of the arm */
    private interface Index {
        Hit[] search(float[] q, LongPredicate allow, double scanBelow);
    }

    private int segments = 1;
    private double below;

    private final List<String> lines = new ArrayList<>();
    private final List<String> table = new ArrayList<>();
    private int failures;

    private Metric metric;
    private float[][] data, asked, centres, sims;
    private int[][] members, nearest;
    private int rows, queries;
    private long seed;

    private void line(String s) {
        System.out.println(s);
        lines.add(s);
    }

    private void fail(String what) {
        if (failures++ < 20) line("FAILURE " + what);
    }

    public static void main(String[] args) throws IOException {
        Map<String, String> o = new LinkedHashMap<>();
        o.put("seed", "1");
        o.put("data", "");
        o.put("rows", "100000");
        o.put("dim", "0");
        o.put("clusters", "8");
        o.put("queries", "500");
        o.put("shares", SHARES);
        o.put("kinds", String.join(",", KINDS));
        o.put("arms", "walk,scanfirst,hint");
        o.put("passes", "0");
        o.put("graph", "");
        o.put("build-only", "false");
        o.put("below", "0.02");
        o.put("segments", "1");
        o.put("walk-first", "0");
        o.put("out", "target/filter-range/out");
        for (int i = 0; i < args.length; i += 2) {
            String name = args[i].startsWith("--") ? args[i].substring(2) : "";
            if (!o.containsKey(name) || i + 1 >= args.length) {
                System.err.println("unknown option or missing value: " + args[i]);
                System.exit(2);
            }
            o.put(name, args[i + 1]);
        }
        FilterRange run = new FilterRange();
        int code = run.run(o);
        if (code == 0) {
            Path out = Path.of(o.get("out"));
            Files.createDirectories(out);
            Files.write(out.resolve("result.txt"), run.lines);
            if (!run.table.isEmpty()) Files.write(out.resolve(Integer.parseInt(o.get("passes")) > 0 ? "timed.tsv" : "filter.tsv"), run.table);
            code = run.failures == 0 ? 0 : 1;
        }
        System.exit(code);
    }

    private int run(Map<String, String> o) throws IOException {
        seed = Long.parseLong(o.get("seed"));
        rows = Integer.parseInt(o.get("rows"));
        queries = Integer.parseInt(o.get("queries"));
        int dim = Integer.parseInt(o.get("dim")),
            clusters = Integer.parseInt(o.get("clusters")),
            passes = Integer.parseInt(o.get("passes"));
        boolean buildOnly = Boolean.parseBoolean(o.get("build-only"));
        double[] shares = Arrays.stream(o.get("shares").split(",")).mapToDouble(Double::parseDouble).toArray();
        String[] kinds = o.get("kinds").split(","),
            arms = o.get("arms").split(",");
        // a walk that scans is told by its filter calls, as in FilterScreen: the rows must be more than a walk can ask about
        if (rows <= Math.max(50 * EF, rows / 20) + 1000 || clusters < 2 || queries < 1 || passes < 0) {
            System.err.println("needs more than " + (50 * EF + 1000) + " rows, at least 2 clusters, a query and --passes of 0 or more");
            return 2;
        }
        if (Arrays.stream(shares).anyMatch(x -> !(x > 0 && x <= 1)) || !KINDS.containsAll(List.of(kinds)) || !ARMS.containsAll(List.of(arms))) {
            System.err.println("--shares are above 0 and at most 1, --kinds are of " + KINDS + " and --arms of " + ARMS);
            return 2;
        }
        segments = Integer.parseInt(o.get("segments"));
        below = Double.parseDouble(o.get("below"));
        if (segments < 1 || rows % segments != 0 || !(below >= 0 && below <= 1)) {
            System.err.println("--segments is at least 1 and divides --rows, and --below is from 0 to 1");
            return 2;
        }
        if (!o.get("walk-first").equals("0") && !o.get("walk-first").equals("1")) {
            System.err.println("--walk-first is 0 or 1");
            return 2;
        }
        FilterPlan.walkFirst = o.get("walk-first").equals("1"); // 0: the plan of results/12, the sample before the walk
        if (passes == 0 && (segments > 1 || List.of(arms).contains("below"))) {
            System.err.println("--segments above 1 and the arm below are for timed runs");
            return 2;
        }
        if (!buildOnly && DistanceCount.active() != (passes == 0)) {
            System.err.println(
                passes == 0
                    ? "counts need the copy of the library that scripts/instrument_distances.py makes"
                    : "a timed run needs the library as it ships, not the copy that counts distances"
            );
            return 2;
        }
        line("FILTER-RANGE format=1");
        String commit = Bench.sh("git", "rev-parse", "HEAD");
        line(
            "RUN started=" +
                Instant.now() +
                " commit=" +
                (commit == null ? "unknown" : commit) +
                " jdk=" +
                System.getProperty("java.runtime.version") +
                " arch=" +
                System.getProperty("os.arch") +
                " kernels=" +
                (Kernels.VECTOR ? "vector" : "scalar") +
                " lanes=" +
                Kern.lanes()
        );
        line("OPTIONS " + o + " k=" + K + " ef=" + EF);
        String name = load(o.get("data"), dim, clusters);
        dim = data[0].length;

        Path file = o.get("graph").isEmpty() ? null : Path.of(o.get("graph"));
        SealedGraph graph = null;
        TieredIndex tier = null;
        if (segments > 1) {
            tier = tier(file);
            line(
                "TIER data=" +
                    name +
                    " metric=" +
                    metric +
                    " rows=" +
                    rows +
                    " dim=" +
                    dim +
                    " segments=" +
                    tier.stats().segments() +
                    " rowsPerSegment=" +
                    rows / segments +
                    " tail=" +
                    tier.stats().tailSize() +
                    " " +
                    GraphIndex.Params.defaults() +
                    " bytesHeld=" +
                    tier.stats().bytesHeld()
            );
        } else {
            if (file != null && Files.exists(file)) {
                graph = SealedGraph.load(file);
            } else {
                GraphIndex building = new GraphIndex(dim, metric);
                for (int i = 0; i < rows; i++) building.add(i, data[i]);
                graph = building.seal();
                if (file != null) SegmentWriter.write(graph, new long[rows], file);
            }
            if (graph.size() != rows || graph.dim != dim) throw new IllegalStateException(
                "the graph holds " + graph.size() + " rows of dimension " + graph.dim
            );
            line(
                "GRAPH data=" +
                    name +
                    " metric=" +
                    metric +
                    " rows=" +
                    rows +
                    " dim=" +
                    dim +
                    " M=" +
                    graph.params.M() +
                    " efConstruction=" +
                    graph.params.efConstruction() +
                    " alpha=" +
                    graph.params.alpha() +
                    " sq8=" +
                    graph.params.sq8() +
                    " layer0Edges=" +
                    graph.edges0.length +
                    " bytesHeld=" +
                    graph.bytesHeld()
            );
        }
        if (buildOnly) {
            if (tier != null) tier.close();
            return 0;
        }

        // the similarity of every row to every query (higher is nearer), by a loop of the benchmark: no counted kernel
        sims = new float[queries][rows];
        IntStream.range(0, queries)
            .parallel()
            .forEach(i -> {
                for (int row = 0; row < rows; row++) sims[i][row] = sim(asked[i], data[row]);
            });
        nearest = new int[queries][];
        IntStream.range(0, queries)
            .parallel()
            .forEach(i -> nearest[i] = FilterScreen.top(sims[i], null, NEIGHBOURS));

        SealedGraph one = graph;
        TieredIndex many = tier;
        Index index =
            many == null
                ? (q, allow, scanBelow) -> one.search(q, K, allow, EF, scanBelow)
                : (q, allow, scanBelow) -> {
                      many.filterScanBelow(scanBelow);
                      return many.search(q, K, allow, EF);
                  };
        if (passes == 0) counts(graph, index, name, kinds, shares, arms);
        else timed(index, name, kinds, shares, arms, passes);
        if (tier != null) tier.close();
        line("SUMMARY status=" + (failures == 0 ? "OK" : "FAILED") + " failures=" + failures);
        return 0;
    }

    /** the tier of {@code --segments} sealed segments with the rows in the order of their ids: read from {@code dir} when it exists, else built */
    private TieredIndex tier(Path dir) throws IOException {
        int per = rows / segments,
            threads = Math.max(1, Math.min(4, Runtime.getRuntime().availableProcessors() - 1));
        // no seal by size or age and no merge: the only seals are the calls below
        TieredIndex.Config cfg = new TieredIndex.Config(
            rows + 1,
            0L,
            1000,
            Math.max(8, segments),
            4,
            0.3,
            0,
            4,
            Quant.NONE,
            GraphIndex.Params.defaults(),
            threads
        ).withMaxSegmentRows(Integer.MAX_VALUE); // the number of segments is --segments
        TieredIndex tier;
        if (dir != null && Files.isDirectory(dir)) {
            tier = TieredIndex.open(dir, cfg);
        } else {
            tier = new TieredIndex(data[0].length, metric, cfg);
            for (int i = 0; i < rows; i++) {
                tier.add(i, data[i]);
                if ((i + 1) % per == 0) tier.sealNow();
            }
            if (dir != null) tier.checkpoint(dir);
        }
        TieredIndex.Stats stats = tier.stats();
        if (stats.segments() != segments || stats.tailSize() != 0 || tier.dim() != data[0].length) {
            throw new IllegalStateException("the tier holds " + stats.segments() + " segments and " + stats.tailSize() + " rows in the tail");
        }
        return tier;
    }

    /** reads or draws the rows and the queries, and finds the clusters that the correlated filters take whole */
    private String load(String dir, int dim, int clusters) throws IOException {
        SplittableRandom r = new SplittableRandom(Bench.mix(seed));
        int[] clusterOf = new int[rows];
        String name;
        centres = new float[clusters][];
        if (dir.isEmpty()) {
            metric = Metric.COSINE;
            int d = dim == 0 ? 128 : dim;
            for (int c = 0; c < clusters; c++) {
                centres[c] = new float[d];
                for (int i = 0; i < d; i++) centres[c][i] = (float) Bench.Gen.gauss(r);
                Bench.Gen.norm(centres[c]);
            }
            data = new float[rows][];
            for (int i = 0; i < rows; i++) {
                clusterOf[i] = r.nextInt(clusters);
                data[i] = FilterScreen.draw(r, centres[clusterOf[i]]);
            }
            asked = new float[queries][];
            for (int i = 0; i < queries; i++) asked[i] = FilterScreen.draw(r, centres[r.nextInt(clusters)]);
            name = "generated";
        } else {
            RealData set = RealData.open(Path.of(dir));
            line("DATASET " + set.describe());
            metric = set.metric();
            if (rows > set.count) throw new IllegalArgumentException(rows + " rows asked, the set holds " + set.count);
            data = set.readVectors(rows);
            asked = set.readQueries(queries);
            if (dim != 0 && dim != set.dim) {
                if (dim > set.dim || metric != Metric.COSINE) throw new IllegalArgumentException(
                    "--dim cuts a cosine set only, to fewer dimensions than " + set.dim
                );
                cut(data, dim);
                cut(asked, dim);
            }
            name = set.dir.getFileName() + "-" + data[0].length;
            // clusters of a real set: a few rounds of k-means that start from rows drawn with the seed
            for (int c = 0; c < clusters; c++) centres[c] = data[r.nextInt(rows)].clone();
            for (int round = 0; round < ITERATIONS; round++) {
                assign(clusterOf);
                double[][] sum = new double[clusters][data[0].length];
                int[] size = new int[clusters];
                for (int i = 0; i < rows; i++) {
                    size[clusterOf[i]]++;
                    for (int j = 0; j < data[i].length; j++) sum[clusterOf[i]][j] += data[i][j];
                }
                for (int c = 0; c < clusters; c++) {
                    if (size[c] == 0) continue;
                    for (int j = 0; j < centres[c].length; j++) centres[c][j] = (float) (sum[c][j] / size[c]);
                    if (metric == Metric.COSINE) Bench.Gen.norm(centres[c]);
                }
            }
            assign(clusterOf);
        }
        members = FilterScreen.members(clusterOf, clusters);
        line(
            "CLUSTERS sizes=" +
                Arrays.toString(
                    Arrays.stream(members)
                        .mapToInt(m -> m.length)
                        .toArray()
                )
        );
        return name;
    }

    private void assign(int[] clusterOf) {
        IntStream.range(0, rows)
            .parallel()
            .forEach(i -> {
                int best = 0;
                float most = sim(data[i], centres[0]);
                for (int c = 1; c < centres.length; c++) {
                    float s = sim(data[i], centres[c]);
                    if (s > most) {
                        most = s;
                        best = c;
                    }
                }
                clusterOf[i] = best;
            });
    }

    private static void cut(float[][] v, int dim) {
        for (int i = 0; i < v.length; i++) {
            v[i] = Arrays.copyOf(v[i], dim);
            Bench.Gen.norm(v[i]);
        }
    }

    private float sim(float[] a, float[] b) {
        if (metric != Metric.L2) return FilterScreen.dot(a, b);
        float s = 0;
        for (int i = 0; i < a.length; i++) {
            float d = a[i] - b[i];
            s -= d * d;
        }
        return s;
    }

    /** the allowed rows of a query: drawn at random, or whole clusters in the order of the similarity of their centre to the query */
    private boolean[] allowed(int kind, int share, int query, int m, int[] all) {
        SplittableRandom pick = new SplittableRandom(Bench.mix(Bench.mix(seed * 1000 + kind * 100 + share) + query));
        boolean[] allowed = new boolean[rows];
        if (kind == 0) {
            FilterScreen.choose(pick, all, m, allowed);
            return allowed;
        }
        Integer[] byNearness = new Integer[centres.length];
        float[] near = new float[centres.length];
        for (int c = 0; c < centres.length; c++) {
            byNearness[c] = c;
            near[c] = sim(asked[query], centres[c]);
        }
        Arrays.sort(byNearness, (a, b) -> kind == 1 ? Float.compare(near[b], near[a]) : Float.compare(near[a], near[b]));
        int left = m;
        for (int c : byNearness) {
            if (left == 0) break;
            if (members[c].length <= left) {
                for (int row : members[c]) allowed[row] = true;
                left -= members[c].length;
            } else {
                FilterScreen.choose(pick, members[c], left, allowed);
                left = 0;
            }
        }
        return allowed;
    }

    /** the {@code filterScanBelow} that an arm searches with */
    private double threshold(String arm) {
        if (arm.equals("scanfirst")) return 1.0;
        return arm.equals("below") ? below : 0.0;
    }

    /**
     * One search by an arm, with a filter that counts its calls: all of them in {@code calls[0]}, and, when {@code calls} is longer, also those
     * for the rows of each segment in {@code calls[1 + segment]}.
     */
    private Hit[] search(Index index, String arm, float[] q, boolean[] allowed, int m, long[] calls) {
        int per = rows / segments;
        LongPredicate plain = id -> {
            calls[0]++;
            if (calls.length > 1) calls[1 + (int) (id / per)]++;
            return allowed[(int) id];
        };
        if (!arm.equals("hint")) return index.search(q, plain, threshold(arm));
        return index.search(
            q,
            new SizedIdFilter() {
                @Override
                public boolean test(long id) {
                    return plain.test(id);
                }

                @Override
                public long allowedCount() {
                    return m;
                }
            },
            0.0
        );
    }

    private void check(String arm, Hit[] hits, boolean[] allowed) {
        Set<Long> ids = new HashSet<>();
        for (Hit h : hits) {
            if (!allowed[(int) h.id()]) fail(arm + " returned a row that the filter does not allow");
            if (!ids.add(h.id())) fail(arm + " returned an id twice");
        }
    }

    private void counts(SealedGraph graph, Index index, String name, String[] kinds, double[] shares, String[] arms) {
        table.add(
            String.join(
                "\t",
                "seed",
                "data",
                "rows",
                "dim",
                "filter",
                "share",
                "allowed",
                "correlation",
                "arm",
                "recall",
                "distancesPerQuery",
                "beforeScanPerQuery",
                "filterCallsPerQuery",
                "scanRate",
                "shortAnswers"
            )
        );
        long distances = 0;
        double recall = 0;
        for (int i = 0; i < queries; i++) {
            long before = DistanceCount.soFar();
            Hit[] hits = graph.search(asked[i], K, null, EF);
            distances += DistanceCount.soFar() - before;
            recall += FilterScreen.recall(hits, FilterScreen.top(sims[i], null, K));
        }
        line(Bench.f("UNFILTERED recall=%.4f distancesPerQuery=%.1f", recall / queries, (double) distances / queries));
        int[] all = IntStream.range(0, rows).toArray();
        for (String kindName : kinds) {
            int kind = KINDS.indexOf(kindName);
            for (int s = 0; s < shares.length; s++) {
                int m = (int) Math.round(shares[s] * rows);
                double[] recalls = new double[arms.length];
                long[] dist = new long[arms.length],
                    before = new long[arms.length],
                    calls = new long[arms.length];
                int[] scans = new int[arms.length],
                    shortOnes = new int[arms.length];
                double correlation = 0;
                for (int i = 0; i < queries; i++) {
                    boolean[] allowed = allowed(kind, s, i, m, all);
                    int near = 0;
                    for (int row : nearest[i]) if (allowed[row]) near++;
                    correlation += near / (double) nearest[i].length / ((double) m / rows);
                    int[] truth = FilterScreen.top(sims[i], allowed, K);
                    for (int a = 0; a < arms.length; a++) {
                        long[] asks = new long[1];
                        long start = DistanceCount.soFar();
                        Hit[] hits = search(index, arms[a], asked[i], allowed, m, asks);
                        long computed = DistanceCount.soFar() - start;
                        boolean scanned = asks[0] >= rows; // a scan computes one distance for each allowed row
                        dist[a] += computed;
                        before[a] += scanned ? computed - m : computed;
                        calls[a] += asks[0];
                        if (scanned) scans[a]++;
                        if (hits.length < Math.min(K, m)) shortOnes[a]++;
                        if (arms[a].equals("scanfirst") && !scanned) fail("scanfirst did not scan");
                        if (arms[a].equals("hint") && m <= EF && computed != m) fail("a count of " + m + " did not lead to a scan alone");
                        check(arms[a], hits, allowed);
                        recalls[a] += FilterScreen.recall(hits, truth);
                    }
                }
                for (int a = 0; a < arms.length; a++) {
                    String[] cells = {
                        Long.toString(seed),
                        name,
                        Integer.toString(rows),
                        Integer.toString(data[0].length),
                        kindName,
                        Double.toString(shares[s]),
                        Integer.toString(m),
                        Bench.f("%.3f", correlation / queries),
                        arms[a],
                        Bench.f("%.4f", recalls[a] / queries),
                        Bench.f("%.1f", (double) dist[a] / queries),
                        Bench.f("%.1f", (double) before[a] / queries),
                        Bench.f("%.1f", (double) calls[a] / queries),
                        Bench.f("%.4f", (double) scans[a] / queries),
                        Integer.toString(shortOnes[a])
                    };
                    table.add(String.join("\t", cells));
                    line("RESULT " + String.join(" ", cells));
                }
            }
        }
    }

    /** per cell: one pass that is not counted, then {@code passes} timed passes, the order of the arms reversed on every other pass */
    private void timed(Index index, String name, String[] kinds, double[] shares, String[] arms, int passes) {
        table.add(
            String.join(
                "\t",
                "seed",
                "data",
                "rows",
                "dim",
                "filter",
                "share",
                "allowed",
                "arm",
                "recall",
                "p50us",
                "meanus",
                "p95us",
                "filterCallsPerQuery",
                "scanRate",
                "segments",
                "scanFirstRate",
                "scanFirstQueries"
            )
        );
        int per = rows / segments,
            sample = Math.min(FilterPlan.SAMPLE, per);
        int[] all = IntStream.range(0, rows).toArray();
        // warm-up of both plans before the first cell: the first and the last share of each kind of filter, twice
        for (int round = 0; round < 2; round++) {
            for (String kindName : kinds) {
                for (int s : new int[] { 0, shares.length - 1 }) {
                    int m = (int) Math.round(shares[s] * rows);
                    for (int i = 0; i < queries; i++) {
                        boolean[] allowed = allowed(KINDS.indexOf(kindName), s, i, m, all);
                        for (String arm : arms) check(arm, search(index, arm, asked[i], allowed, m, new long[1]), allowed);
                    }
                }
            }
        }
        for (String kindName : kinds) {
            for (int s = 0; s < shares.length; s++) {
                int m = (int) Math.round(shares[s] * rows);
                boolean[][] allowed = new boolean[queries][];
                int[][] truth = new int[queries][];
                for (int i = 0; i < queries; i++) {
                    allowed[i] = allowed(KINDS.indexOf(kindName), s, i, m, all);
                    truth[i] = FilterScreen.top(sims[i], allowed[i], K);
                }
                long[][] nanos = new long[arms.length][passes * queries];
                double[] recalls = new double[arms.length];
                long[] calls = new long[arms.length];
                // the plan of each search, per segment, from the filter calls: a scan from the start asks about the rows of the sample and then
                // about every row once, a walk that ends in a scan asks more, and a walk that answers asks about fewer rows than the segment holds
                int[] scans = new int[arms.length],
                    first = new int[arms.length],
                    firstQueries = new int[arms.length];
                // the ids of each segment in the order of its rows, which a parallel build does not keep: a search that scans from the start asks
                // about the rows of the sample and then about every row in that order
                int[][] order = new int[segments][per];
                int[] seen = new int[segments];
                index.search(
                    asked[0],
                    id -> {
                        int g = (int) (id / per);
                        if (seen[g] >= sample) order[g][seen[g] - sample] = (int) id;
                        seen[g]++;
                        return true;
                    },
                    1.0
                );
                for (int a = 0; a < arms.length; a++) {
                    for (int i = 0; i < queries; i++) {
                        long[] asks = new long[1 + segments];
                        search(index, arms[a], asked[i], allowed[i], m, asks);
                        int firstHere = 0;
                        for (int g = 0; g < segments; g++) {
                            boolean fromStart = threshold(arms[a]) > 0 && asks[1 + g] == sample + per;
                            int[] ids = order[g];
                            boolean[] mine = allowed[i];
                            boolean planned = FilterPlan.scanFirst(threshold(arms[a]), per, r -> true, r -> mine[ids[r]]);
                            if (!arms[a].equals("hint") && planned != fromStart) fail(arms[a] + " did not follow the sample in segment " + g);
                            if (fromStart) firstHere++;
                            if (asks[1 + g] >= per) scans[a]++;
                        }
                        first[a] += firstHere;
                        if (firstHere > 0) firstQueries[a]++;
                    }
                }
                for (int pass = -1; pass < passes; pass++) {
                    for (int n = 0; n < arms.length; n++) {
                        int a = (pass & 1) == 0 ? n : arms.length - 1 - n;
                        for (int i = 0; i < queries; i++) {
                            long[] asks = new long[1];
                            long start = System.nanoTime();
                            Hit[] hits = search(index, arms[a], asked[i], allowed[i], m, asks);
                            long took = System.nanoTime() - start;
                            if (pass < 0) continue;
                            nanos[a][pass * queries + i] = took;
                            if (pass == 0) {
                                check(arms[a], hits, allowed[i]);
                                recalls[a] += FilterScreen.recall(hits, truth[i]);
                                calls[a] += asks[0];
                            }
                        }
                    }
                }
                for (int a = 0; a < arms.length; a++) {
                    long[] sorted = nanos[a].clone();
                    Arrays.sort(sorted);
                    double mean = Arrays.stream(sorted).average().orElse(0);
                    String[] cells = {
                        Long.toString(seed),
                        name,
                        Integer.toString(rows),
                        Integer.toString(data[0].length),
                        kindName,
                        Double.toString(shares[s]),
                        Integer.toString(m),
                        arms[a],
                        Bench.f("%.4f", recalls[a] / queries),
                        Bench.f("%.1f", Bench.pct(sorted, 0.5) / 1e3),
                        Bench.f("%.1f", mean / 1e3),
                        Bench.f("%.1f", Bench.pct(sorted, 0.95) / 1e3),
                        Bench.f("%.1f", (double) calls[a] / queries),
                        Bench.f("%.4f", (double) scans[a] / queries / segments),
                        Integer.toString(segments),
                        Bench.f("%.4f", (double) first[a] / queries / segments),
                        Bench.f("%.4f", (double) firstQueries[a] / queries)
                    };
                    table.add(String.join("\t", cells));
                    line("TIMED " + String.join(" ", cells));
                }
            }
        }
    }
}
