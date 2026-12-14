package ai.humem.tiervec;

import java.io.IOException;
import java.lang.ref.Reference;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.nio.file.Files;
import java.nio.file.Path;
import java.time.Instant;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.Random;
import java.util.function.IntFunction;
import java.util.function.Supplier;
import java.util.stream.IntStream;

/**
 * The quantization screens S34 (an fp16 or bf16 full-precision copy, issue #563) and S35 (4-bit codes through updates and merges, issue #564),
 * docs/SCREEN-IDEAS.md, "The quantization screens". Both walk one sealed graph that is built in fp32 (as in {@link OneBitScreen}, whose copy of the walk
 * this is) with the distance of a code, and answer from the {@code ef} results of the walk: by the code distance (no rerank), or after a rerank
 * with the full-precision copy held as fp32, fp16, or bf16. The library has no fp16 copy and no 4-bit code: both are made here, outside the
 * library, so the screen changes no format. Nothing is timed.
 *
 * <p>{@code --study f16} (S34): arms {@code fp32}, {@code sq8} (library codes, fp32 rerank), {@code sq8-f16}, {@code sq8-bf16}, and the bytes of each
 * copy, measured as the files written to {@code --out} and as the heap that the held arrays take after a full collection.
 *
 * <p>{@code --study q4} (S35): arms {@code fp32}, {@code sq8}, {@code sq8-only} (no rerank), {@code q4} (4-bit codes with fp32 rerank), and
 * {@code q4-only}. The 4-bit code of a row is that of extended RaBitQ (Gao and Long, 2025) in a simple form: the residual of the row against a
 * centroid, rotated by a random orthogonal matrix and scaled to length 1, is coded to 16 levels per dimension with the scale that maximizes the cosine
 * between the row and its code; a row also holds its residual length and the factor that corrects the inner product estimate (two floats). With
 * {@code --churn 1} the same arms run through rounds of updates and merges: a share of the live ids gets a new vector, then the sealed graph is rebuilt
 * over the live rows (the merge) with fresh SQ8 codes. The 4-bit codes are made twice, {@code stale} (the centroid of the rows at the start, kept)
 * and {@code refit} (the centroid of the live rows at the merge). In the kind {@code shift} the new vectors come from clusters that the first rows
 * did not hold, in the kind {@code same} from the same mix.
 *
 * <p>Options, each with a value: {@code --study}, {@code --seed}, {@code --data} (a directory of {@link RealData} with unit vectors; empty:
 * generated vectors), {@code --rows}, {@code --dim} (0: the dimension of the data), {@code --queries}, {@code --churn}, {@code --out}.
 */
public final class QuantScreen {

    private static final int K = 10,
        CLUSTERS = 8,
        ITERATIONS = 5,
        ROUNDS = 3,
        LEVELS = 16;
    private static final double UPDATE_SHARE = 0.2,
        ROUND_BOUND = 1.5;
    private static final int[] GRID = { 10, 20, 30, 40, 60, 80, 100, 140, 200, 280, 400, 560, 800, 1120, 1600, 2240, 3200 };
    private static final int[] CHURN_GRID = { 20, 40, 80, 160, 320, 640, 1280, 2560 };
    private static final int[] CHECKED = { 10, 100, 800 };
    private static final double[] TARGETS = { 0.95, 0.99 };

    private final List<String> lines = new ArrayList<>(),
        curve = new ArrayList<>(),
        memory = new ArrayList<>(),
        matched = new ArrayList<>(),
        summary = new ArrayList<>();
    private int failures;

    private float[][] data, asked, unitQueries;
    private float[][] turn, turned, turnedQueries; // the rotation of the 4-bit codes, and the rows and queries after it
    private int dim, rows, queries;
    private long seed;
    private Path out;

    private void line(String s) {
        System.out.println(s);
        lines.add(s);
    }

    private void fail(String what) {
        if (failures++ < 20) line("FAILURE " + what);
    }

    private static String f(double x, int digits) {
        return Double.isNaN(x) ? "-" : String.format(Locale.ROOT, "%." + digits + "f", x);
    }

    /** the state of one searching thread */
    private static final class Scratch {

        final int[] stamp;
        int gen;
        final Heap cand = new Heap(),
            res = new Heap();
        int[] outN = new int[64];
        float[] outD = new float[64];
        int outCount;
        long codes;

        Scratch(int n) {
            stamp = new int[n];
        }
    }

    /** the distance of a row from the query of this object, smaller is nearer */
    private interface Dist {
        float of(int row);
    }

    /** what answers from the results of the walk */
    private enum Mode {
        /** the walk is exact: its top hits are the answer, and every distance read an fp32 row */
        WALK,
        /** the hits are ranked by the code distance, no row is read */
        CODES,
        FP32,
        F16,
        BF16
    }

    private record Walk(String name, IntFunction<Dist> of) {}

    /** an arm: a walk, how it answers, and the bytes per vector of the code and of the full-precision copy that the arm reads */
    private record Arm(String name, Walk walk, Mode mode, double codeBytes, double fullBytes) {}

    /** the full-precision copies of a sealed graph in the order of its rows */
    private static final class Held {

        short[] f16, bf16;
    }

    // ---- the walk, a copy of SealedGraph#search for a search without a filter ----

