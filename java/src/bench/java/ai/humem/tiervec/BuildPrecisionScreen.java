package ai.humem.tiervec;

import java.io.IOException;
import java.lang.management.ManagementFactory;
import java.lang.management.MemoryPoolMXBean;
import java.lang.management.MemoryType;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.HashSet;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.Random;
import java.util.Set;
import java.util.stream.IntStream;

/**
 * The construction-precision screen S45 (issue #642, step 1), docs/SCREEN-IDEAS.md, "The construction precision screen". One sealed graph of
 * {@code --rows} rows is built by the library with {@link BuildPrecision} {@code --arm} ({@code fp32}, {@code fp16}, or {@code sq8}), adding the rows
 * one at a time in one thread, and searched with the library at every {@code ef} of the grid (SQ8 walk, fp32 rerank, the same for every arm). The
 * recall@10 is against an exact scan. The program writes {@code arm.tsv} (build seconds, bytes that construction reads per vector, heap) and
 * {@code curve.tsv} to {@code --out}. {@code --judge DIR} reads the three arm folders {@code DIR/fp32}, {@code DIR/fp16}, {@code DIR/sq8} and writes
 * {@code summary.md} with the bars. Arms run in their own JVM, so the heap of one is not in the other.
 *
 * <p>Options, each with a value: {@code --arm}, {@code --judge}, {@code --data} (a directory of {@link RealData}), {@code --rows}, {@code --queries},
 * {@code --seed}, {@code --out}, {@code --dim} (0: the dimension of the data; below it, the vectors are cut to their first dimensions before they are made unit
 * vectors, as {@link QuantRecall} does), and {@code --name} (the label of the data, as {@code dbpedia768}). The program refuses (exit status 2) a run whose dimension is not
 * the one {@code --dim} asks for or the one a label ending in digits names, and writes the dimension it used to {@code arm.tsv}. {@code --judge} reads the dimension of each arm and
 * refuses arms that differ from each other or from the same {@code --dim} and {@code --name}.
 */
public final class BuildPrecisionScreen {

    private static final int K = 10;
    private static final int[] GRID = { 10, 20, 30, 40, 60, 80, 100, 140, 200, 280, 400, 560, 800 };
    private static final double RECALL_DEFICIT = 0.005,
        TIME_RATIO = 2.0,
        FP16_BYTES = 0.51,
        SQ8_BYTES = 0.30;

    private static String f(double x, int digits) {
        return String.format(Locale.ROOT, "%." + digits + "f", x);
    }

    private static float[] unit(float[] q) {
        float[] u = q.clone();
        double nn = 0;
        for (float x : u) nn += (double) x * x;
        if (nn > 0) {
            float inv = (float) (1 / Math.sqrt(nn));
            for (int i = 0; i < u.length; i++) u[i] *= inv;
        }
        return u;
    }

    private static long used() {
        for (int i = 0; i < 3; i++) System.gc();
        Runtime r = Runtime.getRuntime();
        return r.totalMemory() - r.freeMemory();
    }

    private static long heapPeak() {
        long sum = 0;
        for (MemoryPoolMXBean b : ManagementFactory.getMemoryPoolMXBeans()) if (b.getType() == MemoryType.HEAP) sum += b.getPeakUsage().getUsed();
        return sum;
    }

