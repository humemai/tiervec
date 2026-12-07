package com.humemai.vec.harness;

import com.humemai.vec.GraphIndex;
import com.humemai.vec.Metric;
import com.humemai.vec.Quant;
import com.humemai.vec.TieredIndex;

import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.Paths;
import java.util.ArrayList;
import java.util.List;
import java.util.Map;
import java.util.SplittableRandom;

/**
 * TierP99Test (queue line ownvec-tier-p99-test, script harness/test-tier-p99.sh; README, "Tier p99 under heavy inserts: rules T13 to T16"). Synthetic data (24 dimensions, L2) except part E.
 *  A  the task log of TieredIndex.stats(): one slot per finished seal or merge, kinds and counts equal the counters, start before end, inside a System.nanoTime() bracket taken by the test (the harness clock),
 *     ordered and non-overlapping (one worker, one work lock), nothing dropped.
 *  B  the same with a second thread calling sealNow() against the worker: the tasks still do not overlap and stay ordered.
 *  C  the seal throttle (setSealRatePerSec, TierShims knob sealRate): default 0, a seal of 600 rows at 2000 inserts per second with one build thread takes at least 0.2 s.
 *  D  TierShims.statsFields renders the task log as ";" joined text, TierShims.configFields lists the Config in force (cfg_buildThreads, cfg_maxSegments, cfg_sealRatePerSec).
 *  E  Bench.mixed end to end on sift128 n=3000 in p99 mode (heavy phase 300 x 20, tailLimit 500, cap 2) and in dry mode: the new columns, the trace file (line counts per phase, times inside the loop window), the System.gc()
 *     marks, the task log inside the loop window, the Config in force, p99.9 and max ordered, the dry arm adding nothing; when OWNVEC_GCLOG is set (the script starts this JVM with the GC log flags in
 *     JAVA_TOOL_OPTIONS, the way suite.sh does) the log exists and holds a Full GC pause and safepoint records. The dataset files are needed: a missing file FAILS, never skips.
 * Prints PASS or FAIL per check and a last line with the counts; exit code 1 on any failure or on fewer checks than expected.
 */
public final class TierP99Test {
    static final int MIN_CHECKS = 30;
    static final int DIM = 24;
    static int checks = 0, failures = 0;

    static void check(String name, boolean ok, String detail) {
        checks++;
        if (ok) System.out.println("PASS " + name);
        else { failures++; System.out.println("FAIL " + name + " " + detail); }
    }

    static float[] vec(long id) {
        final SplittableRandom r = new SplittableRandom(id * 0x9E3779B97F4A7C15L + 777L);
        final float[] v = new float[DIM];
        for (int i = 0; i < DIM; i++) v[i] = (float) r.nextGaussian();
        return v;
    }

    static TieredIndex.Config cfg(int tailLimit, int maxSegments, int mergeFan, int buildThreads) {
        return new TieredIndex.Config(tailLimit, 0L, 100, maxSegments, mergeFan, 0.3, 0, 4, Quant.NONE, GraphIndex.Params.defaults(), buildThreads);
    }

    /** every task of the log: start before end, ordered by start, and each starts after the previous one ended */
    static boolean ordered(TieredIndex.Stats s) {
        final long[] a = s.taskStartNs(), b = s.taskEndNs();
        for (int i = 0; i < a.length; i++) {
            if (a[i] >= b[i]) return false;
            if (i > 0 && a[i] < b[i - 1]) return false;
        }
        return true;
    }

    static int count(int[] x, int v) {
        int n = 0;
        for (final int y : x) if (y == v) n++;
        return n;
    }

    static void taskLogTests() throws Exception {
        final long before = System.nanoTime();
        final TieredIndex ix = new TieredIndex(DIM, Metric.L2, cfg(200, 2, 2, 2));
        try {
            for (long i = 0; i < 2000; i++) ix.add(i, vec(i));
            final boolean idle = ix.awaitIdle(120_000);
            final long after = System.nanoTime();
            final TieredIndex.Stats s = ix.stats();
            check("A1 the index went idle", idle, "awaitIdle timed out");
            check("A2 the log holds one slot per seal and merge, at least 3", s.taskKinds().length == s.seals() + s.merges() && s.taskKinds().length >= 3 && s.taskStartNs().length == s.taskKinds().length
                && s.taskEndNs().length == s.taskKinds().length && s.taskRows().length == s.taskKinds().length, "slots " + s.taskKinds().length + " seals " + s.seals() + " merges " + s.merges());
            check("A3 kind 1 count equals seals, kind 2 count equals merges, at least one merge at cap 2", count(s.taskKinds(), 1) == s.seals() && count(s.taskKinds(), 2) == s.merges() && s.merges() >= 1, "kinds " + java.util.Arrays.toString(s.taskKinds()));
            boolean inside = true, rows = true;
            for (int i = 0; i < s.taskKinds().length; i++) {
                if (s.taskStartNs()[i] < before || s.taskEndNs()[i] > after) inside = false;
                if (s.taskRows()[i] <= 0) rows = false;
            }
            check("A4 every stamp lies inside the nanoTime bracket of the test and every task built rows", inside && rows, "inside " + inside + " rows " + rows);
            check("A5 start before end, ordered, non-overlapping, nothing dropped", ordered(s) && s.taskDropped() == 0, "dropped " + s.taskDropped());
        } finally {
            ix.close();
        }
    }

