package ai.humem.tiervec;

import java.util.Arrays;
import java.util.HashSet;
import java.util.Set;
import java.util.SplittableRandom;
import java.util.function.IntPredicate;
import java.util.function.LongPredicate;

/**
 * The tests of the filter-aware walks of the filter screen (issue #162). Maven does not compile java/src/bench, so the CI job "bench smoke"
 * compiles and runs this program. It prints each check that fails and exits with code 1 when one did.
 */
public final class FilterWalkCheck {
    private static final int ROWS = 12_000, DIM = 32, CLUSTERS = 4, K = 10, EF = 100;
    private static int checks, failures;

    private static void check(boolean ok, String what) {
        checks++;
        if (!ok) {
            failures++;
            System.out.println("FAILED " + what);
        }
    }

    public static void main(String[] args) {
        SplittableRandom r = new SplittableRandom(162);
        float[][] centres = new float[CLUSTERS][DIM];
        for (float[] c : centres) {
            for (int i = 0; i < DIM; i++) c[i] = (float) Bench.Gen.gauss(r);
            Bench.Gen.norm(c);
        }
        float[][] data = new float[ROWS][];
        int[] clusterOf = new int[ROWS];
        GraphIndex building = new GraphIndex(DIM, Metric.COSINE);
        for (int i = 0; i < ROWS; i++) {
            clusterOf[i] = r.nextInt(CLUSTERS);
            data[i] = row(r, centres[clusterOf[i]]);
            building.add(i, data[i]);
        }
        SealedGraph graph = building.seal();
        float[][] queries = new float[40][];
        for (int i = 0; i < queries.length; i++) queries[i] = row(r, centres[r.nextInt(CLUSTERS)]);
        int[][] members = FilterScreen.members(clusterOf, CLUSTERS);

        for (FilterWalk.Rule rule : FilterWalk.Rule.values()) {
            FilterWalk walk = new FilterWalk(graph, rule);
            nothing(graph, walk, queries[0], rule);
            // random filters: every share of the screen, with a share of 0.001 here being 12 rows, fewer than ef
            for (double share : FilterScreen.SHARES) {
                boolean[] allowed = new boolean[ROWS];
                int want = (int) Math.round(share * ROWS);
                for (int left = want; left > 0; ) {
                    int x = r.nextInt(ROWS);
                    if (!allowed[x]) {
                        allowed[x] = true;
                        left--;
                    }
                }
                cell(graph, walk, data, queries, q -> allowed, rule + " random " + share, want <= EF, share >= 0.1);
            }
            // filters that follow the query, to one side and to the other
            for (boolean positive : new boolean[] {true, false}) {
                for (double share : new double[] {0.5, 0.1, 0.01}) {
                    int want = (int) Math.round(share * ROWS);
                    cell(
                            graph,
                            walk,
                            data,
                            queries,
                            q -> FilterScreen.correlated(
                                    new SplittableRandom(q), queries[q], centres, members, ROWS, want, positive),
                            rule + (positive ? " positive " : " negative ") + share,
                            false,
                            false);
                }
            }
            // a hint of at most ef rows is a scan
            SizedIdFilter hinted = new SizedIdFilter() {
                @Override
                public boolean test(long id) {
                    return id < 50;
                }

                @Override
                public long allowedCount() {
                    return 50;
                }
            };
            FilterWalk.Result small = walk.search(queries[0], K, hinted, EF);
            check(
                    small.scanned() && Arrays.equals(small.hits(), graph.scan(queries[0], K, hinted, null)),
                    rule + ": a small hint is a scan");
            check(walk.search(queries[0], 0, id -> true, EF).hits().length == 0, rule + ": k 0 returns nothing");
        }

        // at a share of 0.6 or more the ACORN rule leaves the search to the shipped walk
        LongPredicate most = id -> id % 5 != 0;
        FilterWalk acorn = new FilterWalk(graph, FilterWalk.Rule.ACORN);
        for (float[] q : queries) {
            check(
                    Arrays.equals(acorn.search(q, K, most, EF).hits(), graph.search(q, K, most, EF, 0.0)),
                    "ACORN at a share of 0.8 is the shipped walk");
        }

        plans(graph, data, queries, centres, members);
        budget(graph, queries);
        hiddenRows(graph, queries);

        // deleted rows are never returned
        for (int id = 0; id < ROWS; id += 3) graph.delete(id);
        FilterPick pick = new FilterPick(graph, new FilterWalk(graph, FilterWalk.Rule.NAVIX));
        for (float[] q : queries) {
            for (Hit h : pick.search(q, K, id -> id % 2 == 0, EF).hits()) {
                check(h.id() % 3 != 0 && h.id() % 2 == 0, "pick: returned the deleted or filtered id " + h.id());
            }
        }
        check(
                pick.search(queries[0], K, id -> id % 3 == 0, EF).hits().length == 0,
                "pick: only deleted rows allowed returns nothing");
        for (FilterWalk.Rule rule : FilterWalk.Rule.values()) {
            FilterWalk walk = new FilterWalk(graph, rule);
            for (float[] q : queries) {
                for (Hit h : walk.search(q, K, id -> id % 2 == 0, EF).hits()) {
                    check(h.id() % 3 != 0 && h.id() % 2 == 0, rule + ": returned the deleted or filtered id " + h.id());
                }
            }
            check(
                    walk.search(queries[0], K, id -> id % 3 == 0, EF).hits().length == 0,
                    rule + ": only deleted rows allowed returns nothing");
        }

        System.out.println("filter walk checks: " + checks + " run, " + failures + " failed");
        System.exit(failures == 0 && checks > 0 ? 0 : 1);
    }