    private static void walk(SealedGraph g, Dist dist, int ef, Scratch s) {
        int cur = g.entryRow;
        float curD = dist.of(cur);
        s.codes++;
        for (int l = g.maxLevel; l >= 1; l--) {
            for (boolean moved = true; moved; ) {
                moved = false;
                int b = g.upIdx[cur];
                if (b < 0) break;
                for (int i = g.upOff[b + l - 1]; i < g.upOff[b + l]; i++) {
                    int x = g.upEdges[i];
                    float d = dist.of(x);
                    s.codes++;
                    if (d < curD) {
                        curD = d;
                        cur = x;
                        moved = true;
                    }
                }
            }
        }
        if (++s.gen == 0) {
            Arrays.fill(s.stamp, 0);
            s.gen = 1;
        }
        Heap cand = s.cand,
            res = s.res;
        cand.clear();
        res.clear();
        s.stamp[cur] = s.gen;
        cand.push(curD, cur);
        res.push(-curD, cur);
        while (cand.n > 0) {
            float cd = cand.topKey();
            int c = cand.topVal();
            cand.pop();
            if (res.n >= ef && cd > -res.topKey()) break;
            for (int i = g.off0[c], e = g.off0[c + 1]; i < e; i++) {
                int x = g.edges0[i];
                if (s.stamp[x] == s.gen) continue;
                s.stamp[x] = s.gen;
                float d = dist.of(x);
                s.codes++;
                if (res.n < ef || d < -res.topKey()) {
                    cand.push(d, x);
                    res.push(-d, x);
                    if (res.n > ef) res.pop();
                }
            }
        }
        int m = res.n;
        if (s.outN.length < m) {
            s.outN = new int[m * 2];
            s.outD = new float[m * 2];
        }
        s.outCount = m;
        for (int i = m - 1; i >= 0; i--) {
            s.outD[i] = -res.topKey();
            s.outN[i] = res.topVal();
            res.pop();
        }
    }

    private static float exact(SealedGraph g, float[] q, int r) {
        return 1f - g.vectors.dot(q, r, null);
    }

    private float full(SealedGraph g, Held h, Mode mode, float[] q, int r) {
        if (mode == Mode.FP32) return exact(g, q, r);
        short[] a = mode == Mode.F16 ? h.f16 : h.bf16;
        float s = 0;
        for (int i = 0, at = r * dim; i < dim; i++) {
            short v = a[at + i];
            s += q[i] * (mode == Mode.F16 ? Float.float16ToFloat(v) : Float.intBitsToFloat((v & 0xffff) << 16));
        }
        return 1f - s;
    }

    /** the ids of the best K after the walk, as the mode answers; {@code reads} gets the full-precision rows that the answer read */
    private long[] answer(SealedGraph g, Held h, Mode mode, float[] q, Scratch s, long[] reads) {
        int m = s.outCount,
            want = Math.min(K, m);
        long[] ids = new long[want];
        if (mode == Mode.WALK || mode == Mode.CODES) {
            for (int i = 0; i < want; i++) ids[i] = g.ids[s.outN[i]];
            reads[0] = mode == Mode.WALK ? s.codes : 0;
            return ids;
        }
        float[] best = new float[K];
        int[] who = new int[K];
        int held = 0;
        for (int i = 0; i < m; i++) {
            int r = s.outN[i];
            float d = full(g, h, mode, q, r);
            if (held == K && d >= best[K - 1]) continue;
            int j = held < K ? held++ : K - 1;
            while (j > 0 && best[j - 1] > d) {
                best[j] = best[j - 1];
                who[j] = who[j - 1];
                j--;
            }
            best[j] = d;
            who[j] = r;
        }
        reads[0] = m;
        for (int i = 0; i < want; i++) ids[i] = g.ids[who[i]];
        return ids;
    }

    private Held held(SealedGraph g, boolean wantF16) {
        Held h = new Held();
        if (!wantF16) return h;
        int n = g.rowCount();
        h.f16 = new short[n * dim];
        h.bf16 = new short[n * dim];
        IntStream.range(0, n)
            .parallel()
            .forEach(r -> {
                float[] x = g.rawVector(r);
                for (int i = 0; i < dim; i++) {
                    h.f16[r * dim + i] = Float.floatToFloat16(x[i]);
                    h.bf16[r * dim + i] = bf16(x[i]);
                }
            });
        return h;
    }

    /** bfloat16: the upper 16 bits of the float after rounding to nearest even */
    private static short bf16(float x) {
        int b = Float.floatToRawIntBits(x);
        b += 0x7fff + ((b >>> 16) & 1);
        return (short) (b >>> 16);
    }

    // ---- the 4-bit codes ----

    /** the 4-bit codes of the rows of a graph, against a centroid after the rotation */
    private final class Q4 {

        final int half = dim / 2;
        final float[] centre; // in the rotated space
        final byte[] codes;
        final float[] length, inv;

        Q4(SealedGraph g, int[] src, float[] centre) {
            this.centre = centre;
            int n = g.rowCount();
            codes = new byte[n * half];
            length = new float[n];
            inv = new float[n];
            IntStream.range(0, n)
                .parallel()
                .forEach(r -> encode(r, turned[src[(int) g.ids[r]]]));
        }

        private void encode(int r, float[] t) {
            float[] y = new float[dim];
            double nn = 0,
                top = 0;
            for (int i = 0; i < dim; i++) {
                y[i] = t[i] - centre[i];
                nn += (double) y[i] * y[i];
            }
            double n = Math.sqrt(nn);
            if (n == 0) {
                Arrays.fill(codes, r * half, (r + 1) * half, (byte) 0x88);
                return;
            }
            for (int i = 0; i < dim; i++) {
                y[i] /= (float) n;
                top = Math.max(top, Math.abs(y[i]));
            }
            // the scale that gives the code with the largest cosine to the row, over a grid of fractions of the largest coordinate
            double bestCos = -2,
                bestScale = 0;
            int mid = LEVELS / 2;
            for (int a = 0; a < 16; a++) {
                double scale = (top * (0.4 + (0.6 * a) / 15)) / (mid - 0.5);
                double dotp = 0,
                    uu = 0;
                for (int i = 0; i < dim; i++) {
                    double u = level(y[i], scale) - (mid - 0.5);
                    dotp += u * y[i];
                    uu += u * u;
                }
                double cos = dotp / Math.sqrt(uu);
                if (cos > bestCos) {
                    bestCos = cos;
                    bestScale = scale;
                }
            }
            double dotp = 0;
            for (int j = 0; j < half; j++) {
                int lo = level(y[2 * j], bestScale),
                    hi = level(y[2 * j + 1], bestScale);
                codes[r * half + j] = (byte) (lo | (hi << 4));
                dotp += (lo - (mid - 0.5)) * y[2 * j] + (hi - (mid - 0.5)) * y[2 * j + 1];
            }
            length[r] = (float) n;
            inv[r] = (float) (1 / Math.max(dotp, 1e-6));
        }

