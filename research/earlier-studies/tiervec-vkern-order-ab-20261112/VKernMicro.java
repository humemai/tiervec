package ai.humem.tiervec;

import java.io.InputStream;
import java.security.MessageDigest;
import java.util.Arrays;
import java.util.HexFormat;
import java.util.Locale;
import java.util.Random;

/**
 * Kernel micro of the study tiervec-vkern-order-ab-20261112. It lives in the STUDY folder, never in the tiervec repo (src/bench is a pinned path of other
 * studies); it is in package ai.humem.tiervec only because VKern is package-private. One JVM per run: the first call of every kernel and length (the
 * interpreter), a long warm-up through every tier, timed blocks, then the bits again. The arm is the class directory that comes second on the class path.
 * Properties: vm.fixed (arm B: exit 3 when a result changes bits), vm.warm (rotations of 10,000 calls per timed cell), vm.blocks, vm.b768, vm.b128.
 */
public final class VKernMicro {
    static int sink; // the blackhole: the xor of the bits of every result, printed at the end
    static final int[] SIZES = {768, 128, 33, 17}; // the first TIMED lengths are warmed up and timed, the others are only checked for their bits
    static final int TIMED = 2;
    static final String[] KERN = {"dot", "l2", "dotq8"};

    static final class Data {
        final float[] a, b, q;
        final byte[] c;
        final int n;

        Data(int n, long seed) {
            Random r = new Random(seed);
            this.n = n;
            a = new float[n];
            b = new float[n];
            q = new float[n];
            c = new byte[n];
            for (int i = 0; i < n; i++) {
                a[i] = r.nextFloat() - 0.5f;
                b[i] = r.nextFloat() - 0.5f;
                q[i] = r.nextFloat() - 0.5f;
                c[i] = (byte) (r.nextInt(255) - 127);
            }
        }
    }

    static int dot(Data d, int calls) {
        float[] a = d.a, b = d.b;
        int n = d.n, x = 0;
        for (int i = 0; i < calls; i++) x ^= Float.floatToRawIntBits(VKern.dot(a, 0, b, 0, n));
        return x;
    }

    static int l2(Data d, int calls) {
        float[] a = d.a, b = d.b;
        int n = d.n, x = 0;
        for (int i = 0; i < calls; i++) x ^= Float.floatToRawIntBits(VKern.l2(a, 0, b, 0, n));
        return x;
    }

    static int q8(Data d, int calls) {
        float[] q = d.q;
        byte[] c = d.c;
        int n = d.n, x = 0;
        for (int i = 0; i < calls; i++) x ^= Float.floatToRawIntBits(VKern.dotQ8(q, c, 0, n));
        return x;
    }

    static int run(int k, Data d, int calls) {
        return k == 0 ? dot(d, calls) : k == 1 ? l2(d, calls) : q8(d, calls);
    }

    static double med(double[] a) {
        double[] c = a.clone();
        Arrays.sort(c);
        int n = c.length;
        return n % 2 == 1 ? c[n / 2] : (c[n / 2 - 1] + c[n / 2]) / 2;
    }

    static String sha(Class<?> c) throws Exception {
        try (InputStream in = c.getResourceAsStream(c.getSimpleName() + ".class")) {
            return HexFormat.of().formatHex(MessageDigest.getInstance("SHA-256").digest(in.readAllBytes()));
        }
    }

    /** the IDENT line: which VKern.class (and VKernels.class) this JVM loaded, and the lane count of the species */
    static String ident() throws Exception {
        return "IDENT jdk=" + System.getProperty("java.version") + " lanes=" + VKern.L + " q8ok=" + VKern.Q8_OK
            + " vkern_sha256=" + sha(VKern.class) + " vkernels_sha256=" + sha(VKernels.class);
    }

