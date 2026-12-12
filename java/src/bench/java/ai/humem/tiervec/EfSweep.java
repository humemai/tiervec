package ai.humem.tiervec;

import java.util.Arrays;
import java.util.LinkedHashMap;
import java.util.Map;
import java.util.SplittableRandom;

/**
 * The recall of the release gates (issue #321) at several values of {@code graph.efSearch}, on one load and one churn (issue #372): the rows of
 * the gate are loaded into a hosted {@link TieredIndex}, the recall of the idle index is measured at each ef (the beam of a search is a search-time
 * knob, {@link TieredIndex#reconfigure}), the churn of the gate replaces and deletes its share of the ids, the tier settles, and the recall is
 * measured at each ef again. Nothing else of the gates runs (no filtered search, writes, restart, or kills), so a run is the load plus a few
 * thousand searches. It checks no bar and writes no verdict: one line per measurement, {@code EFSWEEP seed=S phase=P ef=E recall=R wrongHits=W},
 * for the reader of a distribution over seeds ({@code .github/scripts/ef-sweep-summary.py}).
 *
 * <p>The seed picks which ids the churn replaces and deletes (a permutation as in {@link ScaleGate}, whose own seed is 42). The data, the queries,
 * and the published answers are the same in every run, so what the seeds and the background merges vary is the part of the index that a different
 * churn and a different merge order leave behind. Recall is counted by score, as the gates count it.
 *
 * <p>Usage: the options of {@link ScaleGate} that a gate takes ({@code --data --queries --truth --metric --n --dir --memory-budget-gb --gates
 * --threads}), and {@code --efs 100,120,150,200} and {@code --seed 42}. It runs on the library's defaults unless {@code --set key=value} is given
 * (as in {@code ScaleGate study}: a build parameter such as {@code graph.M}, {@code graph.efConstruction}, {@code graph.alpha}, or {@code maxSegmentRows}),
 * and the {@code SWEEP} line then says {@code tuning=...}. The {@code EFSWEEP} line also carries the p50 and p99 of the searches of its pass. On a
 * shared runner those are not timing figures of the library: read them only as a ratio between two ef of the same job.
 */
public final class EfSweep {

    private EfSweep() {}

    public static void main(String[] args) throws Exception {
        Map<String, String> o = ScaleGate.defaults();
        o.put("efs", "100,120,150,200");
        o.put("seed", "42");
        Map<String, String> sets = new LinkedHashMap<>();
        for (int i = 0; i < args.length; i += 2) {
            if (i + 1 >= args.length || !args[i].startsWith("--") || !(args[i].equals("--set") || o.containsKey(args[i].substring(2)))) {
                System.err.println("bad option " + args[i] + " (options are --key value pairs: " + o.keySet() + ", and --set key=value)");
                System.exit(2);
            }
            if (args[i].equals("--set")) {
                int eq = args[i + 1].indexOf('=');
                if (eq < 1) {
                    System.err.println("--set takes key=value, not " + args[i + 1]);
                    System.exit(2);
                }
                sets.put(args[i + 1].substring(0, eq), args[i + 1].substring(eq + 1));
            } else {
                o.put(args[i].substring(2), args[i + 1]);
            }
        }
        System.exit(run(o, sets));
    }