        private static int level(double v, double scale) {
            return (int) Math.max(0, Math.min(LEVELS - 1, Math.rint(v / scale + (LEVELS / 2 - 0.5))));
        }

        /** the squared distance of a row to the query, from the 4-bit code: the estimate of the inner product of the unit residuals, as in RaBitQ */
        Dist query(float[] turnedQuery) {
            double nn = 0;
            for (int i = 0; i < dim; i++) nn += (double) (turnedQuery[i] - centre[i]) * (turnedQuery[i] - centre[i]);
            double nq = Math.sqrt(nn),
                total = 0;
            float[] y = new float[dim];
            for (int i = 0; i < dim; i++) {
                y[i] = nq > 0 ? (float) ((turnedQuery[i] - centre[i]) / nq) : 0f;
                total += y[i];
            }
            float[] table = new float[half * 256];
            for (int j = 0; j < half; j++) {
                for (int b = 0; b < 256; b++) table[j * 256 + b] = (b & 15) * y[2 * j] + (b >>> 4) * y[2 * j + 1];
            }
            float shift = (float) ((LEVELS / 2 - 0.5) * total),
                nq2 = (float) (nq * nq);
            double nqd = nq;
            return r -> {
                float s = 0;
                for (int j = 0, at = r * half; j < half; j++) s += table[j * 256 + (codes[at + j] & 255)];
                float est = (s - shift) * inv[r];
                return length[r] * length[r] + nq2 - (float) (2 * nqd) * length[r] * est;
            };
        }
    }

    /**
     * The error of the two code distances, measured on 50 queries and 2,000 rows each: the mean absolute difference to the exact squared distance (both
     * on the scale of the squared Euclidean distance between unit vectors), as a share of the spread (standard deviation) of the exact distance over
     * the sampled rows. It is a measure beside the recall, not a bar.
     */
    private void codeError(SealedGraph g, Walk q4Walk, Walk sq8Walk) {
        Random random = new Random(seed * 31 + 7);
        int nq = Math.min(50, queries),
            nr = Math.min(2000, rows);
        double[] sum = new double[2];
        for (int j = 0; j < nq; j++) {
            Dist a = sq8Walk.of().apply(j),
                b = q4Walk.of().apply(j);
            double[] truth = new double[nr],
                e8 = new double[nr],
                e4 = new double[nr];
            double mean = 0;
            for (int i = 0; i < nr; i++) {
                int r = random.nextInt(g.rowCount());
                truth[i] = 2.0 * exact(g, unitQueries[j], r);
                e8[i] = Math.abs(2.0 * a.of(r) - truth[i]);
                // the 4-bit distance is in the rotated residual space, which has the same Euclidean distances as the unit vectors
                e4[i] = Math.abs(b.of(r) - truth[i]);
                mean += truth[i] / nr;
            }
            double var = 0;
            for (double t : truth) var += ((t - mean) * (t - mean)) / nr;
            double spread = Math.sqrt(var);
            sum[0] += Arrays.stream(e8).average().orElse(0) / spread / nq;
            sum[1] += Arrays.stream(e4).average().orElse(0) / spread / nq;
        }
        line("CODEERROR sq8=" + f(sum[0], 5) + " q4=" + f(sum[1], 5) + " (mean absolute error of the squared distance over its spread)");
        summary.add("");
        summary.add("Error of the code distance as a share of the spread of the exact distance: sq8 " + f(sum[0], 4) + ", q4 " + f(sum[1], 4) + ".");
    }

    /** a random orthogonal matrix, by rows: modified Gram-Schmidt over Gaussian rows */
    private float[][] rotation(Random random) {
        double[][] m = new double[dim][dim];
        for (int i = 0; i < dim; i++) {
            double[] v = m[i];
            for (int j = 0; j < dim; j++) v[j] = random.nextGaussian();
            for (int p = 0; p < i; p++) {
                double[] u = m[p];
                double d = 0;
                for (int j = 0; j < dim; j++) d += v[j] * u[j];
                for (int j = 0; j < dim; j++) v[j] -= d * u[j];
            }
            double nn = 0;
            for (double x : v) nn += x * x;
            double inv = 1 / Math.sqrt(nn);
            for (int j = 0; j < dim; j++) v[j] *= inv;
        }
        float[][] out = new float[dim][dim];
        for (int i = 0; i < dim; i++) for (int j = 0; j < dim; j++) out[i][j] = (float) m[i][j];
        return out;
    }

    private float[] rotate(float[] x) {
        float[] y = new float[dim];
        for (int i = 0; i < dim; i++) y[i] = Kern.dot(turn[i], 0, x, 0, dim);
        return y;
    }

    /** the mean of the rotated rows of the first {@code n} ids */
    private float[] centreOf(int[] src, int n) {
        double[] sum = new double[dim];
        for (int id = 0; id < n; id++) {
            float[] t = turned[src[id]];
            for (int i = 0; i < dim; i++) sum[i] += t[i];
        }
        float[] m = new float[dim];
        for (int i = 0; i < dim; i++) m[i] = (float) (sum[i] / n);
        return m;
    }

    // ---- data ----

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

