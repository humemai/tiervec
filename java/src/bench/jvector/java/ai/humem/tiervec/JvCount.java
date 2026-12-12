package ai.humem.tiervec;

import java.util.concurrent.atomic.LongAdder;

/**
 * The distance computations of JVector in one process, summed over all threads (issue #249). Only the copy of JVector's {@code VectorUtil} that
 * scripts/instrument_jvector.py makes calls these methods; with the jar of JVector as it is, every count stays 0 and {@link #active} is false.
 *
 * <p>{@code full}: a score of two whole float vectors. {@code subElements}: the float elements of a product or distance over part of a vector (a
 * subspace, a codebook, a centroid), so that {@code subElements / dim} is that work in whole vectors. {@code codes}: a score from codes (a product
 * quantization lookup, a byte vector, a Hamming distance).
 */
public final class JvCount {
    private static final LongAdder FULL = new LongAdder(), SUB = new LongAdder(), CODES = new LongAdder();

    private JvCount() {}

    public static void full(int n) {
        FULL.add(n);
    }

    public static void sub(long elements) {
        SUB.add(elements);
    }

    public static void codes(int n) {
        CODES.add(n);
    }

    /** full, subElements and codes so far */
    public static long[] soFar() {
        return new long[] {FULL.sum(), SUB.sum(), CODES.sum()};
    }

    /** whether the VectorUtil of this class path counts: one dot product of two vectors is tried */
    static boolean active() {
        var vts = io.github.jbellis.jvector.vector.VectorizationProvider.getInstance()
                .getVectorTypeSupport();
        long before = FULL.sum();
        io.github.jbellis.jvector.vector.VectorUtil.dotProduct(
                vts.createFloatVector(new float[] {1, 0}), vts.createFloatVector(new float[] {0, 1}));
        return FULL.sum() > before;
    }
}
