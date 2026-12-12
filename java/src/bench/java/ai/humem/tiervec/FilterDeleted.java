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
import java.util.function.IntPredicate;
import java.util.function.LongPredicate;
import java.util.stream.IntStream;

/**
 * The deleted filter screen (docs/SCREEN-IDEAS.md, "The deleted filter screen", idea S16, issue #162): the data and graph of
 * {@link FilterScreen}, searched in three states, without hidden rows and with 30% of the rows hidden at random or by whole clusters, as a
 * tier passes the rows of a segment that a delete or a replace has hidden. The shipped walk and scan-first plan run beside the filter-aware
 * walks of {@link FilterWalk} with the beam of the search and with twice that beam. It reports recall against a brute force scan of the rows
 * that are allowed and not hidden, distance computations, filter calls, how often a scan answered, and the rows and layer-0 list entries
 * that each walk read. Nothing is timed. It needs the copy of the library that scripts/instrument_distances.py makes.
 *
 * <p>Options, each with a value: {@code --seed}, {@code --rows}, {@code --dim}, {@code --clusters}, {@code --queries}, {@code --out}. The
 * registered run uses the defaults with 10,000 and 100,000 rows, each with the seeds 1, 2 and 3.
 */
public final class FilterDeleted {

    static final String[] STATES = { "fresh", "random30", "cluster30" };
    static final String[] ARMS = { "walk", "scanfirst", "acorn", "navix", "acorn-wide", "navix-wide" };
    private static final double HIDDEN = 0.3;
    private static final int K = 10,
        EF = 100,
        NEIGHBOURS = 100;

    private final List<String> lines = new ArrayList<>();
    private final List<String> table = new ArrayList<>();
    private final List<String> summary = new ArrayList<>();
    private int failures;

    private void line(String s) {
        System.out.println(s);
        lines.add(s);
    }

    private void fail(String what) {
        if (failures++ < 20) line("FAILURE " + what);
    }

    public static void main(String[] args) throws IOException {
        FilterPlan.walkFirst = false; // the plans of this screen's results: the scanfirst arm samples before the walk and scans (issue #298)
        Map<String, String> o = new LinkedHashMap<>();
        o.put("seed", "1");
        o.put("rows", "100000");
        o.put("dim", "768");
        o.put("clusters", "8");
        o.put("queries", "500");
        o.put("out", "target/filtered-deleted/out");
        for (int i = 0; i < args.length; i += 2) {
            String name = args[i].startsWith("--") ? args[i].substring(2) : "";
            if (!o.containsKey(name) || i + 1 >= args.length) {
                System.err.println("unknown option or missing value: " + args[i]);
                System.exit(2);
            }
            o.put(name, args[i + 1]);
        }
        long seed = Long.parseLong(o.get("seed"));
        int rows = Integer.parseInt(o.get("rows")),
            dim = Integer.parseInt(o.get("dim"));
        int clusters = Integer.parseInt(o.get("clusters")),
            queries = Integer.parseInt(o.get("queries"));
        if (rows < 1000 || dim < 2 || clusters < 2 || queries < 1) {
            System.err.println("needs at least 1000 rows, a dimension and clusters of at least 2, and a query");
            System.exit(2);
        }
        if (!DistanceCount.active()) {
            System.err.println("the filter screen reports distance computations: compile the copy of the library that scripts/instrument_distances.py makes");
            System.exit(2);
        }
        FilterDeleted run = new FilterDeleted();
        run.run(o, seed, rows, dim, clusters, queries);
        Path out = Path.of(o.get("out"));
        Files.createDirectories(out);
        Files.write(out.resolve("result.txt"), run.lines);
        Files.write(out.resolve("deleted.tsv"), run.table);
        Files.write(out.resolve("summary.md"), run.summary);
        System.exit(run.failures == 0 ? 0 : 1);
    }