    public static void main(String[] args) throws Exception {
        int warm = Integer.getInteger("vm.warm", 1000), blocks = Integer.getInteger("vm.blocks", 21), chunk = 10_000;
        int b768 = Integer.getInteger("vm.b768", 200_000), b128 = Integer.getInteger("vm.b128", 1_000_000);
        boolean fixed = Boolean.getBoolean("vm.fixed");
        int nk = VKern.Q8_OK ? 3 : 2, midAt = Math.min(10, warm);
        System.out.println(ident() + " fixed=" + fixed + " warm=" + warm + " blocks=" + blocks);
        Data[] d = new Data[SIZES.length];
        for (int s = 0; s < d.length; s++) d[s] = new Data(SIZES[s], 700 + s);
        int[][] first = new int[nk][SIZES.length], mid = new int[nk][SIZES.length], last = new int[nk][SIZES.length];
        for (int s = 0; s < d.length; s++) for (int k = 0; k < nk; k++) first[k][s] = run(k, d[s], 1); // the first call of each kernel and length
        for (int r = 1; r <= warm; r++) { // the warm-up: all timed cells in rotation, so every kernel goes through C1 and C2 together
            for (int s = 0; s < TIMED; s++) for (int k = 0; k < nk; k++) sink ^= run(k, d[s], chunk);
            if (r == midAt) for (int s = 0; s < TIMED; s++) for (int k = 0; k < nk; k++) mid[k][s] = run(k, d[s], 1); // after midAt * 10,000 (100,000) calls
        }
        double[][][] ns = new double[nk][TIMED][blocks];
        for (int b = 0; b < blocks; b++) {
            for (int s = 0; s < TIMED; s++) {
                for (int k = 0; k < nk; k++) {
                    int calls = SIZES[s] >= 768 ? b768 : b128;
                    long t0 = System.nanoTime();
                    int x = run(k, d[s], calls);
                    long dt = System.nanoTime() - t0;
                    sink ^= x;
                    ns[k][s][b] = (double) dt / calls;
                }
            }
        }
        for (int s = 0; s < TIMED; s++) for (int k = 0; k < nk; k++) last[k][s] = run(k, d[s], 1);
        for (int s = TIMED; s < SIZES.length; s++) {
            for (int k = 0; k < nk; k++) {
                sink ^= run(k, d[s], 100_000); // the odd lengths (the tail loop): 100,000 calls, then the bits
                mid[k][s] = last[k][s] = run(k, d[s], 1);
            }
        }
        int cells = 0, changed = 0;
        for (int k = 0; k < nk; k++) {
            for (int s = 0; s < SIZES.length; s++) {
                boolean same = first[k][s] == mid[k][s] && first[k][s] == last[k][s];
                cells++;
                if (!same) changed++;
                System.out.println(String.format(Locale.ROOT, "BITS kernel=%s n=%d first=%08x mid=%08x last=%08x same=%b", KERN[k], SIZES[s], first[k][s], mid[k][s], last[k][s], same));
            }
        }
        for (int k = 0; k < nk; k++) {
            for (int s = 0; s < TIMED; s++) {
                double[] v = ns[k][s].clone();
                Arrays.sort(v);
                double h1 = med(Arrays.copyOfRange(ns[k][s], 0, blocks / 2)), h2 = med(Arrays.copyOfRange(ns[k][s], blocks / 2, blocks));
                System.out.println(String.format(Locale.ROOT, "MICRO kernel=%s n=%d ns_med=%.4f ns_min=%.4f ns_max=%.4f first_half_med=%.4f second_half_med=%.4f blocks=%d",
                    KERN[k], SIZES[s], med(v), v[0], v[v.length - 1], h1, h2, blocks));
            }
        }
        System.out.println("SINK " + sink);
        System.out.println(String.format(Locale.ROOT, "BITS-SUMMARY cells=%d changed=%d fixed=%b lanes=%d", cells, changed, fixed, VKern.L));
        if (fixed && changed > 0) {
            System.out.println("CHECK FAIL fixed-order: " + changed + " of " + cells + " cells changed bits between the first call and later calls");
            System.exit(3);
        }
        System.out.println("CHECK ok vkern-micro");
    }
}