    private void load(String path, int wanted) throws IOException {
        Random random = new Random(seed * 7919 + 1);
        float[][] all;
        String name;
        if (path.isEmpty()) {
            dim = wanted > 0 ? wanted : 128;
            float[][] centres = new float[32][dim];
            for (float[] c : centres) for (int i = 0; i < dim; i++) c[i] = (float) random.nextGaussian();
            all = new float[rows][];
            asked = new float[queries][];
            for (int r = 0; r < rows + queries; r++) {
                float[] c = centres[random.nextInt(centres.length)],
                    x = new float[dim];
                for (int i = 0; i < dim; i++) x[i] = c[i] + (float) random.nextGaussian();
                if (r < rows) all[r] = unit(x);
                else asked[r - rows] = unit(x);
            }
            name = "generated";
        } else {
            RealData real = RealData.open(Path.of(path));
            if (real.metric() != Metric.COSINE) throw new IllegalArgumentException("this screen reads unit vectors for the cosine");
            line("DATASET " + real.describe());
            all = real.readVectors(rows);
            asked = real.readQueries(queries);
            dim = wanted > 0 ? wanted : real.dim;
            if (dim > real.dim) throw new IllegalArgumentException("--dim is above the dimension of the data");
            if (dim < real.dim) {
                for (int r = 0; r < rows; r++) all[r] = unit(Arrays.copyOf(all[r], dim));
                for (int q = 0; q < queries; q++) asked[q] = unit(Arrays.copyOf(asked[q], dim));
            }
            name = "real";
        }
        if (dim % 8 != 0 || dim < 16) throw new IllegalArgumentException("the dimension is a multiple of 8, 16 or more");
        for (int i = rows - 1; i > 0; i--) {
            int j = random.nextInt(i + 1);
            float[] t = all[i];
            all[i] = all[j];
            all[j] = t;
        }
        data = all;
        unitQueries = new float[queries][];
        for (int q = 0; q < queries; q++) unitQueries[q] = unit(asked[q]);
        line("DATA " + name + " rows=" + rows + " dim=" + dim + " queries=" + queries);
    }

    // ---- one graph, the arms, and the figures ----

    private SealedGraph build(int[] src, int n) {
        GraphIndex building = new GraphIndex(dim, Metric.COSINE, GraphIndex.Params.defaults().withSq8(true));
        for (int id = 0; id < n; id++) building.add(id, data[src[id]]);
        SealedGraph g = building.seal();
        if (g.rowCount() != n) throw new IllegalStateException("the graph holds " + g.rowCount() + " rows");
        return g;
    }

    private long[][] truthOf(SealedGraph g) {
        long[][] truth = new long[queries][K];
        int n = g.rowCount();
        IntStream.range(0, queries)
            .parallel()
            .forEach(q -> {
                Heap h = new Heap();
                for (int r = 0; r < n; r++) {
                    float d = exact(g, unitQueries[q], r);
                    if (h.n < K) h.push(-d, r);
                    else if (d < -h.topKey()) {
                        h.pop();
                        h.push(-d, r);
                    }
                }
                for (int i = h.n - 1; i >= 0; i--) {
                    truth[q][i] = g.ids[h.topVal()];
                    h.pop();
                }
            });
        return truth;
    }

    private Walk walkExact(SealedGraph g) {
        return new Walk("fp32", q -> r -> exact(g, unitQueries[q], r));
    }

    private Walk walkSq8(SealedGraph g) {
        return new Walk("sq8", q -> {
            float[] u = unitQueries[q];
            float sum = Kern.sum(u, dim);
            return r -> 1f - (g.qbase[r] * sum + g.qdelta[r] * Kern.dotQ8(u, g.codes, r * dim, dim));
        });
    }

    private Walk walkQ4(String name, Q4 q4) {
        return new Walk(name, q -> q4.query(turnedQueries[q]));
    }

    /** recall, code distances and full-precision reads per query for each arm at each beam width: {@code [arm][ef][3]} */
    private double[][][] evaluate(SealedGraph g, Held h, long[][] truth, List<Arm> arms, int[] grid, String study, String kind, int round) {
        double[][][] at = new double[arms.size()][grid.length][3];
        List<Walk> walks = new ArrayList<>();
        for (Arm a : arms) if (!walks.contains(a.walk())) walks.add(a.walk());
        ThreadLocal<Scratch> scratch = ThreadLocal.withInitial(() -> new Scratch(g.rowCount()));
        for (int e = 0; e < grid.length; e++) {
            int ef = grid[e];
            long[][] found = new long[arms.size()][queries],
                codes = new long[arms.size()][queries],
                reads = new long[arms.size()][queries];
            IntStream.range(0, queries)
                .parallel()
                .forEach(q -> {
                    Scratch s = scratch.get();
                    long[] rd = new long[1];
                    for (Walk w : walks) {
                        s.codes = 0;
                        walk(g, w.of().apply(q), Math.max(ef, K), s);
                        for (int a = 0; a < arms.size(); a++) {
                            if (arms.get(a).walk() != w) continue;
                            long[] hits = answer(g, h, arms.get(a).mode(), unitQueries[q], s, rd);
                            int n = 0;
                            for (long x : hits) for (long t : truth[q]) if (x == t) n++;
                            found[a][q] = n;
                            codes[a][q] = arms.get(a).mode() == Mode.WALK ? 0 : s.codes;
                            reads[a][q] = rd[0];
                        }
                    }
                });
            for (int a = 0; a < arms.size(); a++) {
                long fs = 0,
                    cs = 0,
                    rs = 0;
                for (int q = 0; q < queries; q++) {
                    fs += found[a][q];
                    cs += codes[a][q];
                    rs += reads[a][q];
                }
                at[a][e] = new double[] { fs / ((double) queries * K), (double) cs / queries, (double) rs / queries };
                curve.add(String.join("\t", study, kind, "" + round, arms.get(a).name(), "" + ef, f(at[a][e][0], 5), f(at[a][e][1], 2), f(at[a][e][2], 2)));
            }
        }
        return at;
    }