    private static int arm(Map<String, String> o) throws IOException {
        String name = o.get("arm");
        BuildPrecision bp = switch (name) {
            case "fp32" -> BuildPrecision.FP32;
            case "fp16" -> BuildPrecision.FP16;
            case "sq8" -> BuildPrecision.SQ8;
            default -> null;
        };
        if (bp == null) {
            System.err.println("--arm is fp32, fp16, or sq8");
            return 2;
        }
        int rows = Integer.parseInt(o.get("rows")),
            nq = Integer.parseInt(o.get("queries"));
        long seed = Long.parseLong(o.get("seed"));
        Path out = Path.of(o.get("out"));
        Files.createDirectories(out);
        RealData real = RealData.open(Path.of(o.get("data")));
        if (real.metric() != Metric.COSINE) throw new IllegalArgumentException("this screen reads unit vectors for the cosine");
        int wanted = wantedDim(o);
        if (wanted > real.dim) throw new IllegalArgumentException("the data has " + real.dim + " dimensions, " + wanted + " asked");
        float[][] all = real.readVectors(rows),
            asked = real.readQueries(nq);
        if (wanted != 0 && wanted < real.dim) {
            for (int r = 0; r < rows; r++) all[r] = java.util.Arrays.copyOf(all[r], wanted);
            for (int q = 0; q < nq; q++) asked[q] = java.util.Arrays.copyOf(asked[q], wanted);
        }
        int dim = all[0].length;
        if (wanted != 0 && dim != wanted) throw new IllegalStateException("the run has " + dim + " dimensions, " + wanted + " asked");
        for (int r = 0; r < rows; r++) all[r] = unit(all[r]);
        for (int q = 0; q < nq; q++) asked[q] = unit(asked[q]);
        // the order of the rows depends on the seed only, so the three arms add the same rows in the same order
        Random random = new Random(seed * 7919 + 1);
        for (int i = rows - 1; i > 0; i--) {
            int j = random.nextInt(i + 1);
            float[] t = all[i];
            all[i] = all[j];
            all[j] = t;
        }
        System.out.println("DATA rows=" + rows + " dim=" + dim + " queries=" + nq + " arm=" + name + " seed=" + seed);

        long[][] truth = new long[nq][K];
        IntStream.range(0, nq)
            .parallel()
            .forEach(q -> {
                float[] u = asked[q];
                float[] best = new float[K];
                int[] at = new int[K];
                java.util.Arrays.fill(best, Float.NEGATIVE_INFINITY);
                for (int r = 0; r < rows; r++) {
                    float d = Kern.dot(u, 0, all[r], 0, dim);
                    if (d > best[K - 1]) {
                        int p = K - 1;
                        while (p > 0 && best[p - 1] < d) {
                            best[p] = best[p - 1];
                            at[p] = at[p - 1];
                            p--;
                        }
                        best[p] = d;
                        at[p] = r;
                    }
                }
                for (int i = 0; i < K; i++) truth[q][i] = at[i];
            });

        long before = used();
        for (MemoryPoolMXBean b : ManagementFactory.getMemoryPoolMXBeans()) b.resetPeakUsage();
        long t0 = System.nanoTime();
        GraphIndex gi = new GraphIndex(dim, Metric.COSINE, GraphIndex.Params.defaults().withSq8(true), bp);
        for (int id = 0; id < rows; id++) gi.add(id, all[id]);
        double buildSeconds = (System.nanoTime() - t0) / 1e9;
        SealedGraph g = gi.seal();
        long peak = heapPeak(),
            after = used();
        if (g.rowCount() != rows) throw new IllegalStateException("the graph holds " + g.rowCount() + " rows");

        // bytes of one vector in the arrays that construction reads, from the layout: fp32 row, fp16 row, or the codes with base, delta, and norm
        double readBytes = switch (bp) {
            case FP32 -> 4.0 * dim;
            case FP16 -> 2.0 * dim;
            case SQ8 -> dim + 12.0;
        };
        List<String> arm = new ArrayList<>(),
            curve = new ArrayList<>();
        arm.add("arm\trows\tdim\tseed\tbuildSeconds\tconstructionReadBytesPerVector\theapAfterBuild\theapPeakDuringBuild\tname");
        arm.add(String.join("\t", name, "" + rows, "" + dim, "" + seed, f(buildSeconds, 2), f(readBytes, 1), "" + (after - before), "" + peak, o.get("name")));
        curve.add("arm\tef\trecall");
        for (int ef : GRID) {
            double sum = 0;
            for (int q = 0; q < nq; q++) {
                Hit[] hits = g.search(asked[q], K, null, ef);
                Set<Long> want = new HashSet<>();
                for (long t : truth[q]) want.add(t);
                int hit = 0;
                for (Hit h : hits) if (want.contains(h.id())) hit++;
                sum += (double) hit / K;
            }
            curve.add(String.join("\t", name, "" + ef, f(sum / nq, 5)));
            System.out.println("RECALL arm=" + name + " ef=" + ef + " recall@10=" + f(sum / nq, 5));
        }
        System.out.println(
            "BUILD arm=" +
                name +
                " seconds=" +
                f(buildSeconds, 2) +
                " readBytesPerVector=" +
                f(readBytes, 1) +
                " heapAfter=" +
                (after - before) +
                " peak=" +
                peak
        );
        Files.write(out.resolve("arm.tsv"), arm);
        Files.write(out.resolve("curve.tsv"), curve);
        return 0;
    }

    private static Map<Integer, Double> curveOf(Path p) throws IOException {
        Map<Integer, Double> m = new LinkedHashMap<>();
        List<String> ls = Files.readAllLines(p);
        for (String l : ls.subList(1, ls.size())) {
            String[] c = l.split("\t");
            m.put(Integer.parseInt(c[1]), Double.parseDouble(c[2]));
        }
        return m;
    }

    private static String[] armOf(Path p) throws IOException {
        return Files.readAllLines(p).get(1).split("\t");
    }

    /** the first {@code ef} of the grid at which the curve reaches the target, or -1 */
    private static int reach(Map<Integer, Double> c, double target) {
        for (Map.Entry<Integer, Double> e : c.entrySet()) if (e.getValue() >= target) return e.getKey();
        return -1;
    }

