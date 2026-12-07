import java.util.Arrays;
import java.util.SplittableRandom;
import jdk.incubator.vector.ByteVector;
import jdk.incubator.vector.FloatVector;
import jdk.incubator.vector.IntVector;
import jdk.incubator.vector.VectorOperators;
import jdk.incubator.vector.VectorShape;
import jdk.incubator.vector.VectorSpecies;

/**
 * Toy for the native-image Vector API question (own-vector-20261107). Four kernels over a flat array of N vectors of DIM dims:
 * fp32 dot, int8 dot, each as a Vector API version and a plain scalar loop. One jsonl row per kernel on stdout.
 * usage: Toy LABEL [N=100000] [WARMUP_SCANS=15] [TIMED_SCANS=20] [BUDGET_MS=25000]
 * Vector API objects live only in locals of the hot method, species are static final (the oracle/graal#14751 advice).
 */
public final class Toy {
  static final int DIM = 768;
  static final VectorSpecies<Float> FS = FloatVector.SPECIES_PREFERRED;
  static final VectorSpecies<Integer> IS = IntVector.SPECIES_PREFERRED;
  // 2026-11-11: the i8 kernel needs a byte vector of IS.length() bytes (8 or more, the 64-bit minimum); a baseline (-march=compatibility) image reports
  // a preferred int species of 2 lanes, where forBitSize(16) threw at class init and killed every kernel. BS = null then, the i8 vector kernel is skipped.
  static final VectorSpecies<Byte> BS = IS.length() >= 8 ? VectorSpecies.of(byte.class, VectorShape.forBitSize(IS.length() * 8)) : null;

  static float dotF32Vec(float[] a, int ao, float[] b, int bo) {
    FloatVector acc = FloatVector.zero(FS);
    final int step = FS.length();
    for (int i = 0; i < DIM; i += step)
      acc = FloatVector.fromArray(FS, a, ao + i).fma(FloatVector.fromArray(FS, b, bo + i), acc);
    return acc.reduceLanes(VectorOperators.ADD);
  }

  static float dotF32Scalar(float[] a, int ao, float[] b, int bo) {
    float s = 0f;
    for (int i = 0; i < DIM; i++)
      s += a[ao + i] * b[bo + i];
    return s;
  }

  static int dotI8Vec(byte[] a, int ao, byte[] b, int bo) {
    IntVector acc = IntVector.zero(IS);
    final int step = IS.length();
    for (int i = 0; i < DIM; i += step) {
      IntVector va = (IntVector) ByteVector.fromArray(BS, a, ao + i).convertShape(VectorOperators.B2I, IS, 0);
      IntVector vb = (IntVector) ByteVector.fromArray(BS, b, bo + i).convertShape(VectorOperators.B2I, IS, 0);
      acc = acc.add(va.mul(vb));
    }
    return acc.reduceLanes(VectorOperators.ADD);
  }

  static int dotI8Scalar(byte[] a, int ao, byte[] b, int bo) {
    int s = 0;
    for (int i = 0; i < DIM; i++)
      s += a[ao + i] * b[bo + i];
    return s;
  }

  // One scan = one query against n vectors. The scan loops are separate methods so each kernel is compiled on its own.
  static double scanF32Vec(float[] data, float[] q, int n) {
    double sum = 0;
    for (int v = 0; v < n; v++) sum += dotF32Vec(data, v * DIM, q, 0);
    return sum;
  }

  static double scanF32Scalar(float[] data, float[] q, int n) {
    double sum = 0;
    for (int v = 0; v < n; v++) sum += dotF32Scalar(data, v * DIM, q, 0);
    return sum;
  }

  static long scanI8Vec(byte[] data, byte[] q, int n) {
    long sum = 0;
    for (int v = 0; v < n; v++) sum += dotI8Vec(data, v * DIM, q, 0);
    return sum;
  }

  static long scanI8Scalar(byte[] data, byte[] q, int n) {
    long sum = 0;
    for (int v = 0; v < n; v++) sum += dotI8Scalar(data, v * DIM, q, 0);
    return sum;
  }