    /** the index in the grid of the first beam width at the target, with the costs interpolated between it and the one before; null: not reached */
    private static double[] matchedAt(double[][] byEf, double target) {
        for (int g = 0; g < byEf.length; g++) {
            if (byEf[g][0] < target) continue;
            if (g == 0) return new double[] { 0, byEf[0][1], byEf[0][2] };
            double w = (target - byEf[g - 1][0]) / (byEf[g][0] - byEf[g - 1][0]);
            return new double[] { g, byEf[g - 1][1] + w * (byEf[g][1] - byEf[g - 1][1]), byEf[g - 1][2] + w * (byEf[g][2] - byEf[g - 1][2]) };
        }
        return null;
    }

    private void recordMatched(String study, String kind, int round, List<Arm> arms, double[][][] at, int[] grid) {
        for (int a = 0; a < arms.size(); a++) {
            for (double target : TARGETS) {
                double[] m = matchedAt(at[a], target);
                matched.add(
                    String.join(
                        "\t",
                        study,
                        kind,
                        "" + round,
                        arms.get(a).name(),
                        "" + target,
                        m == null ? "-" : "" + grid[(int) m[0]],
                        m == null ? "-\t-\t-" : f(at[a][(int) m[0]][0], 5) + "\t" + f(m[1], 2) + "\t" + f(m[2], 2)
                    )
                );
            }
        }
    }

    private static int index(List<Arm> arms, String name) {
        for (int a = 0; a < arms.size(); a++) if (arms.get(a).name().equals(name)) return a;
        throw new IllegalStateException(name);
    }

    // ---- bars ----

    private void bar(String arm, String what, String target, String value, String bound, boolean holds) {
        summary.add("| `" + arm + "` | " + what + " | " + target + " | " + value + " | " + bound + " | " + (holds ? "yes" : "no") + " |");
        line("BAR arm=" + arm + " target=" + target + " value=" + value.replace(' ', '_') + " holds=" + holds + " what=" + what.replace(' ', '_'));
    }

    private void tableHead(String title) {
        summary.add("");
        summary.add("## " + title);
        summary.add("");
        summary.add("| Arm | Bar | Target | Value | Bound | Holds |");
        summary.add("|---|---|---|---|---|---|");
    }

    /** the cost of an arm over a control at matched recall; a control that does not reach the target is beaten if the arm reaches it */
    private void ratio(String arm, String what, double target, double[] mine, double[] other, int column, double bound) {
        ratio(arm, what, target, mine, other, column, bound, false);
    }

    /** {@code jointMiss}: when neither the arm nor the control reaches the target, the bar holds (S34: the curves are the same, the target is not the arm's to reach) */
    private void ratio(String arm, String what, double target, double[] mine, double[] other, int column, double bound, boolean jointMiss) {
        boolean holds = mine != null ? other == null || mine[column] <= bound * other[column] : jointMiss && other == null;
        String value =
            mine == null
                ? jointMiss && other == null
                    ? "neither reaches it"
                    : "not reached"
                : other == null
                  ? "control does not reach it"
                  : f(mine[column] / other[column], 4);
        bar(arm, what, f(target, 2), value, "at most " + bound, holds);
    }

    // ---- the studies ----

    private void studyF16(List<Arm> arms, double[][][] at, String tag) {
        int control = index(arms, "sq8");
        tableHead("S34, fp16 full copy, " + tag);
        double worst = 0;
        for (int e = 0; e < GRID.length; e++) worst = Math.max(worst, Math.abs(at[index(arms, "sq8-f16")][e][0] - at[control][e][0]));
        int v = index(arms, "sq8-f16");
        for (double target : TARGETS) {
            double[] mine = matchedAt(at[v], target),
                theirs = matchedAt(at[control], target);
            bar(
                "sq8-f16",
                "1 reach",
                f(target, 2),
                mine == null ? "not reached" : "ef " + GRID[(int) mine[0]],
                "at an ef of the grid when sq8 does",
                mine != null || theirs == null
            );
            ratio("sq8-f16", "2 code distances over sq8", target, mine, theirs, 1, 1.05, true);
        }
        bar("sq8-f16", "3 largest recall difference to sq8 over the grid", "-", f(worst, 5), "at most 0.002", worst <= 0.002);
        double share = (arms.get(v).codeBytes() + arms.get(v).fullBytes()) / (arms.get(control).codeBytes() + arms.get(control).fullBytes());
        bar("sq8-f16", "4 bytes of code and copy over sq8", "-", f(share, 4), "at most 0.61", share <= 0.61);
        summary.add("");
        summary.add("Reported, not judged: `sq8-bf16`, see matched.tsv and curve.tsv.");
    }

    private void studyQ4Static(List<Arm> arms, double[][][] at, String tag) {
        tableHead("S35, 4-bit codes, static graph, " + tag);
        int sq8 = index(arms, "sq8"),
            sq8Only = index(arms, "sq8-only");
        for (String name : new String[] { "q4", "q4-only" }) {
            int v = index(arms, name),
                control = name.equals("q4") ? sq8 : sq8Only;
            for (double target : TARGETS) {
                double[] mine = matchedAt(at[v], target),
                    theirs = matchedAt(at[control], target);
                bar(name, "1 reach", f(target, 2), mine == null ? "not reached" : "ef " + GRID[(int) mine[0]], "at an ef of the grid", mine != null);
                ratio(name, "2 code distances over " + arms.get(control).name(), target, mine, theirs, 1, ROUND_BOUND);
            }
            double share = arms.get(v).codeBytes() / arms.get(sq8).codeBytes();
            bar(name, "3 code bytes over sq8", "-", f(share, 4), "at most 0.55", share <= 0.55);
        }
    }

