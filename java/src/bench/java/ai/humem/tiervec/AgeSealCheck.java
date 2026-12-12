package ai.humem.tiervec;

import java.io.IOException;
import java.io.InputStream;
import java.io.InputStreamReader;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.Arrays;
import java.util.Locale;
import java.util.Map;
import java.util.Properties;
import java.util.SplittableRandom;
import java.util.concurrent.Executor;

/**
 * The size-threshold screen S26 (docs/SCREEN-IDEAS.md, issue #275): the seal by age of the library itself, on the real clock, for the case
 * that the screen replays on a clock of its own ({@code MemoryArm.Tier}). A tier with {@code smallLimit} 100 and {@code tailAgeMs} 50 gets
 * 150 rows, and then one row at a time with a pause of 150 ms after each; the host calls {@code maintain()} after the pause, as its timer
 * would. It prints the segments after each step, and exits with 1 unless the load and each later row were sealed, every row is kept and the
 * tail is empty. Since the merge policy of #353 the 1-row segments of the later rows are merged again, so the shape of the segments and the
 * count of merges are printed and not checked. It changes nothing in the library and decides nothing.
 *
 * <p>{@code work BARS} (issue #297) counts the graph rows that the same tier builds per row written, on the library's own clock: a slow writer
 * (one row, then a pause longer than {@code tailAgeMs}, then {@code maintain()}) against the same rows with the seal by age off. It prints
 * {@code AGE-WORK} lines (counts only) and checks them against the bars file (results/297/bars.properties): the rows were all kept, the seal by
 * age ran, the ratio of the rows built per row written stays under a bound that today's code meets, and, once {@code target.enforced} is true,
 * under the bound that a fix of #297 is to meet. The exit code is 1 when an enforced bar is missed.
 */
public final class AgeSealCheck {
    private AgeSealCheck() {}

    public static void main(String[] args) throws Exception {
        if (args.length == 2 && args[0].equals("work")) System.exit(work(Path.of(args[1])));
        if (args.length != 0) {
            System.err.println("use: AgeSealCheck | AgeSealCheck work BARS");
            System.exit(2);
        }
        HostEnv inline = new HostEnv() {
            @Override
            public Executor executor() {
                return Runnable::run;
            }

            @Override
            public Permit acquireBuild(BuildKind kind, long estimatedPeakBytes) {
                return () -> {};
            }
        };
        TieredIndex.Config c = TieredIndex.Config.fromMap(
                Map.of("smallLimit", "100", "tailLimit", "2000", "tailAgeMs", "50", "buildThreads", "1"));
        int dim = 16, single = 5;
        SplittableRandom r = new SplittableRandom(1);
        TieredIndex t = new TieredIndex(dim, Metric.COSINE, c, inline);
        boolean ok;
        try {
            for (int i = 0; i < 150; i++) t.add(i, unit(r, dim));
            System.out.println("AGE-SEAL step=load rows=150 segments=" + Arrays.toString(t.segmentSizes()) + " tail="
                    + t.stats().tailSize());
            Thread.sleep(150);
            t.maintain();
            System.out.println("AGE-SEAL step=pause segments=" + Arrays.toString(t.segmentSizes()) + " tail="
                    + t.stats().tailSize());
            boolean eachSealed = true;
            for (int j = 0; j < single; j++) {
                long sealsBefore = t.stats().seals();
                t.add(1000 + j, unit(r, dim));
                Thread.sleep(150);
                t.maintain();
                eachSealed &= t.stats().seals() == sealsBefore + 1 && t.stats().tailSize() == 0;
                System.out.println("AGE-SEAL step=row" + (j + 1) + " segments=" + Arrays.toString(t.segmentSizes())
                        + " tail=" + t.stats().tailSize());
            }
            // the load may already be sealed by age in parts (once 100 rows are live, a tail older than 50 ms is due),
            // so only its total is checked
            TieredIndex.Stats s = t.stats();
            ok = eachSealed
                    && s.tailSize() == 0
                    && s.sealedVectors() == 150 + single
                    && Arrays.stream(t.segmentSizes()).sum() == 150 + single;
            System.out.println(
                    "AGE-SEAL result=" + (ok ? "OK" : "DIFFERENT") + " seals=" + s.seals() + " merges=" + s.merges()
                            + " sealedVectors=" + s.sealedVectors()
                            + " expected=the 150 rows of the load sealed, then each of " + single
                            + " rows sealed by age on its own, all " + (150 + single) + " rows in segments");
        } finally {
            t.close();
        }
        if (!ok) System.exit(1);
    }

    /** what one arm of {@link #work} counted */
    record Count(
            String arm,
            long adds,
            long seals,
            long merges,
            long sealedVectors,
            long mergedVectors,
            int segments,
            int tail,
            int live,
            int lost) {
        double builtPerRow() {
            return (double) (sealedVectors + mergedVectors) / adds;
        }

        String line() {
            return "AGE-WORK arm=" + arm + " adds=" + adds + " seals=" + seals + " merges=" + merges + " sealedVectors="
                    + sealedVectors + " mergedVectors=" + mergedVectors + " rowsBuiltPerRowWritten="
                    + String.format(Locale.ROOT, "%.4f", builtPerRow()) + " segments=" + segments + " tail=" + tail
                    + " live=" + live + " lost=" + lost;
        }
    }

