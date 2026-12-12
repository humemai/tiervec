package ai.humem.tiervec;

import java.io.IOException;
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
import java.util.stream.IntStream;

/**
 * The 1-bit code screen (docs/SCREEN-IDEAS.md, "The 1-bit code screen", ideas S20 and S21, issue #164). One sealed graph of an embedding set,
 * built in fp32, is walked with different distances: fp32, the SQ8 codes of the library, sign bits against a threshold with the Hamming
 * distance, and sign bits of a rotated residual with a distance estimate in the way of RaBitQ. A walk over codes is followed by an exact fp32
 * rerank of its results. The codes with a shared parameter are also made with that parameter taken from a part of the rows only, and every row
 * is then encoded with it. The arm {@code sq8-only} (S33, issue #518) walks the SQ8 codes of the library and ranks and scores its hits by the code distance, with
 * no fp32 rerank; it also reports the largest error of a returned score. It counts recall, distances on codes, fp32 rows read, and bytes per row. Nothing is timed, and nothing in the
 * library changes.
 *
 * <p>The walk is a copy of the walk of {@link SealedGraph} for a search without a filter, so that any distance can drive it. The program fails
 * when the copy, with fp32 or with SQ8 codes, returns other hits than the library does.
 *
 * <p>Options, each with a value: {@code --seed}, {@code --data} (a directory of {@link RealData} with unit vectors; empty: generated vectors),
 * {@code --rows}, {@code --dim} (0: the dimension of the data, 128 for generated vectors; below the dimension of the data: the first
 * coordinates, scaled to length 1 again), {@code --queries}, {@code --out}.
 */
public final class OneBitScreen {

    private static final int K = 10,
        CLUSTERS = 16,
        ITERATIONS = 10;
    private static final double EPSILON = 1.9,
        SLACK = 0.01;
    private static final int[] GRID = { 10, 20, 30, 40, 60, 80, 100, 140, 200, 280, 400, 560, 800, 1120, 1600, 2240, 3200 };
    private static final int[] CHECKED = { 10, 100, 800 };
    private static final double[] TARGETS = { 0.95, 0.99 };
    /** the query subsets: all, those outside the half A of the clusters, those outside the largest cluster */
    private static final String[] SUBSETS = { "all", "outsideA", "outsideOne" };

    private final List<String> lines = new ArrayList<>();
    private final List<String> curve = new ArrayList<>(),
        memory = new ArrayList<>(),
        matched = new ArrayList<>(),
        summary = new ArrayList<>();
    private int failures;

    private float[][] data, asked;
    private int dim, rows, queries;
    private long seed;
    private SealedGraph sq8, fp32;
    private long[][] truth;
    private boolean[][] inSubset;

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
        long codes, reads;
        /** the largest difference of a returned score to the exact fp32 score, in a walk that returns the code distance */
        float scoreError;

