// REMOVE WHEN: the exact-scan-microbench-20261106 study (README.md in the folder above) is reported or dropped.
// NativeProbe: does the Vector API run vectorised when this class is compiled to a GraalVM native image, or does it fall back to plain Java loops? Same code runs on a HotSpot JVM (the reference) and as a native image.
// Two kernels over N rows of DIM floats: scalar (plain loop) and vector (jdk.incubator.vector FloatVector, SPECIES_PREFERRED, fma, reduceLanes). Prints ns per row for each and their ratio. Evidence only, no jvector, no database.
import jdk.incubator.vector.FloatVector;
import jdk.incubator.vector.VectorOperators;
import jdk.incubator.vector.VectorSpecies;

public class NativeProbe {
  static final VectorSpecies<Float> SP = FloatVector.SPECIES_PREFERRED;

  static float scalar(float[] a, float[] b) { float d = 0; for (int i = 0; i < a.length; i++) d += a[i] * b[i]; return d; }

  static float vector(float[] a, float[] b) {
    FloatVector acc = FloatVector.zero(SP); int i = 0; int upper = SP.loopBound(a.length);
    for (; i < upper; i += SP.length()) acc = FloatVector.fromArray(SP, a, i).fma(FloatVector.fromArray(SP, b, i), acc);
    float d = acc.reduceLanes(VectorOperators.ADD); for (; i < a.length; i++) d += a[i] * b[i]; return d;
  }

  public static void main(String[] args) {
    final int n = Integer.parseInt(args[0]), dim = Integer.parseInt(args[1]), passes = Integer.parseInt(args[2]);
    float[][] rows = new float[n][dim]; float[] q = new float[dim]; java.util.Random r = new java.util.Random(42);
    for (float[] row : rows) for (int j = 0; j < dim; j++) row[j] = r.nextFloat() - 0.5f;
    for (int j = 0; j < dim; j++) q[j] = r.nextFloat() - 0.5f;
    System.out.println("INFO runtime " + System.getProperty("java.vm.name") + " " + System.getProperty("java.runtime.version") + " image_code " + System.getProperty("org.graalvm.nativeimage.imagecode"));
    System.out.println("INFO species " + SP + " lanes " + SP.length() + " bits " + SP.vectorBitSize());
    double sink = 0; double bestS = Double.MAX_VALUE, bestV = Double.MAX_VALUE;
    for (int pass = 0; pass < passes; pass++) {
      long t0 = System.nanoTime(); float s = 0; for (float[] row : rows) s += scalar(q, row); long t1 = System.nanoTime();
      float v = 0; for (float[] row : rows) v += vector(q, row); long t2 = System.nanoTime();
      sink += s + v; if (pass >= passes / 2) { bestS = Math.min(bestS, (t1 - t0) / (double) n); bestV = Math.min(bestV, (t2 - t1) / (double) n); }
    }
    System.out.println("RESULT scalar_ns_per_row_best " + bestS); System.out.println("RESULT vector_ns_per_row_best " + bestV);
    System.out.println("RESULT vector_over_scalar_time_ratio " + bestV / bestS + " (below 1 = the vector kernel is faster)"); System.out.println("INFO sink " + sink);
    System.out.println("CHECK ok");
  }
}
