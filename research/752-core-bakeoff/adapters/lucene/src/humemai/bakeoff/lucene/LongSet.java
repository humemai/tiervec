package humemai.bakeoff.lucene;

/** Open-addressing set of non-negative longs: the ids that are live, for the error codes of the interface (never used to filter a result). */
final class LongSet {
    private static final long EMPTY = -1, TOMB = -2;
    private long[] t = new long[1 << 10];
    private int size, used;

    LongSet() { java.util.Arrays.fill(t, EMPTY); }

    private static int mix(long k) { long h = k * 0x9E3779B97F4A7C15L; return (int) (h >>> 32); }

    boolean contains(long k) {
        int m = t.length - 1;
        for (int p = mix(k) & m; ; p = (p + 1) & m) {
            long v = t[p];
            if (v == k) return true;
            if (v == EMPTY) return false;
        }
    }

    boolean add(long k) {
        if (contains(k)) return false;
        if ((used + 1) * 2 > t.length) rehash();
        int m = t.length - 1;
        int p = mix(k) & m;
        while (t[p] >= 0) p = (p + 1) & m;
        if (t[p] == EMPTY) used++;
        t[p] = k;
        size++;
        return true;
    }

    boolean remove(long k) {
        int m = t.length - 1;
        for (int p = mix(k) & m; ; p = (p + 1) & m) {
            long v = t[p];
            if (v == k) { t[p] = TOMB; size--; return true; }
            if (v == EMPTY) return false;
        }
    }

    int size() { return size; }

    private void rehash() {
        long[] old = t;
        int cap = size * 4 < old.length ? old.length : old.length << 1; // mostly tombstones: same size, else double
        t = new long[cap];
        java.util.Arrays.fill(t, EMPTY);
        size = 0;
        used = 0;
        for (long v : old) if (v >= 0) add(v);
    }
}
