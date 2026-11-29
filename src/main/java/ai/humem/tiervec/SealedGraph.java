package ai.humem.tiervec;

import java.io.IOException;
import java.nio.file.Path;
import java.util.Arrays;
import java.util.concurrent.atomic.AtomicInteger;
import java.util.concurrent.atomic.AtomicLongArray;
import java.util.function.IntPredicate;
import java.util.function.LongPredicate;

/**
 * Immutable, compact form of a graph (the settled bulk): the fp32 vectors row after row (behind {@code SealedVectors}; a heap array, or the
 * mapped section of a segment file), CSR neighbor lists (layer 0 in off0/edges0, layers above in upIdx/upOff/upEdges), optional SQ8 codes. Searches are lock-free. The only
 * mutation is a soft delete through a deletion bitset (like a deletion vector); add() is unsupported. Produced by GraphIndex.seal();
 * GraphIndex.fromSealed() re-inflates it.
 */
@Internal
public final class SealedGraph implements VecIndex {
    final int dim; final Metric metric; final GraphIndex.Params params; final int n;
    final SealedVectors vectors; final byte[] codes; final float[] qbase, qdelta, qnorm; final long[] ids; final byte[] level;
    final int[] off0, edges0, upIdx, upOff, upEdges; final int entryRow, maxLevel;
    private final int mode;
    final long[] sortedIds; final int[] sortedRows; // ids in increasing order, and the row of each (the BYID section of a segment file)
    private final AtomicLongArray dead; private final AtomicInteger live;
    private final ThreadLocal<Sc> tl = ThreadLocal.withInitial(Sc::new);

    SealedGraph(int dim, Metric metric, GraphIndex.Params params, int n, SealedVectors vectors, byte[] codes, float[] qbase, float[] qdelta, float[] qnorm,
                long[] ids, byte[] level, int[] off0, int[] edges0, int[] upIdx, int[] upOff, int[] upEdges, int entryRow, int maxLevel) {
        this(dim, metric, params, n, vectors, codes, qbase, qdelta, qnorm, ids, level, off0, edges0, upIdx, upOff, upEdges, entryRow, maxLevel, sortRows(ids, n));
    }

    /** the same graph with the id order given: {@code byId[i]} is the row of the i-th smallest id. A segment file stores it, so a load skips the sort. */
    SealedGraph(int dim, Metric metric, GraphIndex.Params params, int n, SealedVectors vectors, byte[] codes, float[] qbase, float[] qdelta, float[] qnorm,
                long[] ids, byte[] level, int[] off0, int[] edges0, int[] upIdx, int[] upOff, int[] upEdges, int entryRow, int maxLevel, int[] byId) {
        this.dim = dim; this.metric = metric; this.params = params; this.n = n; this.vectors = vectors; this.codes = codes;
        this.qbase = qbase; this.qdelta = qdelta; this.qnorm = qnorm; this.ids = ids; this.level = level;
        this.off0 = off0; this.edges0 = edges0; this.upIdx = upIdx; this.upOff = upOff; this.upEdges = upEdges;
        this.entryRow = entryRow; this.maxLevel = maxLevel;
        this.mode = metric == Metric.L2 ? GraphIndex.L2 : metric == Metric.COSINE ? GraphIndex.COS : GraphIndex.DOT;
        sortedRows = byId; sortedIds = new long[n];
        for (int i = 0; i < n; i++) sortedIds[i] = ids[byId[i]];
        dead = new AtomicLongArray((n + 63) / 64); live = new AtomicInteger(n);
    }

    private static int[] sortRows(long[] ids, int n) {
        Integer[] order = new Integer[n]; for (int i = 0; i < n; i++) order[i] = i;
        Arrays.sort(order, (a, b) -> Long.compare(ids[a], ids[b]));
        int[] rows = new int[n]; for (int i = 0; i < n; i++) rows[i] = order[i];
        return rows;
    }

