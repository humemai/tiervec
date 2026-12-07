package com.humemai.vec;

import jdk.incubator.vector.FloatVector;
import jdk.incubator.vector.VectorOperators;

/**
 * Distance kernels of the ladder (rungs L1, L2). Two implementations with the same contract:
 *  - Vec: Vector API (single pair through the graph tier's Kern, the batch form here with four vectors per pass).
 *  - Scalar: the mandatory scalar twin, plain loops with four independent accumulators (what a GraalVM native image runs; no Vector API there).
 * The batch form computes out[j] for the vector rows[j], j below cnt; the query chunk is loaded once for four vectors.
 * dot and l2 return the raw dot product and the squared L2 distance; the caller turns them into a distance (off + sign * raw).
 * Row offsets are row * dim in int arithmetic: fine below 2^31 floats (100k rows at 1536 dims is 154M).
 */
abstract class LadK {
    abstract float dot(float[] q, float[] v, int vo, int n);
    abstract float l2(float[] q, float[] v, int vo, int n);
    abstract void batchDot(float[] q, float[] v, int[] rows, int cnt, int dim, float[] out);
    abstract void batchL2(float[] q, float[] v, int[] rows, int cnt, int dim, float[] out);
    abstract String name();

    static LadK of(boolean scalar) { return scalar ? new Scalar() : new Vec(); }

    static final class Vec extends LadK {
        @Override String name() { return "vec" + Kern.L; }
        @Override float dot(float[] q, float[] v, int vo, int n) { return Kern.dot(q, 0, v, vo, n); }
        @Override float l2(float[] q, float[] v, int vo, int n) { return Kern.l2(q, 0, v, vo, n); }

        @Override void batchDot(float[] q, float[] v, int[] rows, int cnt, int dim, float[] out) {
            final int L = Kern.L;
            int j = 0;
            for (; j + 4 <= cnt; j += 4) {
                final int o0 = rows[j] * dim, o1 = rows[j + 1] * dim, o2 = rows[j + 2] * dim, o3 = rows[j + 3] * dim;
                FloatVector s0 = FloatVector.zero(Kern.F), s1 = FloatVector.zero(Kern.F), s2 = FloatVector.zero(Kern.F), s3 = FloatVector.zero(Kern.F);
                int i = 0;
                for (; i + L <= dim; i += L) {
                    final FloatVector qv = FloatVector.fromArray(Kern.F, q, i);
                    s0 = qv.fma(FloatVector.fromArray(Kern.F, v, o0 + i), s0);
                    s1 = qv.fma(FloatVector.fromArray(Kern.F, v, o1 + i), s1);
                    s2 = qv.fma(FloatVector.fromArray(Kern.F, v, o2 + i), s2);
                    s3 = qv.fma(FloatVector.fromArray(Kern.F, v, o3 + i), s3);
                }
                float r0 = s0.reduceLanes(VectorOperators.ADD), r1 = s1.reduceLanes(VectorOperators.ADD);
                float r2 = s2.reduceLanes(VectorOperators.ADD), r3 = s3.reduceLanes(VectorOperators.ADD);
                for (; i < dim; i++) {
                    final float qi = q[i];
                    r0 += qi * v[o0 + i]; r1 += qi * v[o1 + i]; r2 += qi * v[o2 + i]; r3 += qi * v[o3 + i];
                }
                out[j] = r0; out[j + 1] = r1; out[j + 2] = r2; out[j + 3] = r3;
            }
            for (; j < cnt; j++) out[j] = Kern.dot(q, 0, v, rows[j] * dim, dim);
        }