    private void studyQ4Churn(String kind, List<Arm> arms, double[][][] at, int round, String tag) {
        tableHead("S35, 4-bit codes after " + round + " rounds of updates and merges, kind " + kind + ", " + tag);
        int sq8 = index(arms, "sq8"),
            sq8Only = index(arms, "sq8-only");
        for (String name : new String[] { "q4-stale", "q4-stale-only", "q4-refit", "q4-refit-only" }) {
            int v = index(arms, name),
                control = name.endsWith("-only") ? sq8Only : sq8;
            for (double target : TARGETS) {
                double[] mine = matchedAt(at[v], target),
                    theirs = matchedAt(at[control], target);
                bar(
                    name,
                    "4 reach after churn",
                    f(target, 2),
                    mine == null ? "not reached" : "ef " + CHURN_GRID[(int) mine[0]],
                    "at an ef of the grid",
                    mine != null
                );
                ratio(name, "5 code distances over " + arms.get(control).name() + " after churn", target, mine, theirs, 1, ROUND_BOUND);
            }
        }
    }

    // ---- bytes ----

    private static long used() {
        for (int i = 0; i < 3; i++) System.gc();
        Runtime r = Runtime.getRuntime();
        return r.totalMemory() - r.freeMemory();
    }

    private static long heapOf(Supplier<Object> make) {
        long before = used();
        Object o = make.get();
        long after = used();
        Reference.reachabilityFence(o);
        return after - before;
    }

    private static void writeShorts(Path p, short[] a) throws IOException {
        ByteBuffer b = ByteBuffer.allocate(a.length * 2).order(ByteOrder.LITTLE_ENDIAN);
        for (short x : a) b.putShort(x);
        Files.write(p, b.array());
    }

    private static void writeFloats(Path p, float[] a) throws IOException {
        ByteBuffer b = ByteBuffer.allocate(a.length * 4).order(ByteOrder.LITTLE_ENDIAN);
        for (float x : a) b.putFloat(x);
        Files.write(p, b.array());
    }

    /** the files of the full copies and of the SQ8 codes of the graph, and the heap that they hold: the bytes per vector, measured */
    private double[] bytesF16(SealedGraph g, Held h) throws IOException {
        int n = g.rowCount();
        Path dir = Files.createDirectories(out.resolve("files"));
        float[] flat = new float[n * dim];
        for (int r = 0; r < n; r++) System.arraycopy(g.rawVector(r), 0, flat, r * dim, dim);
        writeFloats(dir.resolve("full.f32"), flat);
        writeShorts(dir.resolve("full.f16"), h.f16);
        writeShorts(dir.resolve("full.bf16"), h.bf16);
        Files.write(dir.resolve("sq8.codes"), g.codes);
        writeFloats(dir.resolve("sq8.qbase"), g.qbase);
        writeFloats(dir.resolve("sq8.qdelta"), g.qdelta);
        long codeFiles = Files.size(dir.resolve("sq8.codes")) + Files.size(dir.resolve("sq8.qbase")) + Files.size(dir.resolve("sq8.qdelta"));
        double[] diskRow = new double[3];
        String[] names = { "full.f32", "full.f16", "full.bf16" };
        memory.add("item\tdiskBytesPerVector\theapBytesPerVector");
        long heap32 = heapOf(() -> flat.clone()),
            heap16 = heapOf(() -> h.f16.clone()),
            heapB = heapOf(() -> h.bf16.clone());
        long[] heap = { heap32, heap16, heapB };
        for (int i = 0; i < 3; i++) {
            diskRow[i] = (double) Files.size(dir.resolve(names[i])) / n;
            memory.add(names[i] + "\t" + f(diskRow[i], 2) + "\t" + f((double) heap[i] / n, 2));
        }
        double codeRow = (double) codeFiles / n;
        memory.add("sq8 codes, base and delta\t" + f(codeRow, 2) + "\t-");
        for (int i = 0; i < 3; i++) memory.add("sq8 codes + " + names[i] + "\t" + f(codeRow + diskRow[i], 2) + "\t-");
        for (String n2 : names) Files.delete(dir.resolve(n2));
        for (String n2 : new String[] { "sq8.codes", "sq8.qbase", "sq8.qdelta" }) Files.delete(dir.resolve(n2));
        return new double[] { codeRow, diskRow[0], diskRow[1], diskRow[2] };
    }

    // ---- the run ----

    private void checkWalk(SealedGraph g, List<Arm> arms) {
        int differ = 0;
        // the graph of the screen has SQ8 codes, so the library searches it as the arm sq8 does; the fp32 walk is the same code with another distance
        for (String name : new String[] { "sq8" }) {
            Arm mine = arms.get(index(arms, name));
            Scratch s = new Scratch(g.rowCount());
            long[] rd = new long[1];
            for (int ef : CHECKED) {
                for (int q = 0; q < queries; q++) {
                    s.codes = 0;
                    walk(g, mine.walk().of().apply(q), ef, s);
                    long[] a = answer(g, new Held(), mine.mode(), unitQueries[q], s, rd);
                    Hit[] b = g.search(asked[q], K, null, ef);
                    boolean same = a.length == b.length;
                    for (int i = 0; same && i < a.length; i++) same = a[i] == b[i].id();
                    if (!same) {
                        differ++;
                        fail("the copy of the walk and the library differ: " + name + " ef=" + ef + " query=" + q);
                    }
                }
            }
        }
        line("CHECK searches=" + CHECKED.length * queries + " differ=" + differ);
    }