    /**
     * Writes this graph as one segment file (see docs/SEGMENT-FORMAT.md): fp32 vectors, the graph, the stored id order, SQ8 codes when
     * present, a CRC32C per section. The file is new (an existing one is never overwritten) and flushed before this returns. A graph with
     * soft-deleted rows is refused: this version stores no tombstones inside a segment.
     */
    public void serialize(Path file) throws IOException { SegmentWriter.write(this, null, file); }

    /** Reads a file written by {@link #serialize}. Every section is checksummed; any damage throws {@link SegmentFormat.CorruptException}. */
    public static SealedGraph load(Path file) throws IOException { return SegmentReader.read(file, true); }

    static final class Sc {
        int[] stamp = new int[0]; int gen; final Heap cand = new Heap(), res = new Heap();
        float[] q; float sumq, qq; float entryD; int[] outN = new int[256]; float[] outD = new float[256]; int outCount; boolean exhausted;
        float[] row; // the scratch of the vectors for this thread, null when their distances need none
        void prep(int n) { if (stamp.length < n) stamp = new int[n]; if (++gen == 0) { Arrays.fill(stamp, 0); gen = 1; } }
    }

    /** number of rows including soft-deleted ones (row indexes are 0 until rowCount) */
    public int rowCount() { return n; }
    /** id of a row */
    public long idAt(int row) { return ids[row]; }
    /** true when the row was soft-deleted */
    public boolean isDeleted(int row) { return isDead(row); }
    /** copy of the stored fp32 vector of a row (unit length when the metric is COSINE, because vectors are normalized at add) */
    public float[] rawVector(int row) { return vectors.row(row); }
    /** copy a row vector into dst starting at dstOff, no allocation */
    public void copyVector(int row, float[] dst, int dstOff) { vectors.copy(row, dst, dstOff); }
    boolean isDead(int r) { return (dead.get(r >>> 6) >>> (r & 63) & 1L) != 0; }
    @Override public int dim() { return dim; }
    @Override public Metric metric() { return metric; }
    @Override public int size() { return live.get(); }
    @Override public void add(long id, float[] v) { throw new UnsupportedOperationException("sealed graph is immutable; add to a GraphIndex or a flat delta"); }

    private int rowOf(long id) { int i = Arrays.binarySearch(sortedIds, id); return i < 0 ? -1 : sortedRows[i]; }

    @Override public boolean delete(long id) {
        int r = rowOf(id); if (r < 0) return false;
        int w = r >>> 6; long bit = 1L << (r & 63);
        for (;;) {
            long cur = dead.get(w);
            if ((cur & bit) != 0) return false;
            if (dead.compareAndSet(w, cur, cur | bit)) { live.decrementAndGet(); return true; }
        }
    }

    private float distFp(Sc s, int r) {
        switch (mode) {
            case GraphIndex.L2: return vectors.l2(s.q, r, s.row);
            case GraphIndex.COS: return 1f - vectors.dot(s.q, r, s.row);
            default: return -vectors.dot(s.q, r, s.row);
        }
    }
    private float dist(Sc s, int r, boolean q8) {
        if (!q8) return distFp(s, r);
        float dv = qbase[r] * s.sumq + qdelta[r] * Kern.dotQ8(s.q, codes, r * dim, dim);
        return mode == GraphIndex.L2 ? s.qq - 2f * dv + qnorm[r] : mode == GraphIndex.COS ? 1f - dv : -dv;
    }

    @Override public Hit[] search(float[] q, int k, LongPredicate allow) { return search(q, k, allow, Math.max(k, params.efSearch())); }

    private volatile double filterScanBelow;
    /** Scan-first threshold for filtered searches, as {@link GraphIndex#filterScanBelow(double)}. Default 0 = off. */
    public void filterScanBelow(double fraction) { FilterPlan.check(fraction); filterScanBelow = fraction; }
    public double filterScanBelow() { return filterScanBelow; }

    public Hit[] search(float[] q, int k, LongPredicate allow, int ef) { return search(q, k, allow, ef, filterScanBelow); }

    /** As {@link #search(float[], int, LongPredicate, int)} with the scan-first threshold of this call. */
    public Hit[] search(float[] q, int k, LongPredicate allow, int ef, double scanBelow) {
        return search(q, k, allow, ef, scanBelow, null);
    }

