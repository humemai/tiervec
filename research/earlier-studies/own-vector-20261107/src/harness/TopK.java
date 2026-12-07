package com.humemai.vec.harness;

import com.humemai.vec.Hit;

/** Bounded min-heap of (score, id): keeps the k best (highest score; ties keep the LOWER id). Not thread-safe. */
public final class TopK {
    private final int k;
    private final float[] sc;
    private final long[] id;
    private int n;

    public TopK(int k) { this.k = k; this.sc = new float[k]; this.id = new long[k]; }

    /** true when a is worse than b: lower score, or equal score and higher id */
    private boolean worse(int a, int b) { return sc[a] < sc[b] || (sc[a] == sc[b] && id[a] > id[b]); }

    public float threshold() { return n < k ? Float.NEGATIVE_INFINITY : sc[0]; }

    public void offer(long i, float s) {
        if (n < k) { sc[n] = s; id[n] = i; up(n++); return; }
        if (s < sc[0] || (s == sc[0] && i >= id[0])) return;
        sc[0] = s; id[0] = i; down(0);
    }

    private void swap(int a, int b) { final float t = sc[a]; sc[a] = sc[b]; sc[b] = t; final long u = id[a]; id[a] = id[b]; id[b] = u; }
    private void up(int c) { while (c > 0) { final int p = (c - 1) >>> 1; if (worse(c, p)) { swap(c, p); c = p; } else break; } }
    private void down(int p) {
        for (;;) {
            final int l = 2 * p + 1, r = l + 1; int w = p;
            if (l < n && worse(l, w)) w = l;
            if (r < n && worse(r, w)) w = r;
            if (w == p) return;
            swap(p, w); p = w;
        }
    }

    /** best first */
    public Hit[] drain() {
        final Hit[] out = new Hit[n];
        for (int j = n - 1; j >= 0; j--) { out[j] = new Hit(id[0], sc[0]); n--; if (n > 0) { sc[0] = sc[n]; id[0] = id[n]; down(0); } }
        return out;
    }
}
