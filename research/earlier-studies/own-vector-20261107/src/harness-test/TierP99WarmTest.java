package com.humemai.vec.harness;

import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.Paths;
import java.util.ArrayList;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.TreeSet;

/**
 * TierP99WarmTest (queue line ownvec-tier-p99-warm-test; README "Tier p99 warm-up control: rule T21"): Bench.mixed --p99 1 --warmTurns 5 end to end on sift128 n=3000 and the same run without --warmTurns.
 * W1 the warmed row names its warm-up (warm_turns 5, warm_inserts 100, warm_queries 20, every warm turn found its own insert); W2 the timed loop is unchanged by it (loop_adds 6000, fresh_hit_rate 1.0, no failure,
 * 400 pre, 1200 loop and 400 post trace lines, the loop turns run 0 to 299); W3 the loop starts from 3000 + 100 vectors and ends at 3000 + 100 + 6000; W4 the unwarmed run has no warm column, loop_adds 6000 and ends at 9000
 * vectors, and the warmed row has exactly the columns of the unwarmed row plus the eight warm columns; W5 --warmTurns without --p99, with --insertRate and with a negative value is refused before the build.
 * Uses TierP99Test.lastRow, lines and longs (same package). Exit code 1 on any failure or fewer than the expected number of checks.
 */
public final class TierP99WarmTest {
    static final int MIN_CHECKS = 16;
    static int checks = 0, failures = 0;

    static void check(String name, boolean ok, String detail) {
        checks++;
        if (ok) System.out.println("PASS " + name);
        else { failures++; System.out.println("FAIL " + name + " " + detail); }
    }

    static void run(Path results, Path trace, String arm, String... extra) throws Exception {
        final List<String> a = new ArrayList<>(List.of("mixed", "--dataset", "sift128", "--n", "3000", "--nq", "200", "--index", "tier", "--ctor", "maxSegments=2,mergeFan=2,tailLimit=500", "--turns", "300", "--insertsPerTurn", "20",
            "--p99", "1", "--quietQueries", "400", "--arm", arm, "--rep", "1", "--traceOut", trace.toString(), "--results", results.toString()));
        a.addAll(List.of(extra));
        Bench.main(a.toArray(new String[0]));
    }

    static boolean refused(Map<String, String> m) {
        try {
            Bench.mixed(m);
            return false;
        } catch (IllegalArgumentException e) {
            return true;
        } catch (Exception e) {
            return false;
        }
    }

