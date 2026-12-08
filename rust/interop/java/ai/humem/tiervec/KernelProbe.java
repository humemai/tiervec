package ai.humem.tiervec;

/**
 * The fp32 and SQ8 kernels of the JVM at every length from 1 to 140 (every block boundary of 4, 8 and 16 lanes, minus 1, exact and plus 1), written as
 * hex score bits for the Rust test {@code java_kernels_give_equal_bits_at_every_block_boundary} (issue #438). Line 1 is {@code lanes} and the float
 * lanes (0: scalar twins); then one line per length: n, then {@code Kern.dot}, {@code Kern.l2}, {@code Kern.dotQ8} (graph and SQ8 kernels, {@code VKern}),
 * the three scalar twins, and {@code Kernels.dot}, {@code Kernels.l2sq} (flat tier, {@code VKernels}). Argument {@code cold} writes the scores of the
 * first calls of the process; {@code warm} calls every kernel 300000 times first, so that C2 has compiled them.
 */
public final class KernelProbe {
    static int MAXD = 140;
    static float[] gen(long seed, int n) {
        float[] r = new float[n];
        long x = seed;
        for (int i = 0; i < n; i++) {
            x = x * 6364136223846793005L + 1442695040888963407L;
            int m = (int) ((x >>> 40) & 0xFFFFFF);
            int e = (int) ((x >>> 20) & 7);
            r[i] = (m / 16777216f - 0.5f) * (1 << e);
        }
        return r;
    }
    static byte[] genb(long seed, int n) {
        byte[] r = new byte[n]; long x = seed;
        for (int i = 0; i < n; i++) { x = x * 6364136223846793005L + 1442695040888963407L; r[i] = (byte) ((x >>> 33) & 0xFF); }
        return r;
    }
    public static void main(String[] a) {
        boolean warm = a[0].equals("warm");
        float[] x = gen(1, MAXD), y = gen(2, MAXD); byte[] c = genb(3, MAXD);
        StringBuilder sb = new StringBuilder();
        float sink = 0;
        if (warm) {
            for (int it = 0; it < 300000; it++) for (int d : new int[]{13, 8, 16, 17, 33, 5, 64}) {
                sink += Kern.dot(x, 0, y, 0, d) + Kern.l2(x, 0, y, 0, d) + Kern.dotQ8(x, c, 0, d)
                    + Kernels.dot(x, 0, y, 0, d) + Kernels.l2sq(x, 0, y, 0, d) + Kernels.dotScalar(x, 0, y, 0, d) + Kernels.l2sqScalar(x, 0, y, 0, d) + Kernels.dotF8Scalar(x, 0, c, 0, d);
            }
        }
        sb.append("lanes\t").append(Kern.lanes()).append('\n');
        for (int d = 1; d <= MAXD; d++) {
            sb.append(d).append('\t').append(Integer.toHexString(Float.floatToRawIntBits(Kern.dot(x, 0, y, 0, d))))
              .append('\t').append(Integer.toHexString(Float.floatToRawIntBits(Kern.l2(x, 0, y, 0, d))))
              .append('\t').append(Integer.toHexString(Float.floatToRawIntBits(Kern.dotQ8(x, c, 0, d))))
              .append('\t').append(Integer.toHexString(Float.floatToRawIntBits(Kernels.dotScalar(x, 0, y, 0, d))))
              .append('\t').append(Integer.toHexString(Float.floatToRawIntBits(Kernels.l2sqScalar(x, 0, y, 0, d))))
              .append('\t').append(Integer.toHexString(Float.floatToRawIntBits(Kernels.dotF8Scalar(x, 0, c, 0, d))))
              .append('\t').append(Integer.toHexString(Float.floatToRawIntBits(Kernels.dot(x, 0, y, 0, d))))
              .append('\t').append(Integer.toHexString(Float.floatToRawIntBits(Kernels.l2sq(x, 0, y, 0, d))))
              .append('\n');
        }
        System.out.print(sb);
        if (sink == 42.1234f) System.err.println(sink);
    }
}