    private void run(Map<String, String> o, long seed, int rows, int dim, int clusters, int queries) {
        line("FILTER-DELETED format=1");
        String commit = Bench.sh("git", "rev-parse", "HEAD");
        String machine =
            "commit=" +
            (commit == null ? "unknown" : commit) +
            " jdk=" +
            System.getProperty("java.runtime.version") +
            " arch=" +
            System.getProperty("os.arch") +
            " kernels=" +
            (Kernels.VECTOR ? "vector" : "scalar") +
            " lanes=" +
            Kern.lanes();
        line("RUN started=" + Instant.now() + " " + machine);
        line("OPTIONS " + o + " k=" + K + " ef=" + EF + " hidden=" + HIDDEN);

        // the rows, the queries and the graph are those of the filter screen with the same seed, drawn in the same order
        SplittableRandom r = new SplittableRandom(Bench.mix(seed));
        float[][] centres = new float[clusters][dim];
        for (float[] c : centres) {
            for (int i = 0; i < dim; i++) c[i] = (float) Bench.Gen.gauss(r);
            Bench.Gen.norm(c);
        }
        float[][] data = new float[rows][];
        int[] clusterOf = new int[rows];
        for (int i = 0; i < rows; i++) {
            clusterOf[i] = r.nextInt(clusters);
            data[i] = FilterScreen.draw(r, centres[clusterOf[i]]);
        }
        float[][] asked = new float[queries][];
        for (int i = 0; i < queries; i++) asked[i] = FilterScreen.draw(r, centres[r.nextInt(clusters)]);
        int[][] members = FilterScreen.members(clusterOf, clusters);

        GraphIndex building = new GraphIndex(dim, Metric.COSINE);
        for (int i = 0; i < rows; i++) building.add(i, data[i]);
        SealedGraph graph = building.seal();
        if (graph.size() != rows) throw new IllegalStateException("the sealed graph holds " + graph.size() + " of " + rows + " rows");
        line(
            "GRAPH rows=" +
                graph.size() +
                " M=" +
                graph.params.M() +
                " efConstruction=" +
                graph.params.efConstruction() +
                " alpha=" +
                graph.params.alpha() +
                " sq8=" +
                graph.params.sq8() +
                " maxLevel=" +
                graph.maxLevel +
                " layer0Edges=" +
                graph.edges0.length
        );

        // the similarity of every row to every query, by a loop of the benchmark: no counted kernel
        float[][] sims = new float[queries][rows];
        IntStream.range(0, queries)
            .parallel()
            .forEach(i -> {
                for (int row = 0; row < rows; row++) sims[i][row] = FilterScreen.dot(asked[i], data[row]);
            });

        table.add(
            String.join(
                "\t",
                "seed",
                "rows",
                "state",
                "filter",
                "share",
                "correlation",
                "arm",
                "recall",
                "distancesPerQuery",
                "filterCallsPerQuery",
                "scanRate",
                "walkRowsPerQuery",
                "rowsVisitedPerQuery",
                "listEntriesPerQuery",
                "shortAnswers"
            )
        );
        summary.add("## Deleted filter screen, " + rows + " rows, seed " + seed);
        summary.add("");
        summary.add(
            dim +
                " dimensions, " +
                clusters +
                " clusters, " +
                queries +
                " queries per cell, k " +
                K +
                ", ef " +
                EF +
                ". " +
                machine.replace(" ", ", ") +
                ". No timing."
        );
        summary.add("");
        summary.add(
            "| State | Filter | Share | Correlation | Arm | Recall@10 | Distances | Filter calls | Scan rate | Walk rows | Rows visited " +
                "| List entries | Short answers |"
        );
        summary.add("|---|---|---|---|---|---|---|---|---|---|---|---|---|");

        FilterWalk[] walks = {
            new FilterWalk(graph, FilterWalk.Rule.SHIPPED),
            null,
            new FilterWalk(graph, FilterWalk.Rule.ACORN, true, 1),
            new FilterWalk(graph, FilterWalk.Rule.NAVIX, true, 1),
            new FilterWalk(graph, FilterWalk.Rule.ACORN, true, 2),
            new FilterWalk(graph, FilterWalk.Rule.NAVIX, true, 2)
        };
        for (int state = 0; state < STATES.length; state++) {
            boolean[] hidden = hidden(new SplittableRandom(Bench.mix(seed * 1_000_003L + state)), state, members, rows);
            boolean[] live = new boolean[rows];
            for (int i = 0; i < rows; i++) live[i] = !hidden[i];
            int[] liveIds = IntStream.range(0, rows)
                .filter(i -> live[i])
                .toArray();
            int[][] liveMembers = new int[clusters][];
            for (int c = 0; c < clusters; c++) liveMembers[c] = Arrays.stream(members[c])
                .filter(i -> live[i])
                .toArray();
            // as a tier names the hidden rows of a segment: by the row of the graph, and null when there is none
            IntPredicate visible = state == 0 ? null : row -> live[(int) graph.ids[row]];
            line(
                "STATE " +
                    STATES[state] +
                    " rows=" +
                    rows +
                    " hidden=" +
                    (rows - liveIds.length) +
                    " liveByCluster=" +
                    Arrays.toString(
                        Arrays.stream(liveMembers)
                            .mapToInt(m -> m.length)
                            .toArray()
                    )
            );
            int[][] nearest = new int[queries][];
            IntStream.range(0, queries)
                .parallel()
                .forEach(i -> nearest[i] = FilterScreen.top(sims[i], live, NEIGHBOURS));

            List<int[]> cells = new ArrayList<>(); // {kind, index of the share}; kind 3 has no filter of the host
            for (int kind = 0; kind < FilterScreen.KINDS.length; kind++) {
                for (int s = 0; s < FilterScreen.SHARES.length; s++) cells.add(new int[] { kind, s });
            }
            if (state != 0) cells.add(new int[] { FilterScreen.KINDS.length, 0 });
            for (int[] cell : cells) {
                int kind = cell[0];
                boolean none = kind == FilterScreen.KINDS.length;
                String name = none ? "none" : FilterScreen.KINDS[kind];
                double share = none ? 1.0 : FilterScreen.SHARES[cell[1]];
                int m = (int) Math.round(share * liveIds.length);
                Cell[] sums = new Cell[ARMS.length];
                for (int a = 0; a < ARMS.length; a++) sums[a] = new Cell();
                double correlation = 0;
                for (int i = 0; i < queries; i++) {
                    SplittableRandom pick = new SplittableRandom(Bench.mix(Bench.mix(seed * 1000 + state * 100 + kind * 10 + cell[1]) + i));
                    boolean[] allowed;
                    if (none) {
                        allowed = live;
                    } else if (kind == 0) {
                        allowed = new boolean[rows];
                        FilterScreen.choose(pick, liveIds, m, allowed);
                    } else {
                        allowed = FilterScreen.correlated(pick, asked[i], centres, liveMembers, rows, m, kind == 1);
                    }
                    int count = 0;
                    for (int id = 0; id < rows; id++) {
                        if (!allowed[id]) continue;
                        count++;
                        if (hidden[id]) throw new IllegalStateException("the filter allows a hidden row");
                    }
                    if (count != m) throw new IllegalStateException("the filter allows " + count + " rows, not " + m);
                    int near = 0;
                    for (int id : nearest[i]) if (allowed[id]) near++;
                    correlation += near / (double) nearest[i].length / ((double) m / liveIds.length);
                    int[] truth = FilterScreen.top(sims[i], allowed, K);
                    for (int a = 0; a < ARMS.length; a++) {
                        long[] asks = new long[1];
                        LongPredicate filter = none
                            ? null
                            : id -> {
                                  asks[0]++;
                                  if (hidden[(int) id]) fail("the filter was asked about a hidden row");
                                  return allowed[(int) id];
                              };
                        long before = DistanceCount.soFar();
                        Hit[] hits;
                        boolean scanned;
                        long walkRows = 0,
                            entries = 0,
                            distances;
                        if (ARMS[a].equals("walk")) {
                            hits = graph.search(asked[i], K, filter, visible, EF, 0.0, null);
                            distances = DistanceCount.soFar() - before;
                            long calls = asks[0];
                            asks[0] = 0;
                            long again = DistanceCount.soFar();
                            FilterWalk.Result copy = walks[a].search(asked[i], K, filter, visible, EF);
                            if (!Arrays.equals(hits, copy.hits()) || DistanceCount.soFar() - again != distances || asks[0] != calls) {
                                fail("the copy of the walk differs: " + STATES[state] + " " + name + " " + share + " query " + i);
                            }
                            scanned = copy.scanned();
                            walkRows = walks[a].rowsLooked;
                            entries = walks[a].entriesRead;
                        } else if (ARMS[a].equals("scanfirst")) {
                            hits = graph.search(asked[i], K, filter, visible, EF, 1.0, null);
                            distances = DistanceCount.soFar() - before;
                            scanned = true;
                            if (!none && asks[0] < liveIds.length) fail("scanfirst did not scan");
                        } else {
                            FilterWalk.Result result = walks[a].search(asked[i], K, filter, visible, EF);
                            hits = result.hits();
                            distances = DistanceCount.soFar() - before;
                            scanned = result.scanned();
                            walkRows = walks[a].rowsLooked;
                            entries = walks[a].entriesRead;
                        }
                        Cell sum = sums[a];
                        sum.distances += distances;
                        sum.calls += asks[0];
                        if (scanned) sum.scans++;
                        sum.walkRows += walkRows;
                        sum.visited += walkRows + (scanned ? rows : 0); // a scan reads every row of the segment
                        sum.entries += entries;
                        if (hits.length < Math.min(K, m)) sum.shortOnes++;
                        Set<Long> ids = new HashSet<>();
                        for (Hit h : hits) {
                            if (!allowed[(int) h.id()]) fail(ARMS[a] + " returned a row that is hidden or not allowed");
                            if (!ids.add(h.id())) fail(ARMS[a] + " returned an id twice");
                        }
                        sum.recall += FilterScreen.recall(hits, truth);
                    }
                }
                for (int a = 0; a < ARMS.length; a++) {
                    Cell sum = sums[a];
                    double q = queries;
                    String[] row = {
                        Long.toString(seed),
                        Integer.toString(rows),
                        STATES[state],
                        name,
                        Double.toString(share),
                        Bench.f("%.3f", correlation / q),
                        ARMS[a],
                        Bench.f("%.4f", sum.recall / q),
                        Bench.f("%.1f", sum.distances / q),
                        Bench.f("%.1f", sum.calls / q),
                        Bench.f("%.4f", sum.scans / q),
                        Bench.f("%.1f", sum.walkRows / q),
                        Bench.f("%.1f", sum.visited / q),
                        Bench.f("%.1f", sum.entries / q),
                        Integer.toString(sum.shortOnes)
                    };
                    table.add(String.join("\t", row));
                    line(
                        "RESULT seed=" +
                            row[0] +
                            " rows=" +
                            row[1] +
                            " state=" +
                            row[2] +
                            " filter=" +
                            row[3] +
                            " share=" +
                            row[4] +
                            " correlation=" +
                            row[5] +
                            " arm=" +
                            row[6] +
                            " recall=" +
                            row[7] +
                            " distancesPerQuery=" +
                            row[8] +
                            " filterCallsPerQuery=" +
                            row[9] +
                            " scanRate=" +
                            row[10] +
                            " walkRowsPerQuery=" +
                            row[11] +
                            " rowsVisitedPerQuery=" +
                            row[12] +
                            " listEntriesPerQuery=" +
                            row[13] +
                            " shortAnswers=" +
                            row[14]
                    );
                    summary.add("| " + String.join(" | ", Arrays.copyOfRange(row, 2, row.length)) + " |");
                }
            }
        }
        line("SUMMARY status=" + (failures == 0 ? "OK" : "FAILED") + " failures=" + failures);
        summary.add("");
        summary.add(failures == 0 ? "No failure." : "**" + failures + " failures**, see `result.txt`.");
    }

    /** the sums of one arm in one cell */
    private static final class Cell {

        double recall;
        long distances, calls, walkRows, visited, entries;
        int scans, shortOnes;
    }

    /** by id: none in the state fresh, else 30% of the rows, a uniform choice or whole clusters in a random order */
    private static boolean[] hidden(SplittableRandom r, int state, int[][] members, int rows) {
        boolean[] hidden = new boolean[rows];
        int m = state == 0 ? 0 : (int) Math.round(HIDDEN * rows);
        if (state == 1) FilterScreen.choose(r, IntStream.range(0, rows).toArray(), m, hidden);
        if (state != 2) return hidden;
        int[] order = IntStream.range(0, members.length).toArray();
        for (int i = 0; i < order.length - 1; i++) {
            int j = i + r.nextInt(order.length - i);
            int t = order[i];
            order[i] = order[j];
            order[j] = t;
        }
        for (int c : order) {
            if (m == 0) break;
            if (members[c].length <= m) {
                for (int id : members[c]) hidden[id] = true;
                m -= members[c].length;
            } else {
                FilterScreen.choose(r, members[c], m, hidden);
                m = 0;
            }
        }
        return hidden;
    }
}
