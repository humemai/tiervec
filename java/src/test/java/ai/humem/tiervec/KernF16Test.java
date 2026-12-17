package ai.humem.tiervec;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertTrue;

import java.util.Random;
import org.junit.jupiter.api.BeforeAll;
import org.junit.jupiter.api.Test;

/**
 * The fp16 kernels of the graph tier (issue #642): the Vector API widening, dot and sum of squares of {@link VKern} against their scalar twins in {@link Kernels}.
 * The widening is exact, so it must return the bits of {@link Float#float16ToFloat} for all 65,536 half values, whatever the length and offset. The dot and the sum of
 * squares add in a different order from their twins, so they agree within 1e-5 times the sum of the absolute terms ({@link KernDiffTest}) and bit for bit on small integers.
 */
class KernF16Test {

    @BeforeAll
    static void setUp() {
        assertTrue(Kernels.VECTOR, "the Vector API kernels must be the ones under test (is --add-modules jdk.incubator.vector set?)");
        assertTrue(VKern.F16_OK, "the fp16 kernels need 4 to 32 float lanes");
    }

    @Test
    void widenReturnsTheBitsOfFloat16ToFloatForEveryHalf() {
        short[] all = new short[65536];
        for (int i = 0; i < all.length; i++) all[i] = (short) i;
        float[] out = new float[all.length];
        VKern.widenF16(all, 0, out, all.length);
        for (int i = 0; i < all.length; i++) assertEquals(
            Float.floatToRawIntBits(Float.float16ToFloat((short) i)),
            Float.floatToRawIntBits(out[i]),
            "half 0x" + Integer.toHexString(i)
        );
    }

    @Test
    void widenAtEveryLengthAndOffsetLeavesTheRestAlone() {
        Random r = new Random(5);
        for (int n : KernDiffTest.dims()) {
            short[] h = new short[7 + n + 3];
            for (int i = 0; i < h.length; i++) h[i] = (short) r.nextInt(65536);
            float[] v = new float[n + 2],
                s = new float[n + 2];
            v[n] = s[n] = 123f;
            v[n + 1] = s[n + 1] = -5f;
            VKern.widenF16(h, 7, v, n);
            Kernels.widenF16Scalar(h, 7, s, n);
            for (int i = 0; i < n + 2; i++) assertEquals(Float.floatToRawIntBits(s[i]), Float.floatToRawIntBits(v[i]), "n=" + n + " i=" + i);
            float[] k = new float[n];
            Kern.widenF16(h, 7, k, n);
            for (int i = 0; i < n; i++) assertEquals(Float.floatToRawIntBits(s[i]), Float.floatToRawIntBits(k[i]), "Kern, n=" + n + " i=" + i);
        }
    }

    @Test
    void integerDataAgreesBitForBit() {
        Random r = new Random(6);
        for (int n : KernDiffTest.dims()) {
            short[] h = new short[7 + n + 2];
            for (int i = 0; i < h.length; i++) h[i] = Float.floatToFloat16(r.nextInt(9) - 4);
            float[] q = new float[n];
            double dot = 0,
                sq = 0;
            for (int i = 0; i < n; i++) {
                q[i] = r.nextInt(9) - 4;
                float x = Float.float16ToFloat(h[7 + i]);
                dot += (double) q[i] * x;
                sq += (double) x * x;
            }
            String m = " n=" + n;
            assertEquals((float) dot, VKern.dotF16(q, h, 7, n), 0f, "vector dot" + m);
            assertEquals((float) dot, Kernels.dotF16Scalar(q, h, 7, n), 0f, "scalar dot" + m);
            assertEquals((float) sq, VKern.sqF16(h, 7, n), 0f, "vector sq" + m);
            assertEquals((float) sq, Kernels.sqF16Scalar(h, 7, n), 0f, "scalar sq" + m);
        }
    }

    @Test
    void randomDataAgreesWithinTolerance() {
        Random r = new Random(7);
        for (int n : KernDiffTest.dims()) {
            for (int rep = 0; rep < 20; rep++) {
                short[] h = new short[5 + n];
                for (int i = 0; i < h.length; i++) h[i] = Float.floatToFloat16(r.nextFloat() * 2f - 1f);
                float[] q = KernDiffTest.rnd(r, n);
                double dot = 0,
                    dotAbs = 0,
                    sq = 0;
                for (int i = 0; i < n; i++) {
                    double x = Float.float16ToFloat(h[5 + i]);
                    dot += q[i] * x;
                    dotAbs += Math.abs(q[i] * x);
                    sq += x * x;
                }
                String m = " n=" + n;
                KernDiffTest.within(VKern.dotF16(q, h, 5, n), dot, dotAbs, "dot, vector against exact" + m);
                KernDiffTest.within(Kernels.dotF16Scalar(q, h, 5, n), dot, dotAbs, "dot, scalar against exact" + m);
                KernDiffTest.within(VKern.sqF16(h, 5, n), sq, sq, "sq, vector against exact" + m);
                KernDiffTest.within(Kernels.sqF16Scalar(h, 5, n), sq, sq, "sq, scalar against exact" + m);
                assertEquals(Float.floatToIntBits(VKern.dotF16(q, h, 5, n)), Float.floatToIntBits(Kern.dotF16(q, h, 5, n)), "Kern.dotF16" + m);
            }
        }
    }
}