    static int run(Map<String, String> o, Map<String, String> sets) throws Exception {
        o.put("mode", sets.isEmpty() ? "gate" : "study");
        ScaleGate.Setup s = new ScaleGate.Setup(o, sets);
        long seed = Long.parseLong(o.get("seed"));
        int[] efs = Arrays.stream(o.get("efs").split(","))
            .mapToInt(e -> Integer.parseInt(e.trim()))
            .toArray();
        long abortMs = (long) (s.g("ingest.abortHours") * 3_600_000);
        int n = s.n;
        ScaleGate.State state = new ScaleGate.State(n + s.writeAdds);
        for (int i = 0; i < n; i++) state.put(i, i);

        long[][] truth = s.exact(state, new double[0])[0];
        if (s.published != null) {
            double overlap = 0;
            for (int q = 0; q < s.qs.length; q++) overlap += Bench.Run.overlap(truth[q], s.published[q]);
            overlap /= s.qs.length;
            ScaleGate.say(ScaleGate.f("TRUTH-CHECK publishedVsExactScanOverlap=%.4f", overlap));
            if (overlap < 0.98) throw new IllegalStateException("the published answers do not belong to these rows or this metric");
            truth = s.published;
        }

        ScaleGate.Host host = new ScaleGate.Host(s.budget, s.threads);
        TieredIndex t = new TieredIndex(s.dim, s.metric, s.config, host);
        t.checkpoint(java.nio.file.Path.of(o.get("dir")).resolve("index"));
        int defaultEf = t.config().graph().efSearch(),
            defaultCompactEf = t.config().compactEfSearch();
        ScaleGate.say(
            "SWEEP seed=" +
                seed +
                " rows=" +
                n +
                " dim=" +
                s.dim +
                " defaultEf=" +
                defaultEf +
                " defaultCompactEf=" +
                defaultCompactEf +
                " efs=" +
                o.get("efs") +
                " recallMin=" +
                ScaleGate.num(s.g("recall.min")) +
                " queries=" +
                s.qs.length +
                " k=" +
                s.k +
                " tuning=" +
                (sets.isEmpty()
                    ? "none"
                    : String.join(
                          ",",
                          sets
                              .entrySet()
                              .stream()
                              .map(e -> e.getKey() + "=" + e.getValue())
                              .toList()
                      ))
        );

        float[] buf = new float[s.dim];
        long t0 = System.nanoTime(),
            line = t0;
        for (int i = 0; i < n; i++) {
            t.add(i, s.base.get(i, buf));
            if ((i & 1023) == 0) {
                long now = System.nanoTime();
                if (now - t0 > abortMs * 1_000_000L) throw new IllegalStateException("the load passed ingest.abortHours after " + (i + 1) + " adds");
                if (t.health() != TieredIndex.Health.OK) throw new IllegalStateException("the maintenance is " + t.health(), t.lastError());
                if (now - line > 60_000_000_000L) {
                    line = now;
                    ScaleGate.say(ScaleGate.f("LOAD added=%d seconds=%.0f", i + 1, (now - t0) / 1e9));
                }
            }
        }
        settle(t, abortMs, "after the load");
        ScaleGate.say(ScaleGate.f("LOADED rows=%d seconds=%.1f", n, (System.nanoTime() - t0) / 1e9));
        sweep(t, s, state, truth, seed, "afterLoad", efs);
        t.reconfigure(Map.of("graph.efSearch", Integer.toString(defaultEf), "compactEfSearch", Integer.toString(defaultCompactEf)));

        int[] order = order(n, seed);
        for (int i = 0; i < s.replaced; i++) {
            int row = s.freshRow(i, order);
            t.add(order[i], s.base.get(row, buf));
            state.put(order[i], row);
        }
        for (int i = s.replaced; i < s.replaced + s.deleted; i++) {
            if (!t.delete(order[i])) throw new IllegalStateException("delete of the live id " + order[i] + " said it was not there");
            state.row[order[i]] = -1;
        }
        settle(t, abortMs, "after the churn");
        ScaleGate.say(ScaleGate.f("CHURNED replaced=%d deleted=%d live=%d", s.replaced, s.deleted, t.size()));
        sweep(t, s, state, s.exact(state, new double[0])[0], seed, "afterChurn", efs);
        t.close();
        ScaleGate.say("EFSWEEP-DONE seed=" + seed);
        return 0;
    }

    private static void sweep(TieredIndex t, ScaleGate.Setup s, ScaleGate.State state, long[][] truth, long seed, String phase, int[] efs) {
        Map<String, Long> m = t.metrics();
        ScaleGate.say("LAYOUT phase=" + phase + " segments=" + m.get("tiervec.segments") + " tailLimit=" + m.get("tiervec.tailLimit"));
        for (int ef : efs) {
            t.reconfigure(Map.of("graph.efSearch", Integer.toString(ef), "compactEfSearch", Integer.toString(ef))); // the same beam in a heap and in a compact segment
            ScaleGate.Cell c = s.cell(phase + "-ef" + ef, t, state, truth, null);
            ScaleGate.say(
                ScaleGate.f(
                    "EFSWEEP seed=%d phase=%s ef=%d recall=%.6f wrongHits=%d p50Ms=%.3f p99Ms=%.3f",
                    seed,
                    phase,
                    ef,
                    c.recall(),
                    c.wrong(),
                    Bench.pct(c.lat(), .5) / 1e6,
                    Bench.pct(c.lat(), .99) / 1e6
                )
            );
        }
    }

    /** waits until no seal or merge is due; fails when the maintenance fails or the time is over */
    private static void settle(TieredIndex t, long timeoutMs, String when) {
        long start = System.nanoTime();
        while (!t.awaitIdle(1000)) {
            if (t.health() != TieredIndex.Health.OK) throw new IllegalStateException("the maintenance is " + t.health() + " " + when, t.lastError());
            if (System.nanoTime() - start > timeoutMs * 1_000_000L) throw new IllegalStateException(
                "the tier was not idle " + when + " within " + timeoutMs / 1000 + " s"
            );
        }
    }

    /** the permutation of ScaleGate.Setup#order, with the seed of the run */
    static int[] order(int n, long seed) {
        int[] order = new int[n];
        for (int i = 0; i < n; i++) order[i] = i;
        SplittableRandom r = new SplittableRandom(seed);
        for (int i = n - 1; i > 0; i--) {
            int j = r.nextInt(i + 1),
                x = order[i];
            order[i] = order[j];
            order[j] = x;
        }
        return order;
    }
}
