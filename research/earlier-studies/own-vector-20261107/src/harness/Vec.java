package com.humemai.vec.harness;

import com.humemai.vec.Metric;
import jdk.incubator.vector.FloatVector;
import jdk.incubator.vector.VectorOperators;
import jdk.incubator.vector.VectorSpecies;

/** Harness-own distance kernels (Java Vector API), used by ground truth, the brute-force reference and the jvector adapter's final re-score. Independent of src/flat. */
public final class Vec {
    private static final VectorSpecies<Float> S = FloatVector.SPECIES_PREFERRED;
    private Vec() {}

    public static float dot(float[] a, float[] b) {
        final int n = a.length, bound = S.loopBound(n);
        FloatVector acc = FloatVector.zero(S);
        int i = 0;
        for (; i < bound; i += S.length()) acc = FloatVector.fromArray(S, a, i).fma(FloatVector.fromArray(S, b, i), acc);
        float s = acc.reduceLanes(VectorOperators.ADD);
        for (; i < n; i++) s += a[i] * b[i];
        return s;
    }

    public static float l2sq(float[] a, float[] b) {
        final int n = a.length, bound = S.loopBound(n);
        FloatVector acc = FloatVector.zero(S);
        int i = 0;
        for (; i < bound; i += S.length()) {
            final FloatVector d = FloatVector.fromArray(S, a, i).sub(FloatVector.fromArray(S, b, i));
            acc = d.fma(d, acc);
        }
        float s = acc.reduceLanes(VectorOperators.ADD);
        for (; i < n; i++) { final float d = a[i] - b[i]; s += d * d; }
        return s;
    }

    public static float norm(float[] a) { return (float) Math.sqrt(dot(a, a)); }

    /** Score, higher is better for every metric (the VecIndex contract): cosine and dot as is, L2 as the negative squared distance. */
    public static float score(Metric m, float[] a, float[] b) {
        switch (m) {
            case DOT: return dot(a, b);
            case L2: return -l2sq(a, b);
            default: {
                final float na = norm(a), nb = norm(b);
                return (na == 0f || nb == 0f) ? 0f : dot(a, b) / (na * nb);
            }
        }
    }

    public static float[] normalized(float[] a) {
        final float n = norm(a);
        final float[] r = a.clone();
        if (n > 0f) for (int i = 0; i < r.length; i++) r[i] /= n;
        return r;
    }
}
