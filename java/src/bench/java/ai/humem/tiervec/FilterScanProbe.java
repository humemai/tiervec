package ai.humem.tiervec;

import java.util.Arrays;
import java.util.LinkedHashMap;
import java.util.Map;
import java.util.function.LongPredicate;

/**
 * Where the time of a filtered search goes when the exact scan answers (issue #321, the filtered p99 at share 0.01 of the 10,000,000-row gate):
 * the rows of the gate are loaded into a hosted {@link TieredIndex}, then for each allowed share the p50 and p99 of filtered searches are printed
 * together with the cost of the predicate alone over every id ({@code PROBE-PREDICATE}), so that the time per row of the scan can be split into the
 * predicate calls (every row) and the work on the rows that pass. Same options as {@link EfSweep}, and {@code --shares 0.5,0.1,0.01,0.001}.
 * It checks no bar and writes no verdict.
 */
public final class FilterScanProbe {
    private FilterScanProbe() {}

    public static void main(String[] args) throws Exception {
        Map<String, String> o = ScaleGate.defaults();
        o.put("shares", "0.5,0.1,0.01,0.001");
        o.put("passes", "3");
        Map<String, String> sets = new LinkedHashMap<>();
        for (int i = 0; i < args.length; i += 2) {
            if (i + 1 >= args.length
                    || !args[i].startsWith("--")
                    || !(args[i].equals("--set") || o.containsKey(args[i].substring(2)))) {
                System.err.println("bad option " + args[i] + " (options are --key value pairs: " + o.keySet()
                        + ", and --set key=value)");
                System.exit(2);
            }
            if (args[i].equals("--set")) {
                int eq = args[i + 1].indexOf('=');
                sets.put(args[i + 1].substring(0, eq), args[i + 1].substring(eq + 1));
            } else {
                o.put(args[i].substring(2), args[i + 1]);
            }
        }
        o.put("mode", "study");
        ScaleGate.Setup s = new ScaleGate.Setup(o, sets);
        ScaleGate.Host host = new ScaleGate.Host(s.budget, s.threads);
        TieredIndex t = new TieredIndex(s.dim, s.metric, s.config, host);
        t.checkpoint(java.nio.file.Path.of(o.get("dir")).resolve("index"));
        float[] buf = new float[s.dim];
        int n = s.n;
        for (int i = 0; i < n; i++) t.add(i, s.base.get(i, buf));
        while (!t.awaitIdle(1000))
            if (t.health() != TieredIndex.Health.OK)
                throw new IllegalStateException("maintenance " + t.health(), t.lastError());
        Map<String, Long> m = t.metrics();
        ScaleGate.say("PROBE-LAYOUT rows=" + n + " dim=" + s.dim + " segments=" + m.get("tiervec.segments") + " tuning="
                + sets);
        int passes = Integer.parseInt(o.get("passes"));
        for (String sh : o.get("shares").split(",")) {
            double share = Double.parseDouble(sh.trim());
            LongPredicate allow = Bench.allow(share, 42 ^ 0x7A11E5L);
            for (float[] q : s.qs) t.search(q, s.k, allow);
            long[] lat = new long[passes * s.qs.length];
            for (int i = 0; i < lat.length; i++) {
                long a = System.nanoTime();
                t.search(s.qs[i % s.qs.length], s.k, allow);
                lat[i] = System.nanoTime() - a;
            }
            Arrays.sort(lat);
            ScaleGate.say(ScaleGate.f(
                    "PROBE-FILTERED share=%s p50Ms=%.3f p99Ms=%.3f",
                    sh.trim(), Bench.pct(lat, .5) / 1e6, Bench.pct(lat, .99) / 1e6));
        }
        for (String sh : o.get("shares").split(",")) {
            LongPredicate allow = Bench.allow(Double.parseDouble(sh.trim()), 42 ^ 0x7A11E5L);
            long best = Long.MAX_VALUE;
            long passed = 0;
            for (int rep = 0; rep < 20; rep++) {
                long a = System.nanoTime();
                long c = 0;
                for (int id = 0; id < n; id++) if (allow.test(id)) c++;
                best = Math.min(best, System.nanoTime() - a);
                passed = c;
            }
            ScaleGate.say(ScaleGate.f(
                    "PROBE-PREDICATE share=%s rows=%d passed=%d bestMs=%.3f nsPerRow=%.2f",
                    sh.trim(), n, passed, best / 1e6, (double) best / n));
        }
        t.close();
        ScaleGate.say("PROBE-DONE");
    }
}