        Scratch(int n) {
            stamp = new int[n];
        }
    }

    /** the distance of a row from the query of this object, smaller is nearer */
    private interface Dist {
        float of(int row);
    }

    /** the distance of a code, and for the estimates a lower bound of the squared Euclidean distance between the unit vectors */
    private interface Code extends Dist {
        default double lower(int row) {
            return Double.NEGATIVE_INFINITY;
        }
    }

    private enum Rerank {
        NONE,
        ALL,
        BOUND,
        CODES
    }

    /** a variant: how the distance of a query is made, how the results of the walk are reranked, and its bytes */
    private record Variant(String name, java.util.function.IntFunction<Code> codes, Rerank rerank, long codeBytesPerRow, long sharedBytes) {}

    /** sign bits of the rows against a threshold, and the Hamming distance to the sign bits of the query */
    private final class Threshold {

        final int words = (dim + 63) / 64;
        final float[] thr;
        final long[] bits = new long[rows * words];

        Threshold(int[] calibration) {
            thr = mean(calibration);
            IntStream.range(0, rows)
                .parallel()
                .forEach(r -> encode(sq8.rawVector(r), bits, r * words));
        }

        private void encode(float[] x, long[] into, int at) {
            for (int i = 0; i < dim; i++) if (x[i] > thr[i]) into[at + (i >>> 6)] |= 1L << (i & 63);
        }

        Code query(float[] q) {
            long[] mine = new long[words];
            encode(q, mine, 0);
            return r -> {
                int d = 0;
                for (int w = 0, at = r * words; w < words; w++) d += Long.bitCount(mine[w] ^ bits[at + w]);
                return d;
            };
        }
    }

    /**
     * Sign bits of the rotated residual of a row against a centroid, with two floats per row: the length of the residual and the cosine between
     * the unit residual and its code. The estimate of the inner product of the unit residuals of query and row is that of RaBitQ (Gao and Long,
     * 2024), with the query kept in fp32.
     */
    private final class Estimate {

        final int bytes = dim / 8;
        final float[] centre, turnedCentre;
        final float[][] turn; // null: no rotation
        final byte[] bits = new byte[rows * (dim / 8)];
        final float[] length = new float[rows],
            fit = new float[rows];

        Estimate(int[] calibration, float[][] turn, float[][] turnedRows) {
            this.turn = turn;
            centre = mean(calibration);
            turnedCentre = turned(centre);
            double root = Math.sqrt(dim);
            IntStream.range(0, rows)
                .parallel()
                .forEach(r -> {
                    float[] x = sq8.rawVector(r),
                        y = turn == null ? x : turnedRows[r];
                    double nn = 0;
                    for (int i = 0; i < dim; i++) nn += (double) (x[i] - centre[i]) * (x[i] - centre[i]);
                    double n = Math.sqrt(nn),
                        sum = 0;
                    for (int i = 0; i < dim; i++) {
                        double v = n > 0 ? (y[i] - turnedCentre[i]) / n : 0;
                        if (v > 0) bits[r * bytes + (i >>> 3)] |= (byte) (1 << (i & 7));
                        sum += Math.abs(v);
                    }
                    length[r] = (float) n;
                    fit[r] = (float) Math.max(sum / root, 1e-6);
                });
        }

        private float[] turned(float[] x) {
            if (turn == null) return x;
            float[] y = new float[dim];
            for (int i = 0; i < dim; i++) y[i] = Kern.dot(turn[i], 0, x, 0, dim);
            return y;
        }

        /** {@code q} the unit query, {@code turnedQuery} the same after the rotation */
        Code query(float[] q, float[] turnedQuery) {
            double nn = 0;
            for (int i = 0; i < dim; i++) nn += (double) (q[i] - centre[i]) * (q[i] - centre[i]);
            double nq = Math.sqrt(nn),
                total = 0;
            float[] table = new float[bytes * 256];
            for (int b = 0; b < bytes; b++) {
                int at = b * 256;
                for (int v = 1; v < 256; v++) {
                    int i = b * 8 + Integer.numberOfTrailingZeros(v);
                    float x = nq > 0 ? (float) (((turn == null ? q[i] : turnedQuery[i]) - turnedCentre[i]) / nq) : 0f;
                    table[at + v] = table[at + (v & (v - 1))] + x;
                }
                for (int j = 0; j < 8; j++) total += table[at + (1 << j)];
            }
            double sum = total,
                root = Math.sqrt(dim),
                spread = EPSILON / Math.sqrt(dim - 1);
            return new Code() {
                @Override
                public float of(int r) {
                    float s = 0;
                    for (int b = 0, at = r * bytes; b < bytes; b++) s += table[b * 256 + (bits[at + b] & 255)];
                    double est = (2 * s - sum) / root / fit[r];
                    return (float) (length[r] * (double) length[r] + nq * nq - 2 * length[r] * nq * est);
                }

                @Override
                public double lower(int r) {
                    double c = Math.min(1.0, fit[r]);
                    return of(r) - (2 * length[r] * nq * spread * Math.sqrt(1 - c * c)) / c;
                }
            };
        }
    }

    private float[] mean(int[] calibration) {
        double[] sum = new double[dim];
        for (int r : calibration) {
            float[] x = sq8.rawVector(r);
            for (int i = 0; i < dim; i++) sum[i] += x[i];
        }
        float[] m = new float[dim];
        for (int i = 0; i < dim; i++) m[i] = (float) (sum[i] / calibration.length);
        return m;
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

    /** the walk of {@link SealedGraph#search} for a search without a filter and without deleted rows, with the distance of the caller */
    private void walk(Dist dist, int ef, Scratch s) {
        SealedGraph g = sq8;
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

    private float exact(float[] q, int r) {
        return 1f - sq8.vectors.dot(q, r, null);
    }

    /** one query of one variant at one beam width: the ids of the hits, best first; adds to the counters of {@code s} */
    private long[] search(float[] q, Code code, Rerank how, int ef, Scratch s) {
        long before = s.codes;
        walk(code, Math.max(ef, K), s);
        int m = s.outCount,
            want = Math.min(K, m);
        long[] ids = new long[want];
        if (how == Rerank.NONE) {
            s.reads += s.codes - before; // every distance of this walk read an fp32 row
            s.codes = before;
            for (int i = 0; i < want; i++) ids[i] = sq8.ids[s.outN[i]];
        } else if (how == Rerank.CODES) {
            // no fp32 row is read for the answer: the hits are ranked and scored by the code distance. The exact score of each returned hit is
            // computed only to measure the error of the returned score, and is not counted as a read
            for (int i = 0; i < want; i++) {
                ids[i] = sq8.ids[s.outN[i]];
                s.scoreError = Math.max(s.scoreError, Math.abs(s.outD[i] - exact(q, s.outN[i])));
            }
        } else if (how == Rerank.ALL) {
            for (int i = 0; i < m; i++) {
                int r = s.outN[i];
                float d = exact(q, r);
                s.reads++;
                int j = i;
                while (j > 0 && s.outD[j - 1] > d) {
                    s.outD[j] = s.outD[j - 1];
                    s.outN[j] = s.outN[j - 1];
                    j--;
                }
                s.outD[j] = d;
                s.outN[j] = r;
            }
            for (int i = 0; i < want; i++) ids[i] = sq8.ids[s.outN[i]];
        } else {
            // in the order of the estimates: a row is read only while its lower bound is below the K-th exact distance found so far
            float[] best = new float[K];
            int[] who = new int[K];
            int held = 0;
            for (int i = 0; i < m; i++) {
                int r = s.outN[i];
                if (held == K && code.lower(r) >= 2.0 * best[K - 1]) continue;
                float d = exact(q, r);
                s.reads++;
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
            for (int i = 0; i < want; i++) ids[i] = sq8.ids[who[i]];
        }
        return ids;
    }

    /** the library normalizes a query of the cosine like this */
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
        // the seed orders the rows, and so the build
        for (int i = rows - 1; i > 0; i--) {
            int j = random.nextInt(i + 1);
            float[] t = all[i];
            all[i] = all[j];
            all[j] = t;
        }
        data = all;
        line("DATA " + name + " rows=" + rows + " dim=" + dim + " queries=" + queries);
    }

    /** the nearest of the unit centres by the dot product */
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

    private int run(Map<String, String> o) throws IOException {
        seed = Long.parseLong(o.get("seed"));
        rows = Integer.parseInt(o.get("rows"));
        queries = Integer.parseInt(o.get("queries"));
        if (rows < 2000 || queries < 1) {
            System.err.println("needs at least 2000 rows and a query");
            return 2;
        }
        line("ONEBIT format=1");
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
        line("OPTIONS " + o + " k=" + K + " clusters=" + CLUSTERS + " oneCalibration=" + FlatIndex.CALIB + " epsilon=" + EPSILON);
        load(o.get("data"), Integer.parseInt(o.get("dim")));

        GraphIndex.Params params = GraphIndex.Params.defaults().withSq8(true);
        GraphIndex building = new GraphIndex(dim, Metric.COSINE, params);
        for (int i = 0; i < rows; i++) building.add(i, data[i]);
        sq8 = building.seal();
        building = null;
        if (sq8.rowCount() != rows) throw new IllegalStateException("the graph holds " + sq8.rowCount() + " rows");
        fp32 = new SealedGraph(
            dim,
            Metric.COSINE,
            params.withSq8(false),
            rows,
            sq8.vectors,
            null,
            null,
            null,
            null,
            sq8.ids,
            sq8.level,
            sq8.off0,
            sq8.edges0,
            sq8.upIdx,
            sq8.upOff,
            sq8.upEdges,
            sq8.entryRow,
            sq8.maxLevel,
            sq8.sortedRows
        );
        // the bytes of the segment without its vectors (they are mapped in every variant) and without codes
        long common = fp32.bytesHeld() - fp32.vectors.heapBytes();
        line(
            "GRAPH rows=" +
                rows +
                " dim=" +
                dim +
                " M=" +
                params.M() +
                " efConstruction=" +
                params.efConstruction() +
                " alpha=" +
                params.alpha() +
                " layer0Edges=" +
                sq8.edges0.length +
                " bytesWithoutVectorsAndCodes=" +
                common
        );

        // exact answers
        truth = new long[queries][K];
        IntStream.range(0, queries)
            .parallel()
            .forEach(q -> {
                float[] u = unit(asked[q]);
                Heap h = new Heap();
                for (int r = 0; r < rows; r++) {
                    float d = exact(u, r);
                    if (h.n < K) h.push(-d, r);
                    else if (d < -h.topKey()) {
                        h.pop();
                        h.push(-d, r);
                    }
                }
                for (int i = h.n - 1; i >= 0; i--) {
                    truth[q][i] = sq8.ids[h.topVal()];
                    h.pop();
                }
            });

        // clusters of the rows (spherical k-means), for the two parts that the shared parameters are taken from
        Random random = new Random(seed * 104729 + 3);
        float[][] centres = new float[CLUSTERS][];
        int[] pick = IntStream.range(0, rows).toArray();
        for (int c = 0; c < CLUSTERS; c++) {
            int j = c + random.nextInt(rows - c),
                t = pick[c];
            pick[c] = pick[j];
            pick[j] = t;
            centres[c] = sq8.rawVector(pick[c]);
        }
        int[] cluster = new int[rows];
        for (int it = 0; it < ITERATIONS; it++) {
            float[][] now = centres;
            IntStream.range(0, rows)
                .parallel()
                .forEach(r -> cluster[r] = nearest(now, sq8.rawVector(r)));
            double[][] sum = new double[CLUSTERS][dim];
            for (int r = 0; r < rows; r++) {
                float[] x = sq8.rawVector(r);
                for (int i = 0; i < dim; i++) sum[cluster[r]][i] += x[i];
            }
            float[][] next = new float[CLUSTERS][];
            for (int c = 0; c < CLUSTERS; c++) {
                float[] m = new float[dim];
                for (int i = 0; i < dim; i++) m[i] = (float) sum[c][i];
                next[c] = unit(m);
            }
            centres = next;
        }
        float[][] last = centres;
        IntStream.range(0, rows)
            .parallel()
            .forEach(r -> cluster[r] = nearest(last, sq8.rawVector(r)));
        int[] size = new int[CLUSTERS];
        for (int c : cluster) size[c]++;
        int[] order = IntStream.range(0, CLUSTERS).toArray();
        for (int i = CLUSTERS - 1; i > 0; i--) {
            int j = random.nextInt(i + 1),
                t = order[i];
            order[i] = order[j];
            order[j] = t;
        }
        boolean[] inA = new boolean[CLUSTERS];
        int held = 0;
        for (int i = 0; i < CLUSTERS && held < rows / 2; i++) {
            inA[order[i]] = true;
            held += size[order[i]];
        }
        int big = 0;
        for (int c = 1; c < CLUSTERS; c++) if (size[c] > size[big]) big = c;
        int bigCluster = big;
        int[] everyRow = IntStream.range(0, rows).toArray();
        int[] partA = IntStream.range(0, rows)
            .filter(r -> inA[cluster[r]])
            .toArray();
        // the first rows of the largest cluster in the order of their ids, which is the order of the build
        int[] one = IntStream.range(0, rows)
            .mapToLong(r -> (sq8.ids[r] << 32) | r)
            .sorted()
            .mapToInt(x -> (int) x)
            .filter(r -> cluster[r] == bigCluster)
            .limit(FlatIndex.CALIB)
            .toArray();
        inSubset = new boolean[SUBSETS.length][queries];
        int[] members = new int[SUBSETS.length];
        for (int q = 0; q < queries; q++) {
            int c = nearest(last, unit(asked[q]));
            inSubset[0][q] = true;
            inSubset[1][q] = !inA[c];
            inSubset[2][q] = c != bigCluster;
            for (int s = 0; s < SUBSETS.length; s++) if (inSubset[s][q]) members[s]++;
        }
        line(
            "CLUSTERS sizes=" +
                Arrays.toString(size) +
                " partA=" +
                Arrays.toString(inA) +
                " rowsA=" +
                partA.length +
                " largest=" +
                big +
                " rowsOfOne=" +
                one.length +
                " queries=" +
                members[0] +
                " queriesOutsideA=" +
                members[1] +
                " queriesOutsideOne=" +
                members[2]
        );
        for (int s = 0; s < SUBSETS.length; s++) if (members[s] == 0) fail("no query in the subset " + SUBSETS[s]);

        // the codes
        float[][] turn = rotation(new Random(seed * 15485863 + 5));
        float[][] turnedRows = new float[rows][];
        IntStream.range(0, rows)
            .parallel()
            .forEach(r -> {
                float[] x = sq8.rawVector(r),
                    y = new float[dim];
                for (int i = 0; i < dim; i++) y[i] = Kern.dot(turn[i], 0, x, 0, dim);
                turnedRows[r] = y;
            });
        float[][] unitQueries = new float[queries][],
            turnedQueries = new float[queries][dim];
        for (int q = 0; q < queries; q++) unitQueries[q] = unit(asked[q]);
        IntStream.range(0, queries)
            .parallel()
            .forEach(q -> {
                for (int i = 0; i < dim; i++) turnedQueries[q][i] = Kern.dot(turn[i], 0, unitQueries[q], 0, dim);
            });
        Threshold ham = new Threshold(everyRow),
            hamA = new Threshold(partA),
            hamOne = new Threshold(one);
        Estimate est = new Estimate(everyRow, turn, turnedRows),
            estA = new Estimate(partA, turn, turnedRows),
            estOne = new Estimate(one, turn, turnedRows),
            plain = new Estimate(everyRow, null, null);
        long thresholdBytes = 8L * ham.words,
            estimateBytes = dim / 8 + 8L,
            mean = 4L * dim,
            matrix = 4L * dim * dim;

        List<Variant> variants = new ArrayList<>();
        variants.add(new Variant("fp32", q -> r -> exact(unitQueries[q], r), Rerank.NONE, 0, 0));
        variants.add(
            new Variant(
                "sq8",
                q -> {
                    float[] u = unitQueries[q];
                    float sum = Kern.sum(u, dim);
                    return r -> 1f - (sq8.qbase[r] * sum + sq8.qdelta[r] * Kern.dotQ8(u, sq8.codes, r * dim, dim));
                },
                Rerank.ALL,
                dim + 12L,
                0
            )
        );
        // S33 (#518): the same codes and walk as sq8, no rerank: the hits are ranked and scored by the code distance
        variants.add(
            new Variant(
                "sq8-only",
                q -> {
                    float[] u = unitQueries[q];
                    float sum = Kern.sum(u, dim);
                    return r -> 1f - (sq8.qbase[r] * sum + sq8.qdelta[r] * Kern.dotQ8(u, sq8.codes, r * dim, dim));
                },
                Rerank.CODES,
                dim + 12L,
                0
            )
        );
        variants.add(new Variant("ham", q -> ham.query(unitQueries[q]), Rerank.ALL, thresholdBytes, mean));
        variants.add(new Variant("ham-a", q -> hamA.query(unitQueries[q]), Rerank.ALL, thresholdBytes, mean));
        variants.add(new Variant("ham-one", q -> hamOne.query(unitQueries[q]), Rerank.ALL, thresholdBytes, mean));
        for (Rerank how : new Rerank[] { Rerank.ALL, Rerank.BOUND }) {
            String base = how == Rerank.ALL ? "rabitq" : "rabitq-bound";
            variants.add(new Variant(base, q -> est.query(unitQueries[q], turnedQueries[q]), how, estimateBytes, mean + matrix));
            variants.add(new Variant(base + "-a", q -> estA.query(unitQueries[q], turnedQueries[q]), how, estimateBytes, mean + matrix));
            variants.add(new Variant(base + "-one", q -> estOne.query(unitQueries[q], turnedQueries[q]), how, estimateBytes, mean + matrix));
        }
        variants.add(new Variant("norot", q -> plain.query(unitQueries[q], null), Rerank.ALL, estimateBytes, mean));

        // the copy of the walk against the library
        int differ = 0;
        for (int v = 0; v < 2; v++) {
            SealedGraph library = v == 0 ? fp32 : sq8;
            Variant mine = variants.get(v);
            Scratch s = new Scratch(rows);
            for (int ef : CHECKED) {
                for (int q = 0; q < queries; q++) {
                    long[] a = search(unitQueries[q], mine.codes().apply(q), mine.rerank(), ef, s);
                    Hit[] b = library.search(asked[q], K, null, ef);
                    boolean same = a.length == b.length;
                    for (int i = 0; same && i < a.length; i++) same = a[i] == b[i].id();
                    if (!same) {
                        differ++;
                        fail("the copy of the walk and the library differ: " + mine.name() + " ef=" + ef + " query=" + q);
                    }
                }
            }
        }
        line("CHECK searches=" + 2 * CHECKED.length * queries + " differ=" + differ);

        curve.add("variant\tef\tsubset\tqueries\trecall\tcodeDistances\tfp32Reads\tscoreError");
        memory.add("variant\tbytesWithoutCodes\tcodeBytesPerRow\tsharedBytes\tbytesPerRow");
        double[] bytesPerRow = new double[variants.size()];
        // recall, code distances and fp32 reads by variant, subset and beam width
        double[][][][] at = new double[variants.size()][SUBSETS.length][GRID.length][4];
        ThreadLocal<Scratch> scratch = ThreadLocal.withInitial(() -> new Scratch(rows));
        for (int v = 0; v < variants.size(); v++) {
            Variant variant = variants.get(v);
            bytesPerRow[v] = (double) common / rows + variant.codeBytesPerRow() + (double) variant.sharedBytes() / rows;
            memory.add(
                variant.name() +
                    "\t" +
                    f((double) common / rows, 2) +
                    "\t" +
                    variant.codeBytesPerRow() +
                    "\t" +
                    variant.sharedBytes() +
                    "\t" +
                    f(bytesPerRow[v], 2)
            );
            for (int g = 0; g < GRID.length; g++) {
                int ef = GRID[g];
                long[][] per = new long[queries][3];
                float[] error = new float[queries];
                IntStream.range(0, queries)
                    .parallel()
                    .forEach(q -> {
                        Scratch s = scratch.get();
                        s.codes = 0;
                        s.reads = 0;
                        s.scoreError = 0;
                        long[] hits = search(unitQueries[q], variant.codes().apply(q), variant.rerank(), ef, s);
                        int found = 0;
                        for (long h : hits) for (long t : truth[q]) if (h == t) found++;
                        per[q][0] = found;
                        per[q][1] = s.codes;
                        per[q][2] = s.reads;
                        error[q] = s.scoreError;
                    });
                for (int sub = 0; sub < SUBSETS.length; sub++) {
                    long found = 0,
                        codes = 0,
                        reads = 0;
                    double worst = 0;
                    for (int q = 0; q < queries; q++) {
                        if (!inSubset[sub][q]) continue;
                        found += per[q][0];
                        codes += per[q][1];
                        reads += per[q][2];
                        worst = Math.max(worst, error[q]);
                    }
                    double n = Math.max(1, members[sub]);
                    at[v][sub][g] = new double[] { found / (n * K), codes / n, reads / n, worst };
                    curve.add(
                        variant.name() +
                            "\t" +
                            ef +
                            "\t" +
                            SUBSETS[sub] +
                            "\t" +
                            members[sub] +
                            "\t" +
                            f(at[v][sub][g][0], 5) +
                            "\t" +
                            f(at[v][sub][g][1], 2) +
                            "\t" +
                            f(at[v][sub][g][2], 2) +
                            "\t" +
                            f(at[v][sub][g][3], 6)
                    );
                }
            }
            line("VARIANT " + variant.name() + " bytesPerRow=" + f(bytesPerRow[v], 2) + " recallAt100=" + f(at[v][0][6][0], 5));
        }

        matched.add("variant\tsubset\ttarget\tfirstEf\trecallThere\tcodeDistances\tfp32Reads");
        for (int v = 0; v < variants.size(); v++) {
            for (int sub = 0; sub < SUBSETS.length; sub++) {
                for (double target : TARGETS) {
                    double[] m = matchedAt(at[v][sub], target);
                    matched.add(
                        variants.get(v).name() +
                            "\t" +
                            SUBSETS[sub] +
                            "\t" +
                            target +
                            "\t" +
                            (m == null ? "-" : GRID[(int) m[0]]) +
                            "\t" +
                            (m == null ? "-\t-\t-" : f(at[v][sub][(int) m[0]][0], 5) + "\t" + f(m[1], 2) + "\t" + f(m[2], 2))
                    );
                }
            }
        }
        judge(variants, bytesPerRow, at, o);
        return 0;
    }

    /**
     * The index in the grid of the first beam width that reaches the target, and the code distances and fp32 reads at the target, interpolated
     * linearly in recall between that width and the one before it (at the first width: its own). Null when no width reaches the target.
     */
    private static double[] matchedAt(double[][] byEf, double target) {
        for (int g = 0; g < byEf.length; g++) {
            if (byEf[g][0] < target) continue;
            if (g == 0) return new double[] { 0, byEf[0][1], byEf[0][2] };
            double w = (target - byEf[g - 1][0]) / (byEf[g][0] - byEf[g - 1][0]);
            return new double[] { g, byEf[g - 1][1] + w * (byEf[g][1] - byEf[g - 1][1]), byEf[g - 1][2] + w * (byEf[g][2] - byEf[g - 1][2]) };
        }
        return null;
    }

    private static int index(List<Variant> variants, String name) {
        for (int v = 0; v < variants.size(); v++) if (variants.get(v).name().equals(name)) return v;
        throw new IllegalStateException(name);
    }

    /** the six bars of the screen for the two judged variants, in this run */
    private void judge(List<Variant> variants, double[] bytesPerRow, double[][][][] at, Map<String, String> o) {
        summary.add("## 1-bit code screen, dim " + dim + ", rows " + rows + ", seed " + o.get("seed"));
        summary.add("");
        summary.add("| Arm | Bar | Target | Value | Bound | Holds |");
        summary.add("|---|---|---|---|---|---|");
        int full = index(variants, "fp32"),
            control = index(variants, "sq8");
        int only = index(variants, "sq8-only");
        for (double target : TARGETS) {
            double[] mine = matchedAt(at[only][0], target),
                theirs = matchedAt(at[control][0], target);
            bar("sq8-only", "1 reach", f(target, 2), mine == null ? "not reached" : "ef " + GRID[(int) mine[0]], "an ef of the grid", mine != null);
            ratio("sq8-only", "2 code distances over sq8", target, mine, theirs, 1, 1.5);
        }
        for (String name : new String[] { "rabitq", "rabitq-bound" }) {
            int v = index(variants, name);
            double[] top = matchedAt(at[v][0], 0.99);
            bar(name, "1 reach", "0.99", top == null ? "not reached" : "ef " + GRID[(int) top[0]], "an ef of the grid", top != null);
            double share = bytesPerRow[v] / bytesPerRow[control];
            bar(name, "2 bytes over sq8", "-", f(share, 4), "at most 0.5", share <= 0.5);
            for (double target : TARGETS) {
                double[] mine = matchedAt(at[v][0], target),
                    theirs = matchedAt(at[control][0], target),
                    none = matchedAt(at[full][0], target);
                ratio(name, "3 fp32 reads over sq8", target, mine, theirs, 2, 3.0);
                ratio(name, "4 fp32 reads over fp32", target, mine, none, 2, 0.25);
                ratio(name, "5 code distances over sq8", target, mine, theirs, 1, 3.0);
            }
            String[] suffix = { "-a", "-one" };
            for (int d = 0; d < 2; d++) {
                int moved = index(variants, name + suffix[d]),
                    sub = d + 1;
                for (double target : TARGETS) {
                    double[] mine = matchedAt(at[v][sub], target);
                    if (mine == null) {
                        bar(name, "6 recall of " + name + suffix[d] + " on " + SUBSETS[sub], f(target, 2), "not reached", "reach", false);
                        continue;
                    }
                    int g = (int) mine[0];
                    double gap = at[moved][sub][g][0] - at[v][sub][g][0];
                    bar(
                        name,
                        "6 recall of " + name + suffix[d] + " minus " + name + " on " + SUBSETS[sub] + " at ef " + GRID[g],
                        f(target, 2),
                        f(gap, 5),
                        "at least -" + SLACK,
                        gap >= -SLACK - 1e-12
                    );
                }
            }
        }
    }

    private void ratio(String name, String what, double target, double[] mine, double[] other, int column, double bound) {
        // a control that does not reach the target cannot be beaten on cost: the bar holds if the arm reaches it
        boolean holds = mine != null && (other == null || mine[column] <= bound * other[column]);
        String value = mine == null ? "not reached" : other == null ? "control does not reach it" : f(mine[column] / other[column], 4);
        bar(name, what, f(target, 2), value, "at most " + bound, holds);
    }

    private void bar(String name, String what, String target, String value, String bound, boolean holds) {
        summary.add("| `" + name + "` | " + what + " | " + target + " | " + value + " | " + bound + " | " + (holds ? "yes" : "no") + " |");
        line(
            "BAR arm=" +
                name +
                " bar=" +
                what.charAt(0) +
                " target=" +
                target +
                " value=" +
                value.replace(' ', '_') +
                " holds=" +
                holds +
                " what=" +
                what.replace(' ', '_')
        );
    }

    public static void main(String[] args) throws IOException {
        Map<String, String> o = new LinkedHashMap<>();
        o.put("seed", "1");
        o.put("data", "");
        o.put("rows", "100000");
        o.put("dim", "0");
        o.put("queries", "1000");
        o.put("out", "target/one-bit/out");
        for (int i = 0; i < args.length; i += 2) {
            String name = args[i].startsWith("--") ? args[i].substring(2) : "";
            if (!o.containsKey(name) || i + 1 >= args.length) {
                System.err.println("unknown option or missing value: " + args[i]);
                System.exit(2);
            }
            o.put(name, args[i + 1]);
        }
        OneBitScreen run = new OneBitScreen();
        int code = run.run(o);
        if (code == 0) {
            Path out = Path.of(o.get("out"));
            Files.createDirectories(out);
            Files.write(out.resolve("result.txt"), run.lines);
            Files.write(out.resolve("onebit.tsv"), run.curve);
            Files.write(out.resolve("memory.tsv"), run.memory);
            Files.write(out.resolve("matched.tsv"), run.matched);
            Files.write(out.resolve("summary.md"), run.summary);
            code = run.failures == 0 ? 0 : 1;
        }
        System.exit(code);
    }
}