    /** {@link #search(float[], int, LongPredicate, int, double)} for a caller that polls a {@link SearchContext}; {@code poll} null: no context */
    Hit[] search(float[] q, int k, LongPredicate allow, int ef, double scanBelow, Poll poll) {
        return search(q, k, allow, null, ef, scanBelow, poll);
    }

    /**
     * The same for a caller that hides rows of its own: {@code rows} says which rows may be returned (null: all of them). A search with
     * {@code rows} plans and walks like a filtered search, and the predicate of the caller, {@code allow}, is asked about the rows that
     * {@code rows} lets through only.
     */
    Hit[] search(float[] q, int k, LongPredicate allow, IntPredicate rows, int ef, double scanBelow, Poll poll) {
        FilterPlan.check(scanBelow);
        if (k <= 0 || n == 0) return new Hit[0];
        Sc s = prepare(q); ef = Math.max(ef, k);
        if (FilterPlan.smallByHint(allow, ef)) return scanExact(s, k, allow, rows, poll);
        boolean filtered = allow != null || rows != null;
        boolean q8 = codes != null && params.sq8();
        int cur = descend(s, q8, poll); float curD = s.entryD;
        s.prep(n);
        if (filtered && scanBelow > 0) {
            if (poll != null) poll.before(Math.min(FilterPlan.SAMPLE, Poll.INTERVAL)); // the predicate calls of the sample
            if (FilterPlan.scanFirst(scanBelow, n, r -> !isDead(r), r -> passes(r, allow, rows))) return scanExact(s, k, allow, rows, poll);
        }
        int budget = filtered ? Math.max(50 * ef, n / 20) : 0;
        beam(s, cur, curD, ef, allow, rows, q8, budget, poll);
        if (filtered && s.exhausted && s.outCount < ef) return scanExact(s, k, allow, rows, poll);
        return collect(s, k, q8, poll);
    }

    /** the greedy descent from the entry through the upper layers: returns the row where layer 0 starts and leaves its distance in {@code s.entryD} */
    private int descend(Sc s, boolean q8, Poll poll) {
        if (poll != null) poll.before(1);
        int cur = entryRow; float curD = dist(s, cur, q8);
        for (int l = maxLevel; l >= 1; l--) {
            for (boolean moved = true; moved; ) {
                moved = false;
                int b = upIdx[cur]; if (b < 0) break;
                for (int i = upOff[b + l - 1]; i < upOff[b + l]; i++) {
                    if (poll != null) poll.before(1);
                    int x = upEdges[i]; float d = dist(s, x, q8);
                    if (d < curD) { curD = d; cur = x; moved = true; }
                }
            }
        }
        s.entryD = curD;
        return cur;
    }

    /** keeps the distance {@code d} in a heap of the {@code limit} nearest, whose keys are the negated distances */
    private static void keepNearest(Heap h, int limit, float d, int row) {
        if (h.n < limit) { h.push(-d, row); } else if (d < -h.topKey()) { h.pop(); h.push(-d, row); }
    }

    /**
     * The layer-0 walk of this graph one candidate at a time, for a search that walks several graphs with one beam
     * ({@link TieredIndex#sharedBeam(boolean)}). The caller takes the next step in the walk whose {@link #nearest} candidate is nearest of
     * all its walks. {@code all} is shared by those walks: it holds the {@code ef} nearest rows that any of them found. A walk goes on while
     * its candidate is nearer than the farthest of {@code all}, or than the farthest of the {@code k} nearest rows of its own graph, so a
     * graph whose rows are all far from the query is still walked with a beam of {@code k}.
     */
    final class Walk {
        private final Sc s; private final IntPredicate rows; private final Heap all; private final Heap own = new Heap();
        private final int k, ef, keep, budget; private final boolean q8;
        private int visited; private boolean done, scan;