  interface Scan { double run(int queryIndex); }

  static void measure(String label, String kernel, String impl, int n, int warm, int timed, long budgetMs, Scan scan) {
    long t0 = System.nanoTime();
    for (int i = 0; i < warm; i++) {
      scan.run(i % 4);
      if ((System.nanoTime() - t0) / 1_000_000 > budgetMs / 2) break;
    }
    long[] ns = new long[timed];
    int done = 0;
    double firstCheck = 0;
    long t1 = System.nanoTime();
    for (int i = 0; i < timed; i++) {
      long s = System.nanoTime();
      double c = scan.run(i % 4);
      ns[i] = System.nanoTime() - s;
      if (i < 4) firstCheck += c;
      done++;
      if (done >= 3 && (System.nanoTime() - t1) / 1_000_000 > budgetMs) break;
    }
    long[] sorted = Arrays.copyOf(ns, done);
    Arrays.sort(sorted);
    double median = sorted[done / 2] / (double) n;
    double min = sorted[0] / (double) n;
    // checksum of the first four timed scans (queries 0..3): equal across impls for int8, close for fp32
    System.out.println("{\"runtime\":\"" + label + "\",\"kernel\":\"" + kernel + "\",\"impl\":\"" + impl + "\",\"dim\":" + DIM
        + ",\"n\":" + n + ",\"timed_scans\":" + done + ",\"ns_per_vector_median\":" + String.format("%.2f", median)
        + ",\"ns_per_vector_min\":" + String.format("%.2f", min) + ",\"float_species_bits\":" + FS.vectorBitSize()
        + ",\"checksum\":" + String.format("%.6e", firstCheck) + "}");
  }

  public static void main(String[] args) {
    final String label = args.length > 0 ? args[0] : "jvm";
    final int n = args.length > 1 ? Integer.parseInt(args[1]) : 100_000;
    final int warm = args.length > 2 ? Integer.parseInt(args[2]) : 15;
    final int timed = args.length > 3 ? Integer.parseInt(args[3]) : 20;
    final long budget = args.length > 4 ? Long.parseLong(args[4]) : 25_000;
    SplittableRandom rnd = new SplittableRandom(42);
    float[] fdata = new float[n * DIM];
    for (int i = 0; i < fdata.length; i++) fdata[i] = (float) (rnd.nextDouble() * 2 - 1);
    float[][] fq = new float[4][DIM];
    for (float[] q : fq) for (int i = 0; i < DIM; i++) q[i] = (float) (rnd.nextDouble() * 2 - 1);
    byte[] bdata = new byte[n * DIM];
    for (int i = 0; i < bdata.length; i++) bdata[i] = (byte) (rnd.nextInt(256) - 128);
    byte[][] bq = new byte[4][DIM];
    for (byte[] q : bq) for (int i = 0; i < DIM; i++) q[i] = (byte) (rnd.nextInt(256) - 128);

    System.out.println("{\"runtime\":\"" + label + "\",\"info\":\"species\",\"float_bits\":" + FS.vectorBitSize() + ",\"float_lanes\":" + FS.length()
        + ",\"int_bits\":" + IS.vectorBitSize() + ",\"int_lanes\":" + IS.length() + ",\"i8_vector_kernel\":" + (BS != null) + "}");
    measure(label, "f32_dot", "vector_api", n, warm, timed, budget, qi -> scanF32Vec(fdata, fq[qi], n));
    measure(label, "f32_dot", "scalar", n, warm, timed, budget, qi -> scanF32Scalar(fdata, fq[qi], n));
    if (BS != null)
      measure(label, "i8_dot", "vector_api", n, warm, timed, budget, qi -> scanI8Vec(bdata, bq[qi], n));
    measure(label, "i8_dot", "scalar", n, warm, timed, budget, qi -> scanI8Scalar(bdata, bq[qi], n));
  }
}