    /**
     * One arm: {@code rows} rows of one writer, the first {@code smallLimit} at once and then one at a time. With {@code ageMs} above 0 the writer
     * pauses {@code ageMs} + 5 ms after each row and calls {@code maintain()}, as a host's timer would; the arm without the seal by age does not wait.
     * At the end every {@code step}th row asks for itself and must be its first answer.
     */
    static Count arm(String name, int rows, int dim, int smallLimit, int tailLimit, long ageMs, int step)
            throws InterruptedException {
        HostEnv inline = new HostEnv() {
            @Override
            public Executor executor() {
                return Runnable::run;
            }

            @Override
            public Permit acquireBuild(BuildKind kind, long estimatedPeakBytes) {
                return () -> {};
            }
        };
        TieredIndex.Config c = TieredIndex.Config.fromMap(Map.of(
                "smallLimit",
                Integer.toString(smallLimit),
                "tailLimit",
                Integer.toString(tailLimit),
                "tailAgeMs",
                Long.toString(ageMs),
                "buildThreads",
                "1"));
        TieredIndex t = new TieredIndex(dim, Metric.COSINE, c, inline);
        try {
            SplittableRandom r = new SplittableRandom(1);
            for (int i = 0; i < rows; i++) {
                t.add(i, unit(r, dim));
                if (i >= smallLimit) {
                    if (ageMs > 0) Thread.sleep(ageMs + 5);
                    t.maintain();
                }
            }
            int lost = 0;
            SplittableRandom again = new SplittableRandom(1);
            for (int i = 0; i < rows; i++) {
                float[] v = unit(again, dim);
                if (i % step != 0) continue;
                Hit[] h = t.search(v, 1, null);
                if (h.length == 0 || h[0].id() != i) lost++;
            }
            TieredIndex.Stats s = t.stats();
            return new Count(
                    name,
                    s.adds(),
                    s.seals(),
                    s.merges(),
                    s.sealedVectors(),
                    s.mergedVectors(),
                    s.segments(),
                    s.tailSize(),
                    s.live(),
                    lost);
        } finally {
            t.close();
        }
    }

    static double bar(Properties p, String key) {
        String v = p.getProperty(key);
        if (v == null) throw new IllegalArgumentException("the bars file has no key " + key);
        return Double.parseDouble(v.trim());
    }

    static int failed;

    static void check(String name, boolean ok, boolean enforced, String detail) {
        String status = ok ? "PASS" : enforced ? "FAIL" : "NOT-MET";
        System.out.println("CHECK " + name + " " + detail + " status=" + status);
        if (!ok && enforced) failed++;
    }

    /** the checks of one pair of arms against the bars; the lines of the arms are printed by the caller */
    static int judge(Properties p, Count age, Count none) {
        failed = 0;
        int rows = (int) bar(p, "rows");
        check(
                "rows-kept",
                age.live == rows && none.live == rows && age.adds == rows && none.adds == rows,
                true,
                "live=" + age.live + "/" + none.live + " adds=" + age.adds + "/" + none.adds + " rows=" + rows);
        check("none-lost", age.lost == 0 && none.lost == 0, true, "lost=" + age.lost + "/" + none.lost);
        // the check means something only when the seal by age ran, and the control did not run it
        check(
                "age-sealed",
                age.seals >= bar(p, "age.minSeals") && none.seals <= bar(p, "none.maxSeals"),
                true,
                "seals=" + age.seals + "/" + none.seals + " bar=" + p.getProperty("age.minSeals") + "/"
                        + p.getProperty("none.maxSeals"));
        double ratio = age.builtPerRow() / none.builtPerRow();
        String r = String.format(Locale.ROOT, "%.3f", ratio);
        check(
                "ratio-not-worse",
                ratio <= bar(p, "regression.maxRatio"),
                true,
                "ratio=" + r + " bar<=" + p.getProperty("regression.maxRatio"));
        boolean enforced =
                Boolean.parseBoolean(p.getProperty("target.enforced", "false").trim());
        check(
                "ratio-target",
                ratio <= bar(p, "target.maxRatio"),
                enforced,
                "ratio=" + r + " bar<=" + p.getProperty("target.maxRatio") + " enforced=" + enforced);
        return failed;
    }

    static int work(Path barsFile) throws IOException, InterruptedException {
        Properties p = new Properties();
        try (InputStream in = Files.newInputStream(barsFile)) {
            p.load(new InputStreamReader(in, StandardCharsets.UTF_8));
        }
        int rows = (int) bar(p, "rows"),
                dim = (int) bar(p, "dim"),
                small = (int) bar(p, "smallLimit"),
                tail = (int) bar(p, "tailLimit"),
                step = (int) bar(p, "checkEvery");
        long age = (long) bar(p, "tailAgeMs");
        Count a = arm("age", rows, dim, small, tail, age, step), n = arm("none", rows, dim, small, tail, 0, step);
        System.out.println(a.line());
        System.out.println(n.line());
        int bad = judge(p, a, n);
        System.out.println("AGE-WORK-SUMMARY failed=" + bad);
        return bad == 0 ? 0 : 1;
    }

    private static float[] unit(SplittableRandom r, int dim) {
        float[] v = new float[dim];
        double n = 0;
        for (int i = 0; i < dim; i++) {
            v[i] = (float) (r.nextDouble() * 2 - 1);
            n += v[i] * v[i];
        }
        float s = (float) (1 / Math.sqrt(n));
        for (int i = 0; i < dim; i++) v[i] *= s;
        return v;
    }
}
