package ai.humem.tiervec;

/**
 * The distance computations of the calling thread, full (float32) and quantized, for the agent-memory benchmark (issue #159). Only the copy of
 * the library that scripts/instrument_distances.py makes calls {@link #full} and {@link #quantized}; in a build of the library as it is, both
 * counts stay 0.
 */
final class DistanceCount {

    private static final ThreadLocal<long[]> COUNTS = ThreadLocal.withInitial(() -> new long[2]);

    private DistanceCount() {}

    /** the same counts summed over all threads, for work that runs on a pool (issue #249: a merge with build threads) */
    private static final java.util.concurrent.atomic.LongAdder ALL_FULL = new java.util.concurrent.atomic.LongAdder(),
        ALL_QUANTIZED = new java.util.concurrent.atomic.LongAdder();

    static void full(int n) {
        COUNTS.get()[0] += n;
        ALL_FULL.add(n);
    }

    static void quantized(int n) {
        COUNTS.get()[1] += n;
        ALL_QUANTIZED.add(n);
    }

    /** full and quantized computations of all threads so far */
    static long[] allThreads() {
        return new long[] { ALL_FULL.sum(), ALL_QUANTIZED.sum() };
    }

    /** the distances of the exact scan of the tail of a tier, which are also in the counts above; only the copy of the library calls this (issue #404) */
    private static final ThreadLocal<long[]> TAIL = ThreadLocal.withInitial(() -> new long[1]);

    static void tail(long n) {
        TAIL.get()[0] += n;
    }

    static long tailSoFar() {
        return TAIL.get()[0];
    }

    static long fullSoFar() {
        return COUNTS.get()[0];
    }

    static long quantizedSoFar() {
        return COUNTS.get()[1];
    }

    static long soFar() {
        return fullSoFar() + quantizedSoFar();
    }

    /** whether the library of this run counts: one exact search of two rows is tried */
    static boolean active() {
        try (FlatIndex two = new FlatIndex(2, Metric.DOT)) {
            two.add(1, new float[] { 1, 0 });
            two.add(2, new float[] { 0, 1 });
            long before = soFar();
            two.search(new float[] { 1, 0 }, 1, null);
            return soFar() > before;
        }
    }
}