    private int run(Map<String, String> o) throws IOException {
        seed = Long.parseLong(o.get("seed"));
        rows = Integer.parseInt(o.get("rows"));
        queries = Integer.parseInt(o.get("queries"));
        out = Path.of(o.get("out"));
        String study = o.get("study");
        boolean churn = o.get("churn").equals("1");
        if (!study.equals("f16") && !study.equals("q4")) {
            System.err.println("--study is f16 or q4");
            return 2;
        }
        if (rows < 2000 || queries < 1) {
            System.err.println("needs at least 2000 rows and a query");
            return 2;
        }
        Files.createDirectories(out);
        line("QUANTSCREEN format=1 study=" + study);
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
        line("OPTIONS " + o + " k=" + K);
        load(o.get("data"), Integer.parseInt(o.get("dim")));
        String tag = "dim " + dim + ", rows " + rows + ", seed " + seed;
        summary.add("# Quantization screen " + study + ", " + tag);
        curve.add("study\tkind\tround\tarm\tef\trecall\tcodeDistances\tfullReads");
        matched.add("study\tkind\tround\tarm\ttarget\tfirstEf\trecallThere\tcodeDistances\tfullReads");

        int[] src = IntStream.range(0, rows).toArray();
        if (study.equals("q4")) {
            turn = rotation(new Random(seed * 15485863 + 5));
            turned = new float[rows][];
            IntStream.range(0, rows)
                .parallel()
                .forEach(r -> turned[r] = rotate(data[r]));
            turnedQueries = new float[queries][];
            IntStream.range(0, queries)
                .parallel()
                .forEach(q -> turnedQueries[q] = rotate(unitQueries[q]));
        }
        SealedGraph g = build(src, rows);
        long[][] truth = truthOf(g);
        Held held = held(g, study.equals("f16"));
        Walk exactWalk = walkExact(g),
            sq8Walk = walkSq8(g);
        double sq8Row = dim + 12.0, // the codes and the three floats of a row, as SealedGraph holds them; the f16 study measures it from the files
            full32 = 4.0 * dim;
        List<Arm> arms = new ArrayList<>();
        arms.add(new Arm("fp32", exactWalk, Mode.WALK, 0, full32));
        arms.add(new Arm("sq8", sq8Walk, Mode.FP32, sq8Row, full32));
        double[][][] at;
        if (study.equals("f16")) {
            double[] b = bytesF16(g, held);
            arms.set(1, new Arm("sq8", sq8Walk, Mode.FP32, b[0], b[1]));
            arms.add(new Arm("sq8-f16", sq8Walk, Mode.F16, b[0], b[2]));
            arms.add(new Arm("sq8-bf16", sq8Walk, Mode.BF16, b[0], b[3]));
            checkWalk(g, arms);
            at = evaluate(g, held, truth, arms, GRID, study, "static", 0);
            recordMatched(study, "static", 0, arms, at, GRID);
            studyF16(arms, at, tag);
        } else {
            Q4 q4 = new Q4(g, src, centreOf(src, rows));
            double q4Row = dim / 2.0 + 8;
            Walk q4Walk = walkQ4("q4", q4);
            codeError(g, q4Walk, sq8Walk);
            arms.add(new Arm("sq8-only", sq8Walk, Mode.CODES, sq8Row, 0));
            arms.add(new Arm("q4", q4Walk, Mode.FP32, q4Row, full32));
            arms.add(new Arm("q4-only", q4Walk, Mode.CODES, q4Row, 0));
            checkWalk(g, arms);
            at = evaluate(g, held, truth, arms, GRID, study, "static", 0);
            recordMatched(study, "static", 0, arms, at, GRID);
            studyQ4Static(arms, at, tag);
            memory.add("arm\tcodeBytesPerVector\tfullBytesPerVector");
            for (Arm a : arms) memory.add(a.name() + "\t" + f(a.codeBytes(), 2) + "\t" + f(a.fullBytes(), 2));
        }
        for (Arm a : arms)
            line(
                "ARM " +
                    a.name() +
                    " codeBytes=" +
                    f(a.codeBytes(), 2) +
                    " fullBytes=" +
                    f(a.fullBytes(), 2) +
                    " recallAt100=" +
                    f(at[index(arms, a.name())][6][0], 5)
            );
        g = null;
        held = null;
        if (study.equals("q4") && churn) for (String kind : new String[] { "same", "shift" }) churn(kind, tag);
        return 0;
    }

    /** the clusters of the rows (spherical k-means on a sample, rows assigned to the nearest of the centres) */
    private int[] clusters(Random random) {
        float[][] centres = new float[CLUSTERS][];
        for (int c = 0; c < CLUSTERS; c++) centres[c] = data[random.nextInt(rows)];
        int sample = Math.min(rows, 20000);
        for (int it = 0; it < ITERATIONS; it++) {
            double[][] sum = new double[CLUSTERS][dim];
            for (int r = 0; r < sample; r++) {
                int c = nearest(centres, data[r]);
                for (int i = 0; i < dim; i++) sum[c][i] += data[r][i];
            }
            for (int c = 0; c < CLUSTERS; c++) {
                float[] m = new float[dim];
                for (int i = 0; i < dim; i++) m[i] = (float) sum[c][i];
                centres[c] = unit(m);
            }
        }
        float[][] fin = centres;
        int[] cluster = new int[rows];
        IntStream.range(0, rows)
            .parallel()
            .forEach(r -> cluster[r] = nearest(fin, data[r]));
        return cluster;
    }

    private static int nearest(float[][] centres, float[] x) {
        int best = 0;
        float most = Float.NEGATIVE_INFINITY;
        for (int c = 0; c < centres.length; c++) {
            float d = Kern.dot(centres[c], 0, x, 0, x.length);
            if (d > most) {
                most = d;
                best = c;
            }
        }
        return best;
    }