        @Override void batchL2(float[] q, float[] v, int[] rows, int cnt, int dim, float[] out) {
            final int L = Kern.L;
            int j = 0;
            for (; j + 4 <= cnt; j += 4) {
                final int o0 = rows[j] * dim, o1 = rows[j + 1] * dim, o2 = rows[j + 2] * dim, o3 = rows[j + 3] * dim;
                FloatVector s0 = FloatVector.zero(Kern.F), s1 = FloatVector.zero(Kern.F), s2 = FloatVector.zero(Kern.F), s3 = FloatVector.zero(Kern.F);
                int i = 0;
                for (; i + L <= dim; i += L) {
                    final FloatVector qv = FloatVector.fromArray(Kern.F, q, i);
                    final FloatVector d0 = qv.sub(FloatVector.fromArray(Kern.F, v, o0 + i));
                    final FloatVector d1 = qv.sub(FloatVector.fromArray(Kern.F, v, o1 + i));
                    final FloatVector d2 = qv.sub(FloatVector.fromArray(Kern.F, v, o2 + i));
                    final FloatVector d3 = qv.sub(FloatVector.fromArray(Kern.F, v, o3 + i));
                    s0 = d0.fma(d0, s0); s1 = d1.fma(d1, s1); s2 = d2.fma(d2, s2); s3 = d3.fma(d3, s3);
                }
                float r0 = s0.reduceLanes(VectorOperators.ADD), r1 = s1.reduceLanes(VectorOperators.ADD);
                float r2 = s2.reduceLanes(VectorOperators.ADD), r3 = s3.reduceLanes(VectorOperators.ADD);
                for (; i < dim; i++) {
                    final float qi = q[i];
                    final float e0 = qi - v[o0 + i], e1 = qi - v[o1 + i], e2 = qi - v[o2 + i], e3 = qi - v[o3 + i];
                    r0 += e0 * e0; r1 += e1 * e1; r2 += e2 * e2; r3 += e3 * e3;
                }
                out[j] = r0; out[j + 1] = r1; out[j + 2] = r2; out[j + 3] = r3;
            }
            for (; j < cnt; j++) out[j] = Kern.l2(q, 0, v, rows[j] * dim, dim);
        }
    }

    static final class Scalar extends LadK {
        @Override String name() { return "scalar"; }

        @Override float dot(float[] q, float[] v, int vo, int n) {
            float s0 = 0f, s1 = 0f, s2 = 0f, s3 = 0f;
            int i = 0;
            for (; i + 4 <= n; i += 4) {
                s0 += q[i] * v[vo + i]; s1 += q[i + 1] * v[vo + i + 1]; s2 += q[i + 2] * v[vo + i + 2]; s3 += q[i + 3] * v[vo + i + 3];
            }
            float s = (s0 + s1) + (s2 + s3);
            for (; i < n; i++) s += q[i] * v[vo + i];
            return s;
        }

        @Override float l2(float[] q, float[] v, int vo, int n) {
            float s0 = 0f, s1 = 0f, s2 = 0f, s3 = 0f;
            int i = 0;
            for (; i + 4 <= n; i += 4) {
                final float d0 = q[i] - v[vo + i], d1 = q[i + 1] - v[vo + i + 1], d2 = q[i + 2] - v[vo + i + 2], d3 = q[i + 3] - v[vo + i + 3];
                s0 += d0 * d0; s1 += d1 * d1; s2 += d2 * d2; s3 += d3 * d3;
            }
            float s = (s0 + s1) + (s2 + s3);
            for (; i < n; i++) { final float d = q[i] - v[vo + i]; s += d * d; }
            return s;
        }

        @Override void batchDot(float[] q, float[] v, int[] rows, int cnt, int dim, float[] out) {
            int j = 0;
            for (; j + 4 <= cnt; j += 4) {
                final int o0 = rows[j] * dim, o1 = rows[j + 1] * dim, o2 = rows[j + 2] * dim, o3 = rows[j + 3] * dim;
                float s0 = 0f, s1 = 0f, s2 = 0f, s3 = 0f;
                for (int i = 0; i < dim; i++) {
                    final float qi = q[i];
                    s0 += qi * v[o0 + i]; s1 += qi * v[o1 + i]; s2 += qi * v[o2 + i]; s3 += qi * v[o3 + i];
                }
                out[j] = s0; out[j + 1] = s1; out[j + 2] = s2; out[j + 3] = s3;
            }
            for (; j < cnt; j++) out[j] = dot(q, v, rows[j] * dim, dim);
        }

        @Override void batchL2(float[] q, float[] v, int[] rows, int cnt, int dim, float[] out) {
            int j = 0;
            for (; j + 4 <= cnt; j += 4) {
                final int o0 = rows[j] * dim, o1 = rows[j + 1] * dim, o2 = rows[j + 2] * dim, o3 = rows[j + 3] * dim;
                float s0 = 0f, s1 = 0f, s2 = 0f, s3 = 0f;
                for (int i = 0; i < dim; i++) {
                    final float qi = q[i];
                    final float e0 = qi - v[o0 + i], e1 = qi - v[o1 + i], e2 = qi - v[o2 + i], e3 = qi - v[o3 + i];
                    s0 += e0 * e0; s1 += e1 * e1; s2 += e2 * e2; s3 += e3 * e3;
                }
                out[j] = s0; out[j + 1] = s1; out[j + 2] = s2; out[j + 3] = s3;
            }
            for (; j < cnt; j++) out[j] = l2(q, v, rows[j] * dim, dim);
        }
    }
}