    /** the dimension that {@code --dim} and a label ending in digits ask for (0: none); it throws when the two differ */
    static int wantedDim(Map<String, String> o) {
        int dim = Integer.parseInt(o.get("dim")),
            end = o.get("name").length();
        int start = end;
        while (start > 0 && Character.isDigit(o.get("name").charAt(start - 1))) start--;
        int label = start < end ? Integer.parseInt(o.get("name").substring(start)) : 0;
        if (dim != 0 && label != 0 && dim != label) throw new IllegalArgumentException("--dim " + dim + " does not match the label " + o.get("name"));
        return dim != 0 ? dim : label;
    }

    private static int judge(Path dir, Map<String, String> o) throws IOException {
        Map<Integer, Double> base = curveOf(dir.resolve("fp32/curve.tsv"));
        String[] baseArm = armOf(dir.resolve("fp32/arm.tsv"));
        int wanted = wantedDim(o);
        for (String name : new String[] { "fp32", "fp16", "sq8" }) {
            int d = Integer.parseInt(armOf(dir.resolve(name + "/arm.tsv"))[2]);
            if (d != Integer.parseInt(baseArm[2]) || (wanted != 0 && d != wanted)) {
                System.err.println("arm " + name + " has " + d + " dimensions, fp32 has " + baseArm[2] + ", " + wanted + " asked (0: not asked)");
                return 2;
            }
        }
        double baseSeconds = Double.parseDouble(baseArm[4]),
            baseBytes = Double.parseDouble(baseArm[5]);
        List<String> md = new ArrayList<>();
        md.add("# Construction precision screen, " + baseArm[1] + " rows, dim " + baseArm[2] + ", seed " + baseArm[3]);
        md.add("");
        md.add("| Arm | Bar | Value | Bound | Holds |");
        md.add("|---|---|---|---|---|");
        for (String name : new String[] { "fp16", "sq8" }) {
            Map<Integer, Double> c = curveOf(dir.resolve(name + "/curve.tsv"));
            String[] a = armOf(dir.resolve(name + "/arm.tsv"));
            double deficit = Double.NEGATIVE_INFINITY;
            for (Map.Entry<Integer, Double> e : base.entrySet()) deficit = Math.max(deficit, e.getValue() - c.get(e.getKey()));
            double seconds = Double.parseDouble(a[4]) / baseSeconds,
                bytes = Double.parseDouble(a[5]) / baseBytes,
                bound = name.equals("fp16") ? FP16_BYTES : SQ8_BYTES;
            md.add(
                "| `" +
                    name +
                    "` | 1 largest recall@10 deficit to fp32 over the grid | " +
                    f(deficit, 4) +
                    " | at most " +
                    f(RECALL_DEFICIT, 3) +
                    " | " +
                    (deficit <= RECALL_DEFICIT) +
                    " |"
            );
            md.add("| `" + name + "` | 2 build time over fp32 | " + f(seconds, 2) + " | at most " + f(TIME_RATIO, 2) + " | " + (seconds <= TIME_RATIO) + " |");
            md.add(
                "| `" +
                    name +
                    "` | 3 bytes per vector that construction reads, over fp32 | " +
                    f(bytes, 3) +
                    " | at most " +
                    f(bound, 2) +
                    " | " +
                    (bytes <= bound) +
                    " |"
            );
        }
        md.add("");
        md.add("Reported, not judged: the first `ef` that reaches recall 0.95 and 0.99 (`-1`: not reached) and the heap.");
        md.add("");
        md.add("| Arm | ef at 0.95 | ef at 0.99 | build s | heap after build | heap peak during build |");
        md.add("|---|---|---|---|---|---|");
        for (String name : new String[] { "fp32", "fp16", "sq8" }) {
            Map<Integer, Double> c = curveOf(dir.resolve(name + "/curve.tsv"));
            String[] a = armOf(dir.resolve(name + "/arm.tsv"));
            md.add("| `" + name + "` | " + reach(c, 0.95) + " | " + reach(c, 0.99) + " | " + a[4] + " | " + a[6] + " | " + a[7] + " |");
        }
        Files.write(dir.resolve("summary.md"), md);
        md.forEach(System.out::println);
        return 0;
    }

    public static void main(String[] args) throws IOException {
        Map<String, String> o = new LinkedHashMap<>();
        o.put("arm", "");
        o.put("judge", "");
        o.put("data", "");
        o.put("rows", "100000");
        o.put("queries", "1000");
        o.put("seed", "1");
        o.put("dim", "0");
        o.put("name", "");
        o.put("out", "target/build-precision/out");
        for (int i = 0; i < args.length; i += 2) {
            String name = args[i].startsWith("--") ? args[i].substring(2) : "";
            if (!o.containsKey(name) || i + 1 >= args.length) {
                System.err.println("unknown option or missing value: " + args[i]);
                System.exit(2);
            }
            o.put(name, args[i + 1]);
        }
        System.exit(o.get("judge").isEmpty() ? arm(o) : judge(Path.of(o.get("judge")), o));
    }
}
