package ai.humem.tiervec;

import java.io.InputStream;
import java.lang.management.GarbageCollectorMXBean;
import java.lang.management.ManagementFactory;
import java.nio.file.Files;
import java.nio.file.Path;
import java.security.MessageDigest;
import java.util.Arrays;
import java.util.HexFormat;
import java.util.Locale;
import java.util.SplittableRandom;

/**
 * What the two harnesses of the kits snap163 and chunk181 share: the identity line, the data generator, the checksum of the answers, and the
 * search measurement. With -Dp.check=true no time is printed (the functional check of the laptop): only the identity, the state, and the checksums.
 */
final class Common {
    private Common() {}

    static final boolean CHECK = Boolean.getBoolean("p.check");
    static final long QUERY_BASE = 2_000_000L;

    interface Searcher {
        Hit[] search(float[] q);
    }

    static String cpusAllowed() throws Exception {
        for (String line : Files.readAllLines(Path.of("/proc/self/status"))) {
            if (line.startsWith("Cpus_allowed_list:")) return line.substring(line.indexOf(':') + 1).trim();
        }
        return "unknown";
    }

    /** the sha256 of the class file that this JVM loads for c (a nested class too) */
    static String sha(Class<?> c) throws Exception {
        try (InputStream in = c.getResourceAsStream("/" + c.getName().replace('.', '/') + ".class")) {
            return HexFormat.of().formatHex(MessageDigest.getInstance("SHA-256").digest(in.readAllBytes()));
        }
    }

    private static String collectors() {
        StringBuilder b = new StringBuilder();
        for (GarbageCollectorMXBean g : ManagementFactory.getGarbageCollectorMXBeans()) {
            if (b.length() > 0) b.append(',');
            b.append(g.getName().replace(' ', '_'));
        }
        return b.toString();
    }

    static String ident(Class<?> key) throws Exception {
        return "IDENT jdk=" + Runtime.version() + " cpus=" + cpusAllowed() + " lanes=" + Kern.lanes() + " vector=" + Kernels.JVM_VECTOR
            + " gc=" + collectors() + " lib_sha256=" + sha(key);
    }

    static long gcCount() {
        long n = 0;
        for (GarbageCollectorMXBean g : ManagementFactory.getGarbageCollectorMXBeans()) n += Math.max(0, g.getCollectionCount());
        return n;
    }

    static long gcMillis() {
        long n = 0;
        for (GarbageCollectorMXBean g : ManagementFactory.getGarbageCollectorMXBeans()) n += Math.max(0, g.getCollectionTime());
        return n;
    }

    /**
     * The clustered generator of the tests (GraphT.Gen), with StrictMath so that the vectors are the same bit for bit on every JVM: unit
     * centroids, each vector = normalize(centroid + noise). Deterministic by (seed, id).
     */
    static final class Gen {
        final int dim;
        final long seed;
        final float[][] cent;
        final float sigma = 0.4f;

        Gen(int dim, long seed, int clusters) {
            this.dim = dim;
            this.seed = seed;
            cent = new float[clusters][dim];
            SplittableRandom r = new SplittableRandom(seed ^ 0x5DEECE66DL);
            for (float[] c : cent) {
                for (int i = 0; i < dim; i++) c[i] = (float) gauss(r);
                norm(c);
            }
        }

        float[] vec(long id) {
            SplittableRandom r = new SplittableRandom(seed * 0x9E3779B97F4A7C15L + id * 0xD1B54A32D192ED03L + 17);
            float[] v = new float[dim];
            float[] c = cent[(int) Math.floorMod(id * 0x9E3779B97F4A7C15L >>> 20, (long) cent.length)];
            for (int i = 0; i < dim; i++) v[i] = c[i] + sigma * (float) gauss(r) / (float) StrictMath.sqrt(dim) * 4f;
            norm(v);
            return v;
        }
    }

    private static double gauss(SplittableRandom r) {
        double u = 1 - r.nextDouble(), v = r.nextDouble();
        return StrictMath.sqrt(-2 * StrictMath.log(u)) * StrictMath.cos(2 * StrictMath.PI * v);
    }

    private static void norm(float[] v) {
        double n = 0;
        for (float x : v) n += (double) x * x;
        float inv = (float) (1 / StrictMath.sqrt(n));
        for (int i = 0; i < v.length; i++) v[i] *= inv;
    }

    private static long mix(long z) {
        z = (z ^ (z >>> 30)) * 0xBF58476D1CE4E5B9L;
        z = (z ^ (z >>> 27)) * 0x94D049BB133111EBL;
        return z ^ (z >>> 31);
    }

    /** folds one answer (its length, ids, and score bits, in order) into a checksum */
    private static long digest(long h, Hit[] answer) {
        h = mix(h ^ answer.length);
        for (Hit x : answer) {
            h = mix(h ^ x.id());
            h = mix(h ^ Float.floatToRawIntBits(x.score()));
        }
        return h;
    }

    private static long digestAll(Hit[][] answers) {
        long h = 0;
        for (Hit[] a : answers) h = digest(h, a);
        return h;
    }

    private static long percentile(long[] sorted, double p) {
        return sorted[(int) Math.min(sorted.length - 1, Math.floor(p * sorted.length))];
    }

    /**
     * warm passes over the queries, then timed passes. Prints the BITS line (the checksum of the answers of the first pass and of the last one,
     * which must be equal) and, unless this is a functional check, VALUE name=search_p50_ns, the p50 of the timed searches. Returns a sink.
     */
    static long search(Searcher s, float[][] qs, int warm, int passes) {
        int nq = qs.length;
        Hit[][] got = new Hit[nq][];
        long sink = 0, first = 0;
        for (int p = 0; p < warm; p++) {
            for (int i = 0; i < nq; i++) {
                got[i] = s.search(qs[i]);
                sink += got[i].length;
            }
            if (p == 0) first = digestAll(got);
        }
        if (CHECK) {
            for (int i = 0; i < nq; i++) got[i] = s.search(qs[i]);
            System.out.println(String.format(Locale.ROOT, "BITS first=%016x last=%016x", first, digestAll(got)));
            return sink;
        }
        long[] lat = new long[passes * nq];
        long gc0 = gcCount(), gcms0 = gcMillis();
        for (int p = 0; p < passes; p++) {
            for (int i = 0; i < nq; i++) {
                long t0 = System.nanoTime();
                Hit[] h = s.search(qs[i]);
                lat[p * nq + i] = System.nanoTime() - t0;
                got[i] = h;
                sink += h.length;
            }
        }
        long gc1 = gcCount(), gcms1 = gcMillis();
        double mean = 0;
        for (long t : lat) mean += t;
        mean /= lat.length;
        Arrays.sort(lat);
        System.out.println(String.format(Locale.ROOT, "BITS first=%016x last=%016x", first, digestAll(got)));
        System.out.println("VALUE name=search_p50_ns v=" + percentile(lat, 0.5));
        System.out.println(String.format(Locale.ROOT, "INFO search_samples=%d search_p99_ns=%d search_mean_ns=%.1f search_gc_collections=%d search_gc_ms=%d",
            lat.length, percentile(lat, 0.99), mean, gc1 - gc0, gcms1 - gcms0));
        return sink;
    }
}