    /**
     * Rounds of updates and merges. {@code live} ids 0 to L-1 start with rows of the data; each round gives {@link #UPDATE_SHARE} of them (drawn at
     * random, with repeats across rounds) a new vector from the pool, then the graph is rebuilt over the live rows. In the kind {@code shift} the first
     * rows are those of some clusters, and the pool holds the rows of the other clusters first.
     */
    private void churn(String kind, String tag) {
        int live = rows / 2;
        Random random = new Random(seed * 104729 + (kind.equals("same") ? 11 : 13));
        int[] order;
        if (kind.equals("same")) {
            order = IntStream.range(0, rows).toArray(); // the data is shuffled: the first half and the rest are the same mix
        } else {
            int[] cluster = clusters(random);
            int[] size = new int[CLUSTERS];
            for (int c : cluster) size[c]++;
            int[] byCluster = IntStream.range(0, CLUSTERS).toArray();
            for (int i = CLUSTERS - 1; i > 0; i--) {
                int j = random.nextInt(i + 1),
                    t = byCluster[i];
                byCluster[i] = byCluster[j];
                byCluster[j] = t;
            }
            boolean[] first = new boolean[CLUSTERS];
            int held = 0;
            for (int i = 0; i < CLUSTERS && held < live; i++) {
                first[byCluster[i]] = true;
                held += size[byCluster[i]];
            }
            int[] inside = IntStream.range(0, rows)
                    .filter(r -> first[cluster[r]])
                    .toArray(),
                outside = IntStream.range(0, rows)
                    .filter(r -> !first[cluster[r]])
                    .toArray();
            line("CHURN kind=shift rowsInFirstClusters=" + inside.length + " rowsOutside=" + outside.length);
            if (outside.length == 0 || inside.length < live) {
                fail("the shift cannot be exercised: " + inside.length + " rows in the selected clusters (need " + live + "), " + outside.length + " outside");
                return;
            }
            // the live set is the first rows of the selected clusters; the pool is the rows outside them first, then the unused rows of the selected clusters
            order = IntStream.concat(
                IntStream.concat(Arrays.stream(inside, 0, live), Arrays.stream(outside)),
                Arrays.stream(inside, live, inside.length)
            ).toArray();
        }
        int[] src = Arrays.copyOf(order, live);
        int next = live; // the next row of the order that is not live yet
        float[] centre0 = centreOf(src, live);
        List<Arm> arms = null;
        for (int round = 0; round <= ROUNDS; round++) {
            if (round > 0) {
                int updates = (int) (UPDATE_SHARE * live);
                if (next + updates > rows) {
                    fail("the pool is too small for round " + round);
                    return;
                }
                // exactly `updates` distinct ids in a round (a partial shuffle), an id may be drawn again in a later round
                int[] ids = IntStream.range(0, live).toArray();
                for (int u = 0; u < updates; u++) {
                    int j = u + random.nextInt(live - u),
                        t = ids[u];
                    ids[u] = ids[j];
                    ids[j] = t;
                    src[ids[u]] = order[next++];
                }
                long distinct = Arrays.stream(ids, 0, updates).distinct().count();
                line("UPDATES kind=" + kind + " round=" + round + " updates=" + updates + " distinctIds=" + distinct);
                if (distinct != updates) fail("a round updated " + distinct + " distinct ids, not " + updates);
            }
            SealedGraph g = build(src, live);
            long[][] truth = truthOf(g);
            Q4 stale = new Q4(g, src, centre0),
                refit = new Q4(g, src, centreOf(src, live));
            Walk sq8Walk = walkSq8(g),
                staleWalk = walkQ4("q4-stale", stale),
                refitWalk = walkQ4("q4-refit", refit);
            double sq8Row = dim + 12.0,
                q4Row = dim / 2.0 + 8,
                full32 = 4.0 * dim;
            arms = new ArrayList<>();
            arms.add(new Arm("sq8", sq8Walk, Mode.FP32, sq8Row, full32));
            arms.add(new Arm("sq8-only", sq8Walk, Mode.CODES, sq8Row, 0));
            arms.add(new Arm("q4-stale", staleWalk, Mode.FP32, q4Row, full32));
            arms.add(new Arm("q4-stale-only", staleWalk, Mode.CODES, q4Row, 0));
            arms.add(new Arm("q4-refit", refitWalk, Mode.FP32, q4Row, full32));
            arms.add(new Arm("q4-refit-only", refitWalk, Mode.CODES, q4Row, 0));
            double[][][] at = evaluate(g, new Held(), truth, arms, CHURN_GRID, "q4-churn", kind, round);
            recordMatched("q4-churn", kind, round, arms, at, CHURN_GRID);
            line("ROUND kind=" + kind + " round=" + round + " updatedRows=" + (next - live) + " live=" + live);
            if (round == ROUNDS) studyQ4Churn(kind, arms, at, round, tag);
        }
    }

    public static void main(String[] args) throws IOException {
        Map<String, String> o = new LinkedHashMap<>();
        o.put("study", "");
        o.put("seed", "1");
        o.put("data", "");
        o.put("rows", "100000");
        o.put("dim", "0");
        o.put("queries", "1000");
        o.put("churn", "1");
        o.put("out", "target/quant-screen/out");
        for (int i = 0; i < args.length; i += 2) {
            String name = args[i].startsWith("--") ? args[i].substring(2) : "";
            if (!o.containsKey(name) || i + 1 >= args.length) {
                System.err.println("unknown option or missing value: " + args[i]);
                System.exit(2);
            }
            o.put(name, args[i + 1]);
        }
        QuantScreen run = new QuantScreen();
        int code = run.run(o);
        if (code == 0) {
            Path out = Path.of(o.get("out"));
            Files.createDirectories(out);
            Files.write(out.resolve("result.txt"), run.lines);
            Files.write(out.resolve("curve.tsv"), run.curve);
            Files.write(out.resolve("matched.tsv"), run.matched);
            Files.write(out.resolve("memory.tsv"), run.memory);
            Files.write(out.resolve("summary.md"), run.summary);
            code = run.failures == 0 ? 0 : 1;
        }
        System.exit(code);
    }
}
