package ai.humem.tiervec;

import jdk.incubator.vector.ByteVector;
import jdk.incubator.vector.FloatVector;
import jdk.incubator.vector.IntVector;
import jdk.incubator.vector.ShortVector;
import jdk.incubator.vector.VectorMask;
import jdk.incubator.vector.VectorOperators;
import jdk.incubator.vector.VectorShape;
import jdk.incubator.vector.VectorShuffle;
import jdk.incubator.vector.VectorSpecies;

/**
 * The Vector API version of the graph kernels. Only {@link Kern} calls this class, and only when {@link Kernels#VECTOR} is true, so a
 * scalar-only run (native image, no jdk.incubator.vector module, -Dai.humem.tiervec.scalar=true) never loads it. No method that another class calls has
 * a Vector API type in its signature: those use plain arrays, so a caller does not link against the incubator module.
 * Plain float arrays with offsets; two accumulators; scalar tail. The lanes are summed in a FIXED order, the one of {@link VKernels#hsum}: {@code reduceLanes(ADD)}
 * leaves the order unspecified and the interpreter, C1 and C2 differ (on aarch64 the same score came out one ulp apart before and after compilation, so a search
 * of a graph and the same search of the same graph read back from a segment file could differ in the last bit of a score). {@code VKern} and {@code VKernels} are
 * the only JVM holders of the fp32 kernels and they share one species, so they share one order. {@code VKern} computes it with {@link #laneSum}.
 * dotQ8: dot of a float query with SIGNED int8 codes (the codes are converted to float lanes).
 */
final class VKern {

    private VKern() {}

    static final VectorSpecies<Float> F = FloatVector.SPECIES_PREFERRED;
    static final int L = F.length();
    /** a bytes species with the same lane count as F needs at least 64 bits, i.e. L >= 8; below that dotQ8 is not available here and Kern uses the scalar twin */
    static final boolean Q8_OK = L >= 8;
    static final VectorSpecies<Byte> BS = Q8_OK ? VectorSpecies.of(byte.class, VectorShape.forBitSize(L * 8)) : ByteVector.SPECIES_64;

    /** rearranged with this shuffle, lane j holds lane j + 8 for j below 8; used only when L is 16 */
    private static final VectorShuffle<Float> DOWN8 = VectorShuffle.fromOp(F, j -> (j + 8) % L);
    /** rearranged with this shuffle, lane j holds lane j + 4 for j below 4; used only when L is 8 or 16 */
    private static final VectorShuffle<Float> DOWN4 = VectorShuffle.fromOp(F, j -> (j + 4) % L);

    /**
     * The sum of the lanes of v in the order of {@link VKernels#hsum}, so with the same result bits, in a form meant to cost less (issue #169). The upper half is
     * added to the lower half with a constant shuffle until four lanes matter, and those four are read one by one: (l0 + l2) + (l1 + l3). {@code hsum} takes
     * every step with {@code slice} on the whole vector. Fewer than 4 or more than 16 lanes go through {@code hsum}.
     */
    private static float laneSum(FloatVector v) {
        if (L < 4 || L > 16) return VKernels.hsum(v);
        if (L == 16) v = v.add(v.rearrange(DOWN8));
        if (L >= 8) v = v.add(v.rearrange(DOWN4));
        return v.lane(0) + v.lane(2) + (v.lane(1) + v.lane(3));
    }

    static float dot(float[] a, int ao, float[] b, int bo, int n) {
        FloatVector s0 = FloatVector.zero(F),
            s1 = FloatVector.zero(F);
        int i = 0;
        for (; i + 2 * L <= n; i += 2 * L) {
            s0 = FloatVector.fromArray(F, a, ao + i).fma(FloatVector.fromArray(F, b, bo + i), s0);
            s1 = FloatVector.fromArray(F, a, ao + i + L).fma(FloatVector.fromArray(F, b, bo + i + L), s1);
        }
        for (; i + L <= n; i += L) s0 = FloatVector.fromArray(F, a, ao + i).fma(FloatVector.fromArray(F, b, bo + i), s0);
        float s = laneSum(s0.add(s1));
        for (; i < n; i++) s += a[ao + i] * b[bo + i];
        return s;
    }

    /** squared L2 distance */
    static float l2(float[] a, int ao, float[] b, int bo, int n) {
        FloatVector s0 = FloatVector.zero(F),
            s1 = FloatVector.zero(F);
        int i = 0;
        for (; i + 2 * L <= n; i += 2 * L) {
            FloatVector d0 = FloatVector.fromArray(F, a, ao + i).sub(FloatVector.fromArray(F, b, bo + i));
            FloatVector d1 = FloatVector.fromArray(F, a, ao + i + L).sub(FloatVector.fromArray(F, b, bo + i + L));
            s0 = d0.fma(d0, s0);
            s1 = d1.fma(d1, s1);
        }
        for (; i + L <= n; i += L) {
            FloatVector d0 = FloatVector.fromArray(F, a, ao + i).sub(FloatVector.fromArray(F, b, bo + i));
            s0 = d0.fma(d0, s0);
        }
        float s = laneSum(s0.add(s1));
        for (; i < n; i++) {
            float d = a[ao + i] - b[bo + i];
            s += d * d;
        }
        return s;
    }