    /**
     * The plan per query of idea S13: only allowed ids, as many hits as there can be, the exact answer of a scan, a scan when few rows pass,
     * and the hits of the shipped walk when the walk is the plan.
     */
    /**
     * The budget scan of idea S15: where the budget does not stop the walk of the rule before ({@link FilterWalkEf}), the shipped search
     * answers as that rule does, and where it stops it, the shipped search answers with the hits of the scan.
     */
    private static void budget(SealedGraph graph, float[][] queries) {
        FilterWalkEf before = new FilterWalkEf(graph);
        int past = 0, within = 0;
        for (int every : new int[] {2, 50, 500}) {
            LongPredicate filter = id -> id % every == 0;
            for (int q = 0; q < queries.length; q++) {
                FilterWalkEf.Result old = before.search(queries[q], K, filter, EF);
                Hit[] want = old.pastBudget() ? graph.scan(queries[q], K, filter, null) : old.hits();
                check(
                        Arrays.equals(graph.search(queries[q], K, filter, EF, 0.0), want),
                        "budget, one id in " + every + ", query " + q
                                + (old.pastBudget()
                                        ? ": not the hits of the scan past the budget"
                                        : ": not the hits of before within the budget"));
                if (old.pastBudget()) past++;
                else within++;
            }
        }
        check(
                past > 0 && within > 0,
                "budget: " + past + " walks past it and " + within + " within it, and both are needed");
    }