    public static void main(String[] args) throws Exception {
        final String td = System.getenv("OWNVEC_TEST_DIR");
        final Path dir = td != null && !td.isEmpty() ? Paths.get(td) : Files.createTempDirectory("p99warmtest");
        Files.createDirectories(dir);
        final Path results = dir.resolve("mixed.jsonl"), trace1 = dir.resolve("trace-warm.csv"), trace2 = dir.resolve("trace-cold.csv");
        try {
            run(results, trace1, "w1", "--warmTurns", "5");
            final Map<String, String> w = TierP99Test.lastRow(results);
            check("W1a warm row: p99_mode 1, arm w1, warm_turns 5, warm_inserts 100 (5 turns x 20), warm_queries 20", "1".equals(w.get("p99_mode")) && "w1".equals(w.get("arm")) && "5".equals(w.get("warm_turns")) && "100".equals(w.get("warm_inserts")) && "20".equals(w.get("warm_queries")),
                w.get("warm_turns") + " " + w.get("warm_inserts") + " " + w.get("warm_queries"));
            check("W1b every warm turn found the vector it had just inserted (warm_fresh_hits 5), warm_s and warm_settle_ms are present and not negative", "5".equals(w.get("warm_fresh_hits")) && Double.parseDouble(w.get("warm_s")) > 0 && Double.parseDouble(w.get("warm_settle_ms")) >= 0, w.get("warm_fresh_hits") + " " + w.get("warm_s"));
            check("W1c warm_note names the size difference (100 more vectors) and the quiet_pre order", w.get("warm_note") != null && w.get("warm_note").contains("100 more than an unwarmed run") && w.get("warm_note").contains("before the warm-up"), String.valueOf(w.get("warm_note")));
            check("W2a the timed loop is the heavy phase: loop_adds 6000 counted after the warm-up, fresh_hit_rate 1.0, no failure", "6000".equals(w.get("loop_adds")) && Double.parseDouble(w.get("fresh_hit_rate")) > 0.9999 && "0".equals(w.get("tier_failures")), w.get("loop_adds") + " " + w.get("fresh_hit_rate") + " " + w.get("tier_failures"));
            check("W2b trace: 400 pre, 1200 loop and 400 post lines", lines(trace1, "Q,pre,") == 400 && lines(trace1, "Q,loop,") == 1200 && lines(trace1, "Q,post,") == 400, "pre " + lines(trace1, "Q,pre,") + " loop " + lines(trace1, "Q,loop,") + " post " + lines(trace1, "Q,post,"));
            int tmin = Integer.MAX_VALUE, tmax = -1;
            final long l0 = Long.parseLong(w.get("loop_t0_ns")), l1 = Long.parseLong(w.get("loop_t1_ns"));
            final long p1 = Long.parseLong(w.get("pre_t1_ns"));
            boolean inLoop = true;
            for (final String l : Files.readAllLines(trace1)) {
                if (!l.startsWith("Q,loop,")) continue;
                final String[] p = l.split(",");
                final int turn = Integer.parseInt(p[3]);
                tmin = Math.min(tmin, turn); tmax = Math.max(tmax, turn);
                final long t0 = Long.parseLong(p[5]);
                if (t0 < l0 || t0 > l1) inLoop = false;
            }
            check("W2c the loop turns run 0 to 299 (the first 10 percent of the turns is the first 30 turns of the timed loop, not of the warm-up) and every loop query starts inside the loop window", tmin == 0 && tmax == 299 && inLoop && l0 < l1, tmin + " " + tmax + " " + inLoop);
            check("W2d quiet_pre ends before the loop starts (the baseline was taken before the warm-up and the loop)", p1 < l0, p1 + " " + l0);
            check("W3a the timed loop starts from 3000 + 100 vectors (loop_start_size 3100)", "3100".equals(w.get("loop_start_size")), w.get("loop_start_size"));
            check("W3b the index ends at 3000 + 100 + 6000 vectors (final_size 9100)", "9100".equals(w.get("final_size")), w.get("final_size"));
            check("W3c the loop counters were read after the warm-up: loop_start tier_start_tailSize is present and the tier ran tasks", w.containsKey("tier_start_tailSize") && w.containsKey("tier_start_segments"), "columns missing");

            run(results, trace2, "c1");
            final Map<String, String> c = TierP99Test.lastRow(results);
            check("W4a the unwarmed run has no warm column at all and no loop_start_size", !c.containsKey("warm_turns") && !c.containsKey("warm_inserts") && !c.containsKey("warm_note") && !c.containsKey("loop_start_size"), c.keySet().toString());
            check("W4b the unwarmed run is the old heavy phase: loop_adds 6000, final_size 9000, fresh_hit_rate 1.0", "6000".equals(c.get("loop_adds")) && "9000".equals(c.get("final_size")) && Double.parseDouble(c.get("fresh_hit_rate")) > 0.9999, c.get("loop_adds") + " " + c.get("final_size"));
            final Set<String> extra = new TreeSet<>(List.of("warm_turns", "warm_inserts", "warm_queries", "warm_fresh_hits", "warm_s", "warm_settle_ms", "loop_start_size", "warm_note"));
            final Set<String> wk = new TreeSet<>(w.keySet()), ck = new TreeSet<>(c.keySet());
            wk.removeAll(extra);
            check("W4c the warmed row has the columns of the unwarmed row plus exactly the eight warm columns", wk.equals(ck) && w.keySet().containsAll(extra), "warmed minus warm columns " + wk + " unwarmed " + ck);
            check("W4d two rows in the results file after the header line", Files.readAllLines(results).size() == 3, "lines " + Files.readAllLines(results).size());
        } catch (Throwable e) {
            e.printStackTrace(System.out);
            check("the end-to-end runs completed without an exception", false, e.toString());
        }
        check("W5a --warmTurns without --p99 is refused before the build", refused(Map.of("dataset", "sift128", "n", "3000", "index", "tier", "turns", "10", "warmTurns", "3")), "not refused");
        check("W5b --warmTurns with --insertRate is refused before the build", refused(Map.of("dataset", "sift128", "n", "3000", "index", "tier", "turns", "10", "p99", "1", "warmTurns", "3", "insertRate", "100")), "not refused");
        check("W5c a negative --warmTurns is refused before the build", refused(Map.of("dataset", "sift128", "n", "3000", "index", "tier", "turns", "10", "p99", "1", "warmTurns", "-1")), "not refused");
        System.out.println("TierP99WarmTest checks=" + checks + " failures=" + failures);
        if (failures > 0 || checks < MIN_CHECKS) { System.out.println("FAIL (expected at least " + MIN_CHECKS + " checks)"); System.exit(1); }
        System.out.println("ALL PASS");
        System.exit(0);
    }

    static int lines(Path f, String prefix) throws Exception { return TierP99Test.lines(f, prefix); }
}