    /** sum over i of q[i] * codes[co + i] (codes are signed bytes); only when Q8_OK */
    static float dotQ8(float[] q, byte[] codes, int co, int n) {
        FloatVector s0 = FloatVector.zero(F);
        int i = 0;
        for (; i + L <= n; i += L) {
            FloatVector c = (FloatVector) ByteVector.fromArray(BS, codes, co + i).convertShape(VectorOperators.B2F, F, 0);
            s0 = FloatVector.fromArray(F, q, i).fma(c, s0);
        }
        float s = laneSum(s0);
        for (; i < n; i++) s += q[i] * codes[co + i];
        return s;
    }

    /** the fp16 kernels need a 16-bit lane species of the same lane count as F: 64 to 512 bits, so 4, 8, 16, or 32 float lanes */
    static final boolean F16_OK = L >= 4 && L <= 32;
    private static final VectorSpecies<Short> HS = F16_OK ? VectorSpecies.of(short.class, VectorShape.forBitSize(L * 16)) : ShortVector.SPECIES_64;
    private static final VectorSpecies<Integer> IS = VectorSpecies.of(int.class, F.vectorShape());

    /**
     * L fp16 values (IEEE binary16 bits) at {@code h[ho + i]} as float lanes, bit for bit what {@link Float#float16ToFloat} returns: the conversion is exact.
     * Normal numbers and infinities and NaNs are moved by shifting the exponent and the fraction (an infinity or a NaN needs 224 added to the exponent field, to reach 255, and a NaN gets its quiet bit, as in the JDK); a zero or
     * a subnormal is the integer em times 2^-24, which float arithmetic computes exactly.
     */
    private static FloatVector widen(short[] h, int i) {
        IntVector x = (IntVector) ShortVector.fromArray(HS, h, i).convertShape(VectorOperators.S2I, IS, 0);
        IntVector sign = x.and(0x8000).lanewise(VectorOperators.LSHL, 16);
        IntVector em = x.and(0x7FFF);
        IntVector shifted = em.lanewise(VectorOperators.LSHL, 13).add(112 << 23);
        IntVector special = em.lanewise(VectorOperators.LSHL, 13).add(224 << 23);
        special = special.blend(special.or(0x400000), em.compare(VectorOperators.GT, 0x7C00));
        IntVector big = shifted.blend(special, em.compare(VectorOperators.GE, 0x7C00));
        FloatVector small = ((FloatVector) em.convert(VectorOperators.I2F, 0)).mul(0x1p-24f);
        VectorMask<Integer> sub = em.compare(VectorOperators.LT, 0x0400);
        IntVector bits = big.blend(small.reinterpretAsInts(), sub);
        return bits.or(sign).reinterpretAsFloats();
    }

    /** dst[i] = float16ToFloat(h[ho + i]) for i below n; the same bits as the scalar twin */
    static void widenF16(short[] h, int ho, float[] dst, int n) {
        int i = 0;
        for (; i + L <= n; i += L) widen(h, ho + i).intoArray(dst, i);
        for (; i < n; i++) dst[i] = Float.float16ToFloat(h[ho + i]);
    }

    /** sum over i of q[i] * float16ToFloat(h[ho + i]), lanes summed in the fixed order of {@link #laneSum}; only when F16_OK */
    static float dotF16(float[] q, short[] h, int ho, int n) {
        FloatVector s0 = FloatVector.zero(F);
        int i = 0;
        for (; i + L <= n; i += L) s0 = FloatVector.fromArray(F, q, i).fma(widen(h, ho + i), s0);
        float s = laneSum(s0);
        for (; i < n; i++) s += q[i] * Float.float16ToFloat(h[ho + i]);
        return s;
    }

    /** sum over i of float16ToFloat(h[ho + i]) squared; only when F16_OK */
    static float sqF16(short[] h, int ho, int n) {
        FloatVector s0 = FloatVector.zero(F);
        int i = 0;
        for (; i + L <= n; i += L) {
            FloatVector x = widen(h, ho + i);
            s0 = x.fma(x, s0);
        }
        float s = laneSum(s0);
        for (; i < n; i++) {
            float x = Float.float16ToFloat(h[ho + i]);
            s += x * x;
        }
        return s;
    }
}