        private Walk(float[] q, int k, IntPredicate rows, int ef, Heap all, Poll poll) {
            this.k = k; this.ef = ef; this.rows = rows; this.all = all;
            s = prepare(q);
            q8 = codes != null && params.sq8();
            keep = q8 ? ef : k; // with SQ8 the best ef rows are scored again in fp32
            budget = rows == null ? 0 : Math.max(50 * ef, n / 20); // as for a filtered walk: only hidden rows can use it up here
            int entry = descend(s, q8, poll);
            s.prep(n);
            s.cand.clear(); s.res.clear();
            s.stamp[entry] = s.gen;
            s.cand.push(s.entryD, entry);
            offer(entry, s.entryD);
        }

        /** the distance below which a row is worth following: the farthest of either set, and any distance while one of them has room */
        private float bound() {
            float a = all.n < ef ? Float.POSITIVE_INFINITY : -all.topKey();
            float o = own.n < k ? Float.POSITIVE_INFINITY : -own.topKey();
            return Math.max(a, o);
        }

        private void offer(int row, float d) {
            if (isDead(row) || (rows != null && !rows.test(row))) return;
            keepNearest(all, ef, d, 0);
            keepNearest(own, k, d, row);
            keepNearest(s.res, keep, d, row);
        }

        /** the distance of the nearest candidate, or positive infinity when this walk has ended */
        float nearest() { return done || s.cand.n == 0 ? Float.POSITIVE_INFINITY : s.cand.topKey(); }

        /** removes the nearest candidate and follows its neighbors, or ends the walk; call it only while {@link #nearest} is finite */
        void step(Poll poll) {
            float cd = s.cand.topKey(); int c = s.cand.topVal(); s.cand.pop();
            if (cd > bound()) { done = true; return; }
            for (int i = off0[c], e = off0[c + 1]; i < e; i++) {
                int x = edges0[i];
                if (s.stamp[x] == s.gen) continue;
                if (poll != null) poll.before(1);
                s.stamp[x] = s.gen; visited++;
                float d = dist(s, x, q8);
                if (d < bound()) { s.cand.push(d, x); offer(x, d); }
            }
            if (budget > 0 && visited > budget && own.n < k) { scan = true; done = true; }
        }

        /** the best {@code k} rows of this graph that the walk found, or the exact ones when it used up its budget; called once */
        Hit[] hits(Poll poll) {
            if (scan) return scanExact(s, k, null, rows, poll);
            int m = s.res.n; if (s.outN.length < m) { s.outN = new int[m * 2]; s.outD = new float[m * 2]; } s.outCount = m;
            for (int i = m - 1; i >= 0; i--) { s.outD[i] = -s.res.topKey(); s.outN[i] = s.res.topVal(); s.res.pop(); }
            return collect(s, k, q8, poll);
        }
    }

    /** a new {@link Walk} of this graph for one thread, which starts no other search of this graph before it has taken the hits of this one */
    Walk walk(float[] q, int k, IntPredicate rows, int ef, Heap all, Poll poll) {
        return new Walk(q, k, rows, ef, all, poll);
    }

    /** the exact top {@code k} of the live rows that pass {@code allow} (not null), without a walk */
    Hit[] scan(float[] q, int k, LongPredicate allow, Poll poll) {
        return scan(q, k, allow, null, poll);
    }

    /** the same among the rows that {@code rows} lets through (null: all of them), see {@link #search(float[], int, LongPredicate, IntPredicate, int, double, Poll)} */
    Hit[] scan(float[] q, int k, LongPredicate allow, IntPredicate rows, Poll poll) {
        if (k <= 0 || n == 0) return new Hit[0];
        return scanExact(prepare(q), k, allow, rows, poll);
    }

    /** whether a row may be returned: the rows of the caller first, then its predicate over ids (either may be null) */
    private boolean passes(int r, LongPredicate allow, IntPredicate rows) {
        return (rows == null || rows.test(r)) && (allow == null || allow.test(ids[r]));
    }

    /** the scratch state of this thread with the query in it, normalized for COSINE */
    private Sc prepare(float[] q) {
        if (q.length != dim) throw new IllegalArgumentException("dim");
        Sc s = tl.get();
        float[] qq = q.clone();
        if (mode == GraphIndex.COS) { double nn = 0; for (float x : qq) nn += (double) x * x; if (nn > 0) { float inv = (float) (1 / Math.sqrt(nn)); for (int i = 0; i < dim; i++) qq[i] *= inv; } }
        s.q = qq; s.sumq = Kern.sum(qq, dim); s.qq = Kern.dot(qq, 0, qq, 0, dim);
        if (s.row == null) s.row = vectors.newScratch();
        return s;
    }