    static void concurrentTests() throws Exception {
        final TieredIndex ix = new TieredIndex(DIM, Metric.L2, cfg(300, 8, 4, 2));
        try {
            final Throwable[] err = new Throwable[1];
            final Thread th = new Thread(() -> {
                for (int k = 0; k < 6; k++) {
                    try { Thread.sleep(20); ix.sealNow(); } catch (Throwable e) { err[0] = e; }
                }
            });
            th.start();
            for (long i = 0; i < 3000; i++) ix.add(i, vec(i));
            th.join();
            final boolean idle = ix.awaitIdle(120_000);
            final TieredIndex.Stats s = ix.stats();
            check("B1 no error on the sealNow thread and the index went idle", err[0] == null && idle, String.valueOf(err[0]));
            check("B2 the log holds every seal and merge, at least 4 tasks", s.taskKinds().length == s.seals() + s.merges() && s.taskKinds().length >= 4, "slots " + s.taskKinds().length);
            check("B3 tasks of the worker and of the sealNow thread do not overlap and stay ordered", ordered(s), "overlap or disorder");
        } finally {
            ix.close();
        }
    }

    static void throttleTests() throws Exception {
        final TieredIndex ix = new TieredIndex(DIM, Metric.L2, cfg(100000, 8, 4, 1));
        try {
            check("C1 the default seal rate is 0 (unthrottled)", ix.sealRatePerSec() == 0, String.valueOf(ix.sealRatePerSec()));
            for (long i = 0; i < 600; i++) ix.add(i, vec(i));
            ix.setSealRatePerSec(2000);
            check("C2 the setter changes the rate, a negative value means 0", ix.sealRatePerSec() == 2000, String.valueOf(ix.sealRatePerSec()));
            ix.sealNow();
            final TieredIndex.Stats s = ix.stats();
            final double sec = s.taskKinds().length == 1 ? (s.taskEndNs()[0] - s.taskStartNs()[0]) / 1e9 : -1;
            check("C3 one seal of 600 rows was logged", s.taskKinds().length == 1 && s.taskKinds()[0] == 1 && s.taskRows()[0] == 600, "slots " + s.taskKinds().length);
            check("C4 a seal of 600 rows at 2000 inserts per second with one build thread takes at least 0.2 s", sec >= 0.2, "seconds " + sec);
            ix.setSealRatePerSec(-5);
            check("C5 a negative rate means 0", ix.sealRatePerSec() == 0, String.valueOf(ix.sealRatePerSec()));
        } finally {
            ix.close();
        }
    }

    static Object val(Object[] kv, String k) {
        for (int i = 0; i + 1 < kv.length; i += 2) if (kv[i].equals(k)) return kv[i + 1];
        return null;
    }

    static void shimTests() throws Exception {
        final TieredIndex ix = new TieredIndex(DIM, Metric.L2, cfg(150, 8, 4, 1));
        try {
            for (long i = 0; i < 700; i++) ix.add(i, vec(i));
            ix.awaitIdle(120_000);
            ix.setSealRatePerSec(1234);
            final TieredIndex.Stats s = ix.stats();
            final Object[] sf = TierShims.statsFields(ix);
            final Object st = val(sf, "tier_taskStartNs"), kd = val(sf, "tier_taskKinds");
            check("D1 statsFields renders the long[] task log as ';' joined text with one number per task", st instanceof String && ((String) st).split(";").length == s.taskKinds().length && s.taskKinds().length >= 2, String.valueOf(st));
            check("D2 statsFields renders the int[] kinds the same way and keeps tier_taskDropped a number", kd instanceof String && ((String) kd).split(";").length == s.taskKinds().length && val(sf, "tier_taskDropped") instanceof Number, String.valueOf(kd));
            final Object[] cf = TierShims.configFields(ix);
            check("D3 configFields lists the Config in force: buildThreads 1, maxSegments 8, mergeFan 4", Integer.valueOf(1).equals(val(cf, "cfg_buildThreads")) && Integer.valueOf(8).equals(val(cf, "cfg_maxSegments")) && Integer.valueOf(4).equals(val(cf, "cfg_mergeFan")), java.util.Arrays.toString(cf));
            check("D4 configFields lists the seal rate set by the setter and the tail quant as text", Integer.valueOf(1234).equals(val(cf, "cfg_sealRatePerSec")) && "NONE".equals(val(cf, "cfg_tailQuant")), java.util.Arrays.toString(cf));
        } finally {
            ix.close();
        }
    }