    /**
     * Idea S16, hidden rows named as a tier names them: the copy of the shipped walk answers as the library does and asks the filter as
     * often; the filter-aware walks that scan when the budget stops them return only rows that are allowed and not hidden, never ask about a
     * hidden row, and answer with the hits of the scan when they scan.
     */
    private static void hiddenRows(SealedGraph graph, float[][] queries) {
        long[] ids = graph.ids;
        for (IntPredicate visible : Arrays.asList(null, (IntPredicate) row -> ids[row] % 3 != 0)) {
            FilterWalk copy = new FilterWalk(graph, FilterWalk.Rule.SHIPPED);
            int scans = 0, walks = 0;
            for (int every : new int[] {0, 2, 50, 500}) {
                if (every == 0 && visible == null) continue;
                long[] asks = new long[1];
                LongPredicate filter = every == 0
                        ? null
                        : id -> {
                            asks[0]++;
                            return id % every == 0;
                        };
                for (float[] q : queries) {
                    asks[0] = 0;
                    Hit[] want = graph.search(q, K, filter, visible, EF, 0.0, null);
                    long calls = asks[0];
                    asks[0] = 0;
                    FilterWalk.Result got = copy.search(q, K, filter, visible, EF);
                    check(
                            Arrays.equals(got.hits(), want) && asks[0] == calls,
                            "the copy of the shipped walk, one id in " + every);
                    check(
                            copy.rowsLooked > 0 && copy.entriesRead > 0,
                            "the copy of the shipped walk counts rows and list entries");
                    if (got.scanned()) scans++;
                    else walks++;
                }
            }
            check(
                    scans > 0 && walks > 0,
                    "the copy of the shipped walk: " + scans + " scans and " + walks + " walks, and both are needed");
        }
        IntPredicate visible = row -> ids[row] % 3 != 0;
        for (FilterWalk.Rule rule : new FilterWalk.Rule[] {FilterWalk.Rule.ACORN, FilterWalk.Rule.NAVIX}) {
            for (int factor : new int[] {1, 2}) {
                FilterWalk walk = new FilterWalk(graph, rule, true, factor);
                String what = rule + " with hidden rows, beam factor " + factor;
                for (int every : new int[] {0, 1, 2, 50, 500}) {
                    long[] asked = {0}; // calls about a hidden id
                    LongPredicate filter = every == 0
                            ? null
                            : id -> {
                                if (id % 3 == 0) asked[0]++;
                                return id % every == 0;
                            };
                    for (float[] q : queries) {
                        FilterWalk.Result got = walk.search(q, K, filter, visible, EF);
                        check(
                                got.hits().length == K || every == 500,
                                what + ": " + got.hits().length + " hits, one id in " + every);
                        for (Hit h : got.hits()) {
                            check(
                                    h.id() % 3 != 0 && (every == 0 || h.id() % every == 0),
                                    what + ": returned the id " + h.id());
                        }
                        if (got.scanned())
                            check(
                                    Arrays.equals(got.hits(), graph.scan(q, K, filter, visible, null)),
                                    what + ": not the hits of the scan");
                    }
                    check(
                            asked[0] == 0,
                            what + ": the filter was asked " + asked[0] + " times about a hidden id, one id in "
                                    + every);
                }
                check(
                        walk.search(queries[0], K, id -> false, visible, EF).hits().length == 0,
                        what + ": a filter that allows nothing returns nothing");
            }
        }
    }

    private static void plans(
            SealedGraph graph, float[][] data, float[][] queries, float[][] centres, int[][] members) {
        FilterPick pick = new FilterPick(graph, new FilterWalk(graph, FilterWalk.Rule.NAVIX));
        check(
                pick.search(queries[0], K, id -> false, EF).hits().length == 0,
                "pick: a filter that allows nothing returns nothing");
        check(pick.search(queries[0], 0, id -> true, EF).hits().length == 0, "pick: k 0 returns nothing");
        for (int kind = 0; kind < FilterScreen.KINDS.length; kind++) {
            for (double share : new double[] {0.5, 0.1, 0.01}) {
                int want = (int) Math.round(share * ROWS);
                for (int q = 0; q < queries.length; q++) {
                    SplittableRandom r = new SplittableRandom(kind * 1000 + q);
                    boolean[] allowed;
                    if (kind == 0) {
                        allowed = new boolean[ROWS];
                        for (int left = want; left > 0; ) {
                            int x = r.nextInt(ROWS);
                            if (!allowed[x]) {
                                allowed[x] = true;
                                left--;
                            }
                        }
                    } else {
                        allowed = FilterScreen.correlated(r, queries[q], centres, members, ROWS, want, kind == 1);
                    }
                    float[] sim = new float[ROWS];
                    for (int x = 0; x < ROWS; x++) sim[x] = FilterScreen.dot(queries[q], data[x]);
                    int[] truth = FilterScreen.top(sim, allowed, K);
                    LongPredicate filter = id -> allowed[(int) id];
                    FilterPick.Result result = pick.search(queries[q], K, filter, EF);
                    String what = "pick " + FilterScreen.KINDS[kind] + " " + share;
                    check(
                            result.hits().length == truth.length,
                            what + ": " + result.hits().length + " hits, not " + truth.length);
                    for (Hit h : result.hits())
                        check(allowed[(int) h.id()], what + ": a hit that the filter does not allow");
                    if (result.scanned())
                        check(FilterScreen.recall(result.hits(), truth) == 1.0, what + ": a scan that is not exact");
                    // 20 * ef is 2,000 rows, and these shares allow 1,200 and 120
                    if (share <= 0.1)
                        check(result.plan() == FilterPick.Plan.SCAN, what + ": " + result.plan() + ", not a scan");
                    if (result.plan() == FilterPick.Plan.WALK) {
                        check(
                                Arrays.equals(result.hits(), graph.search(queries[q], K, filter, EF, 0.0)),
                                what + ": not the hits of the shipped walk");
                    }
                }
            }
        }
    }