    private void beam(Sc s,int entryNode, float entryDist, int ef, LongPredicate allow, IntPredicate rows, boolean q8, int budget, Poll poll) {
        Heap cand = s.cand, res = s.res; cand.clear(); res.clear(); s.exhausted = false; int visited = 0;
        s.stamp[entryNode] = s.gen;
        cand.push(entryDist, entryNode);
        if (poll != null) poll.before(1);
        if (!isDead(entryNode) && passes(entryNode, allow, rows)) res.push(-entryDist, entryNode);
        while (cand.n > 0) {
            float cd = cand.topKey(); int c = cand.topVal(); cand.pop();
            if (res.n >= ef && cd > -res.topKey()) break;
            if (budget > 0 && visited > budget) { s.exhausted = true; break; }
            for (int i = off0[c], e = off0[c + 1]; i < e; i++) {
                int x = edges0[i];
                if (s.stamp[x] == s.gen) continue;
                if (poll != null) poll.before(1);
                s.stamp[x] = s.gen; visited++;
                float d = dist(s, x, q8);
                if (res.n < ef || d < -res.topKey()) {
                    cand.push(d, x);
                    if (!isDead(x) && passes(x, allow, rows)) { res.push(-d, x); if (res.n > ef) res.pop(); }
                }
            }
        }
        int m = res.n; if (s.outN.length < m) { s.outN = new int[m * 2]; s.outD = new float[m * 2]; } s.outCount = m;
        for (int i = m - 1; i >= 0; i--) { s.outD[i] = -res.topKey(); s.outN[i] = res.topVal(); res.pop(); }
    }

    private Hit[] collect(Sc s, int k, boolean q8, Poll poll) {
        int m = s.outCount;
        if (q8) for (int i = 0; i < m; i++) {
            if (poll != null) poll.before(1);
            int r = s.outN[i]; float d = distFp(s, r); int j = i;
            while (j > 0 && s.outD[j - 1] > d) { s.outD[j] = s.outD[j - 1]; s.outN[j] = s.outN[j - 1]; j--; }
            s.outD[j] = d; s.outN[j] = r;
        }
        Hit[] out = new Hit[Math.min(k, m)]; int c = 0;
        for (int i = 0; i < m && c < k; i++) {
            int r = s.outN[i]; if (isDead(r)) continue;
            out[c++] = new Hit(ids[r], mode == GraphIndex.COS ? 1f - s.outD[i] : -s.outD[i]);
        }
        return c == out.length ? out : Arrays.copyOf(out, c);
    }

    private Hit[] scanExact(Sc s, int k, LongPredicate allow, IntPredicate rows, Poll poll) {
        Heap h = s.res; h.clear();
        for (int from = 0; from < n; from += 64) { // counted by the block: a count per row costs more than a cheap predicate
            int to = Math.min(n, from + 64);
            if (poll != null) poll.before(to - from);
            for (int r = from; r < to; r++) {
                if (isDead(r) || !passes(r, allow, rows)) continue;
                float d = distFp(s, r);
                if (h.n < k) h.push(-d, r); else if (d < -h.topKey()) { h.pop(); h.push(-d, r); }
            }
        }
        int m = h.n; if (s.outN.length < m) { s.outN = new int[m * 2]; s.outD = new float[m * 2]; } s.outCount = m;
        for (int i = m - 1; i >= 0; i--) { s.outD[i] = -h.topKey(); s.outN[i] = h.topVal(); h.pop(); }
        return collect(s, k, false, poll);
    }

    @Override public long bytesHeld() {
        long b = vectors.heapBytes() + (codes != null ? codes.length + 12L * n : 0) + 8L * n + n + 4L * (off0.length + edges0.length + upIdx.length + upOff.length + upEdges.length)
                + 12L * n + 8L * ((n + 63) / 64);
        return b;
    }
}