    static Map<String, String> lastRow(Path results) throws Exception {
        final List<String> lines = Files.readAllLines(results);
        return Json.parse(lines.get(lines.size() - 1));
    }

    static long[] longs(String s) {
        final String[] p = s.isEmpty() ? new String[0] : s.split(";");
        final long[] r = new long[p.length];
        for (int i = 0; i < p.length; i++) r[i] = Long.parseLong(p[i]);
        return r;
    }

    static int lines(Path f, String prefix) throws Exception {
        int n = 0;
        for (final String l : Files.readAllLines(f)) if (l.startsWith(prefix)) n++;
        return n;
    }

    static void benchTests(Path dir) throws Exception {
        final Path results = dir.resolve("mixed.jsonl"), trace1 = dir.resolve("trace-1.csv"), trace2 = dir.resolve("trace-2.csv");
        Bench.main(new String[] {"mixed", "--dataset", "sift128", "--n", "3000", "--nq", "200", "--index", "tier", "--ctor", "maxSegments=2,mergeFan=2,tailLimit=500", "--turns", "300", "--insertsPerTurn", "20",
            "--p99", "1", "--quietQueries", "400", "--arm", "t1", "--rep", "1", "--traceOut", trace1.toString(), "--results", results.toString()});
        final Map<String, String> r = lastRow(results);
        check("E1 p99 mode row: p99_mode 1, arm t1, rep 1, quiet_pre_n and quiet_post_n 400", "1".equals(r.get("p99_mode")) && "t1".equals(r.get("arm")) && "1".equals(r.get("rep")) && "400".equals(r.get("quiet_pre_n")) && "400".equals(r.get("quiet_post_n")), String.valueOf(r.get("quiet_pre_n")));
        check("E2 heavy phase: loop_adds 6000, fresh_hit_rate 1.0, no failure", "6000".equals(r.get("loop_adds")) && Double.parseDouble(r.get("fresh_hit_rate")) > 0.9999 && "0".equals(r.get("tier_failures")), r.get("loop_adds") + " " + r.get("fresh_hit_rate") + " " + r.get("tier_failures"));
        check("E3 trace: 400 pre, 1200 loop and 400 post lines", Files.exists(trace1) && lines(trace1, "Q,pre,") == 400 && lines(trace1, "Q,loop,") == 1200 && lines(trace1, "Q,post,") == 400, "pre " + lines(trace1, "Q,pre,") + " loop " + lines(trace1, "Q,loop,"));
        final long l0 = Long.parseLong(r.get("loop_t0_ns")), l1 = Long.parseLong(r.get("loop_t1_ns"));
        boolean inLoop = true;
        for (final String l : Files.readAllLines(trace1)) {
            if (!l.startsWith("Q,loop,")) continue;
            final String[] p = l.split(",");
            final long t0 = Long.parseLong(p[5]);
            if (t0 < l0 || t0 > l1) inLoop = false;
        }
        check("E4 every loop query starts inside the loop window and the window is ordered", l0 < l1 && inLoop, l0 + " " + l1);
        final long[] marks = longs(r.get("gc_marks_ns").replace(':', ';'));
        boolean mk = marks.length >= 16 && marks.length % 2 == 0;
        for (int i = 0; i + 1 < marks.length; i += 2) if (marks[i] >= marks[i + 1]) mk = false;
        check("E5 at least 8 System.gc() marks (6 of the two heap readings, 2 calibration calls), each start before its end", mk, "numbers " + marks.length);
        final long[] ts = longs(r.get("tier_taskStartNs"));
        int inWin = 0;
        for (final long t : ts) if (t >= l0 && t <= l1) inWin++;
        check("E6 the task log has tasks started inside the loop window (tailLimit 500, 6000 inserts)", inWin >= 1, "tasks " + ts.length + " in window " + inWin);
        check("E7 the Config in force: cfg_maxSegments 2, cfg_mergeFan 2, cfg_buildThreads present", "2".equals(r.get("cfg_maxSegments")) && "2".equals(r.get("cfg_mergeFan")) && r.containsKey("cfg_buildThreads") && "500".equals(r.get("cfg_tailLimit")), String.valueOf(r.get("cfg_maxSegments")));
        final double p99 = Double.parseDouble(r.get("q_p99_us")), p999 = Double.parseDouble(r.get("q_p999_us")), mx = Double.parseDouble(r.get("q_max_us"));
        check("E8 q p99, p99.9 and max are ordered and positive", p99 > 0 && p999 >= p99 && mx >= p999, p99 + " " + p999 + " " + mx);
        check("E9 collector beans, GC counters, JIT, CPU and allocation columns are present", !r.get("gc_beans").isEmpty() && r.containsKey("gc_count_loop") && r.containsKey("jit_ms_loop") && Double.parseDouble(r.get("loop_cores_busy")) >= 0
            && Double.parseDouble(r.get("q_alloc_mean_b")) >= 0 && r.containsKey("loop_alloc_mb") && !r.get("jvm_flags").isEmpty(), String.valueOf(r.get("gc_beans")));
        check("E10 the row keeps the existing mixed columns (q_p50_us, ins_p99_us, loop_seals, tier_start_segments, the per-phase q_p99_quiet_us)", r.containsKey("q_p50_us") && r.containsKey("ins_p99_us") && r.containsKey("loop_seals") && r.containsKey("tier_start_segments") && r.containsKey("q_p99_quiet_us"), "missing column");
        final String gl = System.getenv("OWNVEC_GCLOG");
        if (gl != null && !gl.isEmpty()) {
            final Path g = Paths.get(gl);
            String txt = "";
            if (Files.exists(g)) txt = Files.readString(g);
            check("E11 the GC log written through JAVA_TOOL_OPTIONS exists and holds a Full GC pause (System.gc()) and safepoint records", Files.exists(g) && Files.size(g) > 0 && txt.contains("Pause Full") && txt.contains("Safepoint"), "log " + gl + " size " + (Files.exists(g) ? Files.size(g) : -1));
            check("E12 the row names the GC log path", gl.equals(r.get("gclog_path")), String.valueOf(r.get("gclog_path")));
        } else {
            check("E11 OWNVEC_GCLOG is set by the script", false, "the script must export OWNVEC_GCLOG and JAVA_TOOL_OPTIONS");
        }
        Bench.main(new String[] {"mixed", "--dataset", "sift128", "--n", "3000", "--nq", "200", "--index", "tier", "--ctor", "maxSegments=2,mergeFan=2,tailLimit=500", "--turns", "300", "--insertsPerTurn", "20",
            "--p99", "1", "--quietQueries", "400", "--arm", "dry1", "--rep", "1", "--dryInserts", "1", "--traceOut", trace2.toString(), "--results", results.toString()});
        final Map<String, String> d = lastRow(results);
        check("E13 dry run: dry_inserts 1, loop_adds 0, no seal or merge in the loop, fresh_hit_rate null", "1".equals(d.get("dry_inserts")) && "0".equals(d.get("loop_adds")) && "0".equals(d.get("loop_seals")) && "0".equals(d.get("loop_merges")) && "null".equals(d.get("fresh_hit_rate")),
            d.get("dry_inserts") + " " + d.get("loop_adds") + " " + d.get("loop_seals") + " " + d.get("fresh_hit_rate"));
        check("E14 dry run: the trace has the same line counts and the index size did not grow", lines(trace2, "Q,loop,") == 1200 && lines(trace2, "Q,pre,") == 400 && "3000".equals(d.get("final_size")), "size " + d.get("final_size"));
        final List<String> all = Files.readAllLines(results);
        check("E15 two rows in the results file after the header line", all.size() == 3, "lines " + all.size());
    }

    public static void main(String[] args) throws Exception {
        final String td = System.getenv("OWNVEC_TEST_DIR");
        final Path dir = td != null && !td.isEmpty() ? Paths.get(td) : Files.createTempDirectory("p99test");
        Files.createDirectories(dir);
        final List<String> stages = new ArrayList<>(List.of("A", "B", "C", "D", "E"));
        for (final String st : stages) {
            try {
                switch (st) {
                    case "A": taskLogTests(); break;
                    case "B": concurrentTests(); break;
                    case "C": throttleTests(); break;
                    case "D": shimTests(); break;
                    default: benchTests(dir); break;
                }
            } catch (Throwable e) {
                e.printStackTrace(System.out);
                check("stage " + st + " ran without an exception", false, e.toString());
            }
        }
        System.out.println("TierP99Test checks=" + checks + " failures=" + failures);
        if (failures > 0 || checks < MIN_CHECKS) { System.out.println("FAIL (expected at least " + MIN_CHECKS + " checks)"); System.exit(1); }
        System.out.println("ALL PASS");
        System.exit(0);
    }
}