    /** a filter that allows nothing returns nothing, with and without a hint of the count, and with a wrong hint */
    private static void nothing(SealedGraph graph, FilterWalk walk, float[] q, FilterWalk.Rule rule) {
        check(
                walk.search(q, K, id -> false, EF).hits().length == 0,
                rule + ": a filter that allows nothing returns nothing");
        for (long hint : new long[] {0, ROWS, SizedIdFilter.UNKNOWN}) {
            SizedIdFilter none = new SizedIdFilter() {
                @Override
                public boolean test(long id) {
                    return false;
                }

                @Override
                public long allowedCount() {
                    return hint;
                }
            };
            check(
                    walk.search(q, K, none, EF).hits().length == 0,
                    rule + ": a filter that allows nothing returns nothing, hint " + hint);
        }
        check(
                graph.search(q, K, id -> false, EF, 0.0).length == 0,
                "the shipped walk returns nothing for a filter that allows nothing");
    }

    private interface Allowed {
        boolean[] of(int query);
    }

    /**
     * One filter on every query: only allowed ids, no id twice, hits in the order of their score, as many hits as there can be, the exact
     * answer when a scan ran, one predicate call per row in a walk, and a loose bound on recall.
     */
    private static void cell(
            SealedGraph graph,
            FilterWalk walk,
            float[][] data,
            float[][] queries,
            Allowed filters,
            String what,
            boolean mustScan,
            boolean mustWalk) {
        double recall = 0;
        int scans = 0;
        for (int i = 0; i < queries.length; i++) {
            boolean[] allowed = filters.of(i);
            float[] sim = new float[ROWS];
            for (int x = 0; x < ROWS; x++) sim[x] = FilterScreen.dot(queries[i], data[x]);
            int[] truth = FilterScreen.top(sim, allowed, K);
            int[] calls = new int[ROWS];
            FilterWalk.Result result = walk.search(
                    queries[i],
                    K,
                    id -> {
                        calls[(int) id]++;
                        return allowed[(int) id];
                    },
                    EF);
            Set<Long> ids = new HashSet<>();
            float last = Float.POSITIVE_INFINITY;
            for (Hit h : result.hits()) {
                check(allowed[(int) h.id()], what + ": a hit that the filter does not allow");
                check(ids.add(h.id()), what + ": an id twice");
                check(h.score() <= last, what + ": hits out of order");
                last = h.score();
            }
            check(
                    result.hits().length == truth.length,
                    what + ": " + result.hits().length + " hits, not " + truth.length);
            double one = FilterScreen.recall(result.hits(), truth);
            if (result.scanned()) {
                scans++;
                check(one == 1.0, what + ": a scan that is not exact");
            } else {
                // the sample of the ACORN rule asks some rows once more
                int limit = what.startsWith("ACORN") ? 2 : 1;
                int most = Arrays.stream(calls).max().orElse(0);
                check(most <= limit, what + ": a row asked " + most + " times in a walk");
            }
            recall += one;
        }
        recall /= queries.length;
        System.out.println(Bench.f("%s: recall %.4f, scans %d of %d", what, recall, scans, queries.length));
        check(!mustScan || scans == queries.length, what + ": fewer than ef rows pass, so every query must scan");
        check(
                !mustWalk || scans < queries.length / 2,
                what + ": the walk answered " + (queries.length - scans) + " queries, too few to test it");
        // the bound is on random filters at the large shares; a correlated filter may lower the recall of a walk, which
        // the screen measures
        check(!mustWalk && !mustScan || recall >= 0.9, what + ": recall " + recall);
    }

    private static float[] row(SplittableRandom r, float[] centre) {
        float[] v = new float[centre.length];
        for (int i = 0; i < v.length; i++) v[i] = centre[i] + 0.15f * (float) Bench.Gen.gauss(r);
        Bench.Gen.norm(v);
        return v;
    }
}
