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
    final int dim;
    final Metric metric;
    final GraphIndex.Params params;
    final int n;
    final SealedVectors vectors;
    final byte[] codes;
    final float[] qbase, qdelta, qnorm;
    final long[] ids;
    final byte[] level;
    final int[] off0, edges0, upIdx, upOff, upEdges;
    final int entryRow, maxLevel;
    private final int mode;
    final long[] sortedIds;
    final int[] sortedRows; // ids in increasing order, and the row of each (the BYID section of a segment file)
    private final AtomicLongArray dead;
    private final AtomicInteger live;
    private final ThreadLocal<Sc> tl = ThreadLocal.withInitial(Sc::new);

    SealedGraph(
            int dim,
            Metric metric,
            GraphIndex.Params params,
            int n,
            SealedVectors vectors,
            byte[] codes,
            float[] qbase,
            float[] qdelta,
            float[] qnorm,
            long[] ids,
            byte[] level,
            int[] off0,
            int[] edges0,
            int[] upIdx,
            int[] upOff,
            int[] upEdges,
            int entryRow,
            int maxLevel) {
        this(
                dim,
                metric,
                params,
                n,
                vectors,
                codes,
                qbase,
                qdelta,
                qnorm,
                ids,
                level,
                off0,
                edges0,
                upIdx,
                upOff,
                upEdges,
                entryRow,
                maxLevel,
                sortRows(ids, n));
    }

    /** the same graph with the id order given: {@code byId[i]} is the row of the i-th smallest id. A segment file stores it, so a load skips the sort. */
    SealedGraph(
            int dim,
            Metric metric,
            GraphIndex.Params params,
            int n,
            SealedVectors vectors,
            byte[] codes,
            float[] qbase,
            float[] qdelta,
            float[] qnorm,
            long[] ids,
            byte[] level,
            int[] off0,
            int[] edges0,
            int[] upIdx,
            int[] upOff,
            int[] upEdges,
            int entryRow,
            int maxLevel,
            int[] byId) {
        this.dim = dim;
        this.metric = metric;
        this.params = params;
        this.n = n;
        this.vectors = vectors;
        this.codes = codes;
        this.qbase = qbase;
        this.qdelta = qdelta;
        this.qnorm = qnorm;
        this.ids = ids;
        this.level = level;
        this.off0 = off0;
        this.edges0 = edges0;
        this.upIdx = upIdx;
        this.upOff = upOff;
        this.upEdges = upEdges;
        this.entryRow = entryRow;
        this.maxLevel = maxLevel;
        this.mode = metric == Metric.L2 ? GraphIndex.L2 : metric == Metric.COSINE ? GraphIndex.COS : GraphIndex.DOT;
        sortedRows = byId;
        sortedIds = new long[n];
        for (int i = 0; i < n; i++) sortedIds[i] = ids[byId[i]];
        dead = new AtomicLongArray((n + 63) / 64);
        live = new AtomicInteger(n);
    }

    /** the same graph over other storage of the same vectors, with no row deleted: a built segment whose vectors are mapped from its file */
    SealedGraph withVectors(SealedVectors other) {
        return new SealedGraph(
                dim,
                metric,
                params,
                n,
                other,
                codes,
                qbase,
                qdelta,
                qnorm,
                ids,
                level,
                off0,
                edges0,
                upIdx,
                upOff,
                upEdges,
                entryRow,
                maxLevel,
                sortedRows);
    }

    /**
     * The same graph in another layout, with no row deleted: over {@code other}, which holds the same vectors, with SQ8 codes when
     * {@code sq8} (those that it has, or new ones from the vectors) and without them otherwise. No list of the graph changes.
     */
    SealedGraph as(SealedVectors other, boolean sq8) {
        byte[] c = sq8 ? codes : null;
        float[] base = sq8 ? qbase : null, delta = sq8 ? qdelta : null, norm = sq8 ? qnorm : null;
        if (sq8 && c == null) {
            c = new byte[n * dim];
            base = new float[n];
            delta = new float[n];
            norm = new float[n];
            float[] row = new float[dim];
            for (int r = 0; r < n; r++) {
                other.copy(r, row, 0);
                GraphIndex.quantize(row, 0, dim, c, r * dim, base, delta, norm, r);
            }
        }
        return new SealedGraph(
                dim,
                metric,
                params.withSq8(sq8),
                n,
                other,
                c,
                base,
                delta,
                norm,
                ids,
                level,
                off0,
                edges0,
                upIdx,
                upOff,
                upEdges,
                entryRow,
                maxLevel,
                sortedRows);
    }

    /** the vectors in new heap arrays ({@link SealedVectors.OnHeap}), row after row */
    SealedVectors heapCopy() {
        SealedVectors.OnHeap v = SealedVectors.OnHeap.allocate(n, dim);
        float[] row = new float[dim];
        for (int r = 0; r < n; r++) {
            vectors.copy(r, row, 0);
            v.set(r, row, 0);
        }
        return v;
    }

    private static int[] sortRows(long[] ids, int n) {
        Integer[] order = new Integer[n];
        for (int i = 0; i < n; i++) order[i] = i;
        Arrays.sort(order, (a, b) -> Long.compare(ids[a], ids[b]));
        int[] rows = new int[n];
        for (int i = 0; i < n; i++) rows[i] = order[i];
        return rows;
    }

    /**
     * Writes this graph as one segment file (see docs/SEGMENT-FORMAT.md): fp32 vectors, the graph, the stored id order, SQ8 codes when
     * present, a CRC32C per section. The file is new (an existing one is never overwritten) and flushed before this returns. A graph with
     * soft-deleted rows is refused: this version stores no tombstones inside a segment.
     */
    public void serialize(Path file) throws IOException {
        SegmentWriter.write(this, null, file);
    }

    /** Reads a file written by {@link #serialize}. Every section is checksummed; any damage throws {@link SegmentFormat.CorruptException}. */
    public static SealedGraph load(Path file) throws IOException {
        return SegmentReader.read(file, true);
    }

    static final class Sc {
        int[] stamp = new int[0];
        int gen;
        final Heap cand = new Heap(), res = new Heap();
        float[] q;
        float sumq, qq;
        int[] outN = new int[256];
        float[] outD = new float[256];
        int outCount;
        boolean exhausted;
        int seen; // the rows that the last walk looked at, the one that it started from included
        long fp32; // the rows whose fp32 vector the calls since the last prepare read (issue #329): one count per
        // distance in fp32
        float[] row; // the scratch of the vectors for this thread, null when their distances need none

        void prep(int n) {
            if (stamp.length < n) stamp = new int[n];
            if (++gen == 0) {
                Arrays.fill(stamp, 0);
                gen = 1;
            }
        }
    }

    /** the rows whose fp32 vector the last search, scan, or rescore of the calling thread on this graph read (issue #329, #326) */
    long lastFp32Rows() {
        return tl.get().fp32;
    }

    /** true when a walk of this graph runs on SQ8 codes and ranks its answers in fp32 afterwards */
    boolean walksOnCodes() {
        return codes != null && params.sq8();
    }

    /**
     * What a search of this graph found, for a caller that rescores across graphs (issue #326). Either {@code exact} is set (the answer is in
     * fp32 already: a scan, or a graph without codes) or {@code rows} holds the rows that the walk on codes found, best first by {@code d},
     * the distance on the codes (lower is better, the scale of {@link #dist} of the metric), with no row rescored.
     */
    static final class Found {
        final SealedGraph g;
        final Hit[] exact;
        final int[] rows;
        final float[] d;
        /** true: the plan chose the exact scan and has not run it (see {@link #searchFoundLater}); nothing else of the object is set */
        final boolean scanPending;

        Found(SealedGraph g, Hit[] exact, int[] rows, float[] d) {
            this(g, exact, rows, d, false);
        }

        private Found(SealedGraph g, Hit[] exact, int[] rows, float[] d, boolean scanPending) {
            this.g = g;
            this.exact = exact;
            this.rows = rows;
            this.d = d;
            this.scanPending = scanPending;
        }
        /** the exact scan of {@code g} is still to run */
        static Found pending(SealedGraph g) {
            return new Found(g, null, null, null, true);
        }
    }

    /**
     * The plan of {@link #searchFound} (or of {@link #search} when {@code deferRescore} is false) without its exact scan (issue #321, option A): a
     * search that would end in {@code scanExact} returns {@link Found#pending} at that point, with the walk that came before it done. The caller then runs
     * {@link #scanFound} (deferRescore) or {@link #scan} on any thread, which gives the answer that the scan inside the search would have given. A search
     * that does not end in a scan answers as {@code searchFound} or {@code search} does, in {@code exact} or in {@code rows}.
     */
    Found searchFoundLater(
            float[] q, int k, LongPredicate allow, IntPredicate rows, int ef, double scanBelow, boolean deferRescore) {
        Found[] out = new Found[1];
        boolean[] later = new boolean[1];
        Hit[] hits = searchImpl(q, k, allow, rows, ef, scanBelow, null, deferRescore ? out : null, later);
        if (later[0]) return Found.pending(this);
        return out[0] != null ? out[0] : new Found(this, hits, null, null);
    }

    /**
     * {@link #search(float[], int, LongPredicate, IntPredicate, int, double, Poll)} without the last step of a walk on codes: its candidates are
     * returned by their code distance and nothing is read in fp32 for them. Anything else (a graph without codes, a scan, a walk that ends in a
     * scan) answers as {@code search} does.
     */
    Found searchFound(float[] q, int k, LongPredicate allow, IntPredicate rows, int ef, double scanBelow, Poll poll) {
        Found[] out = new Found[1];
        Hit[] hits = searchImpl(q, k, allow, rows, ef, scanBelow, poll, out, null);
        return out[0] != null ? out[0] : new Found(this, hits, null, null);
    }

    /** {@link #scan(float[], int, LongPredicate, IntPredicate, Poll)} for a caller that rescores across graphs: see {@link #searchFound} */
    Found scanFound(float[] q, int k, LongPredicate allow, IntPredicate rows, Poll poll) {
        if (k <= 0 || n == 0) return new Found(this, new Hit[0], null, null);
        Found[] out = new Found[1];
        Hit[] hits = scanExact(prepare(q), k, allow, rows, poll, out);
        return out[0] != null ? out[0] : new Found(this, hits, null, null);
    }

    /**
     * the fp32 answer for rows of this graph, as hits best first (rows deleted meanwhile are dropped); reads {@code m} fp32 vectors. A search with a
     * context ({@code poll} not null) polls before each row, so that at most {@link Poll#INTERVAL} rescores run between two polls; a stop throws, and
     * the caller has not stored this answer.
     */
    Hit[] rescore(float[] q, int[] rows, int m, Poll poll) {
        Sc s = prepare(q);
        Hit[] out = new Hit[m];
        int c = 0;
        float[] dd = new float[m];
        int[] rr = new int[m];
        for (int i = 0; i < m; i++) {
            if (poll != null) poll.before(1);
            int r = rows[i];
            if (isDead(r)) continue;
            float d = distFp(s, r);
            int j = c++;
            while (j > 0 && dd[j - 1] > d) {
                dd[j] = dd[j - 1];
                rr[j] = rr[j - 1];
                j--;
            }
            dd[j] = d;
            rr[j] = r;
        }
        for (int i = 0; i < c; i++) out[i] = new Hit(ids[rr[i]], mode == GraphIndex.COS ? 1f - dd[i] : -dd[i]);
        return c == m ? out : Arrays.copyOf(out, c);
    }

    /** number of rows including soft-deleted ones (row indexes are 0 until rowCount) */
    public int rowCount() {
        return n;
    }
    /** id of a row */
    public long idAt(int row) {
        return ids[row];
    }
    /** true when the row was soft-deleted */
    public boolean isDeleted(int row) {
        return isDead(row);
    }
    /** copy of the stored fp32 vector of a row (unit length when the metric is COSINE, because vectors are normalized at add) */
    public float[] rawVector(int row) {
        return vectors.row(row);
    }
    /** copy a row vector into dst starting at dstOff, no allocation */
    public void copyVector(int row, float[] dst, int dstOff) {
        vectors.copy(row, dst, dstOff);
    }

    boolean isDead(int r) {
        return (dead.get(r >>> 6) >>> (r & 63) & 1L) != 0;
    }

    @Override
    public int dim() {
        return dim;
    }

    @Override
    public Metric metric() {
        return metric;
    }

    @Override
    public int size() {
        return live.get();
    }

    @Override
    public void add(long id, float[] v) {
        throw new UnsupportedOperationException("sealed graph is immutable; add to a GraphIndex or a flat delta");
    }

    private int rowOf(long id) {
        int i = Arrays.binarySearch(sortedIds, id);
        return i < 0 ? -1 : sortedRows[i];
    }

    @Override
    public boolean delete(long id) {
        int r = rowOf(id);
        if (r < 0) return false;
        int w = r >>> 6;
        long bit = 1L << (r & 63);
        for (; ; ) {
            long cur = dead.get(w);
            if ((cur & bit) != 0) return false;
            if (dead.compareAndSet(w, cur, cur | bit)) {
                live.decrementAndGet();
                return true;
            }
        }
    }

    private float distFp(Sc s, int r) {
        s.fp32++;
        switch (mode) {
            case GraphIndex.L2:
                return vectors.l2(s.q, r, s.row);
            case GraphIndex.COS:
                return 1f - vectors.dot(s.q, r, s.row);
            default:
                return -vectors.dot(s.q, r, s.row);
        }
    }

    private float dist(Sc s, int r, boolean q8) {
        if (!q8) return distFp(s, r);
        float dv = qbase[r] * s.sumq + qdelta[r] * Kern.dotQ8(s.q, codes, r * dim, dim);
        return mode == GraphIndex.L2 ? s.qq - 2f * dv + qnorm[r] : mode == GraphIndex.COS ? 1f - dv : -dv;
    }

    @Override
    public Hit[] search(float[] q, int k, LongPredicate allow) {
        return search(q, k, allow, Math.max(k, params.efSearch()));
    }

    private volatile double filterScanBelow = FilterPlan.DEFAULT_BELOW;
    /**
     * Scan-first threshold for filtered searches. Default 0.02; 0 = off. A filtered search walks first: a walk that has asked the filter more
     * than 5 times {@code ef} and has not ended takes a sample of 256 rows, and when the sampled share is at most this threshold the exact
     * scan answers; otherwise the walk goes on (issue #298, results/298w). {@link GraphIndex} takes the sample before its walk instead.
     */
    public void filterScanBelow(double fraction) {
        FilterPlan.check(fraction);
        filterScanBelow = fraction;
    }

    public double filterScanBelow() {
        return filterScanBelow;
    }

    public Hit[] search(float[] q, int k, LongPredicate allow, int ef) {
        return search(q, k, allow, ef, filterScanBelow);
    }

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
        return searchImpl(q, k, allow, rows, ef, scanBelow, poll, null, null);
    }

    /** {@code defer} not null: a walk on codes does not rescore, it leaves its candidates in {@code defer[0]} and returns null */
    private Hit[] searchImpl(
            float[] q,
            int k,
            LongPredicate allow,
            IntPredicate rows,
            int ef,
            double scanBelow,
            Poll poll,
            Found[] defer,
            boolean[] later) {
        FilterPlan.check(scanBelow);
        if (k <= 0 || n == 0) return new Hit[0];
        Sc s = prepare(q);
        ef = Math.max(ef, k);
        if (FilterPlan.smallByHint(allow, ef)) return scanOr(later, s, k, allow, rows, poll, defer);
        boolean filtered = allow != null || rows != null;
        boolean q8 = codes != null && params.sq8();
        if (poll != null) poll.before(1);
        int cur = entryRow;
        float curD = dist(s, cur, q8);
        for (int l = maxLevel; l >= 1; l--) {
            for (boolean moved = true; moved; ) {
                moved = false;
                int b = upIdx[cur];
                if (b < 0) break;
                for (int i = upOff[b + l - 1]; i < upOff[b + l]; i++) {
                    if (poll != null) poll.before(1);
                    int x = upEdges[i];
                    float d = dist(s, x, q8);
                    if (d < curD) {
                        curD = d;
                        cur = x;
                        moved = true;
                    }
                }
            }
        }
        s.prep(n);
        boolean walkFirst = filtered
                && scanBelow > 0
                && FilterPlan.walkFirst; // issue #298, the default: the sample waits for the walk
        if (filtered && scanBelow > 0 && !walkFirst) {
            if (poll != null)
                poll.before(Math.min(FilterPlan.SAMPLE, Poll.INTERVAL)); // the predicate calls of the sample
            if (FilterPlan.scanFirst(scanBelow, n, r -> !isDead(r), r -> passes(r, allow, rows)))
                return scanOr(later, s, k, allow, rows, poll, defer);
        }
        int budget = filtered ? Math.max(50 * ef, n / 20) : 0;
        if (walkFirst) {
            if (walkFirstBeam(s, cur, curD, ef, allow, rows, q8, budget, scanBelow, poll))
                return scanOr(later, s, k, allow, rows, poll, defer);
        } else beam(s, cur, curD, ef, allow, rows, q8, budget, poll);
        // a walk that its budget stopped has not finished: the scan answers, whatever the walk holds (issue #209)
        if (filtered && s.exhausted) return scanOr(later, s, k, allow, rows, poll, defer);
        if (defer != null && q8) {
            // issue #326: the candidates go to the caller by their code distance. Fewer than k and a walk that did not
            // see every row: the scan answers
            if (s.outCount < k && s.seen < n) return scanOr(later, s, k, allow, rows, poll, defer);
            defer[0] = new Found(this, null, Arrays.copyOf(s.outN, s.outCount), Arrays.copyOf(s.outD, s.outCount));
            return null;
        }
        Hit[] hits = collect(s, k, q8, poll);
        // the lists may not lead to every row: a walk that holds fewer than k hits and has not seen every row may have
        // missed rows that pass
        // (issue #220). A delete may also have taken a row between the walk that picked it and the collection (issue
        // #230).
        boolean lost = hits.length < Math.min(k, s.outCount);
        return hits.length < k && (lost || s.seen < n) ? scanOr(later, s, k, allow, rows, poll, defer) : hits;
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
        if (mode == GraphIndex.COS) {
            double nn = 0;
            for (float x : qq) nn += (double) x * x;
            if (nn > 0) {
                float inv = (float) (1 / Math.sqrt(nn));
                for (int i = 0; i < dim; i++) qq[i] *= inv;
            }
        }
        s.q = qq;
        s.sumq = Kern.sum(qq, dim);
        s.qq = Kern.dot(qq, 0, qq, 0, dim);
        s.fp32 = 0;
        if (s.row == null) s.row = vectors.newScratch();
        return s;
    }

    private void beam(
            Sc s,
            int entryNode,
            float entryDist,
            int ef,
            LongPredicate allow,
            IntPredicate rows,
            boolean q8,
            int budget,
            Poll poll) {
        Heap cand = s.cand, res = s.res;
        cand.clear();
        res.clear();
        s.exhausted = false;
        int visited = 0;
        s.stamp[entryNode] = s.gen;
        cand.push(entryDist, entryNode);
        if (poll != null) poll.before(1);
        if (!isDead(entryNode) && passes(entryNode, allow, rows)) res.push(-entryDist, entryNode);
        while (cand.n > 0) {
            float cd = cand.topKey();
            int c = cand.topVal();
            cand.pop();
            if (res.n >= ef && cd > -res.topKey()) break;
            if (budget > 0 && visited > budget) {
                s.exhausted = true;
                break;
            }
            for (int i = off0[c], e = off0[c + 1]; i < e; i++) {
                int x = edges0[i];
                if (s.stamp[x] == s.gen) continue;
                if (poll != null) poll.before(1);
                s.stamp[x] = s.gen;
                visited++;
                float d = dist(s, x, q8);
                if (res.n < ef || d < -res.topKey()) {
                    cand.push(d, x);
                    if (!isDead(x) && passes(x, allow, rows)) {
                        res.push(-d, x);
                        if (res.n > ef) res.pop();
                    }
                }
            }
        }
        s.seen = visited + 1;
        int m = res.n;
        if (s.outN.length < m) {
            s.outN = new int[m * 2];
            s.outD = new float[m * 2];
        }
        s.outCount = m;
        for (int i = m - 1; i >= 0; i--) {
            s.outD[i] = -res.topKey();
            s.outN[i] = res.topVal();
            res.pop();
        }
    }

    /**
     * The walk of {@link #beam} for walk first (issue #298, {@link FilterPlan#walkFirst}, the default): a walk that has asked the filter more than
     * {@link FilterPlan#WALK_FIRST} times {@code ef} and has not ended takes the sample of {@link FilterPlan#scanFirst} there, and goes on only
     * when the sample says that the share is above {@code scanBelow}. True: the exact scan answers (the sample said so, or the visit budget
     * stopped the walk). False: {@code s} holds what {@link #beam} leaves; step by step it is the walk of {@link #beam}.
     */
    private boolean walkFirstBeam(
            Sc s,
            int entryNode,
            float entryDist,
            int ef,
            LongPredicate allow,
            IntPredicate rows,
            boolean q8,
            int budget,
            double scanBelow,
            Poll poll) {
        Heap cand = s.cand, res = s.res;
        cand.clear();
        res.clear();
        s.exhausted = false;
        int visited = 0;
        long asked = 0;
        long calls = (long) FilterPlan.WALK_FIRST * ef;
        s.stamp[entryNode] = s.gen;
        cand.push(entryDist, entryNode);
        if (poll != null) poll.before(1);
        if (!isDead(entryNode)) {
            asked++;
            if (passes(entryNode, allow, rows)) res.push(-entryDist, entryNode);
        }
        while (cand.n > 0) {
            float cd = cand.topKey();
            if (res.n >= ef && cd > -res.topKey()) break;
            if (budget > 0 && visited > budget) {
                s.exhausted = true;
                return true;
            }
            if (calls > 0 && asked > calls) {
                if (poll != null)
                    poll.before(Math.min(FilterPlan.SAMPLE, Poll.INTERVAL)); // the predicate calls of the sample
                if (FilterPlan.scanFirst(scanBelow, n, r -> !isDead(r), r -> passes(r, allow, rows))) return true;
                calls = 0;
                continue;
            }
            int c = cand.topVal();
            cand.pop();
            for (int i = off0[c], e = off0[c + 1]; i < e; i++) {
                int x = edges0[i];
                if (s.stamp[x] == s.gen) continue;
                if (poll != null) poll.before(1);
                s.stamp[x] = s.gen;
                visited++;
                float d = dist(s, x, q8);
                if (res.n < ef || d < -res.topKey()) {
                    cand.push(d, x);
                    if (!isDead(x)) {
                        asked++;
                        if (passes(x, allow, rows)) {
                            res.push(-d, x);
                            if (res.n > ef) res.pop();
                        }
                    }
                }
            }
        }
        s.seen = visited + 1;
        int m = res.n;
        if (s.outN.length < m) {
            s.outN = new int[m * 2];
            s.outD = new float[m * 2];
        }
        s.outCount = m;
        for (int i = m - 1; i >= 0; i--) {
            s.outD[i] = -res.topKey();
            s.outN[i] = res.topVal();
            res.pop();
        }
        return false;
    }

    private Hit[] collect(Sc s, int k, boolean q8, Poll poll) {
        int m = s.outCount;
        if (q8)
            for (int i = 0; i < m; i++) {
                if (poll != null) poll.before(1);
                int r = s.outN[i];
                float d = distFp(s, r);
                int j = i;
                while (j > 0 && s.outD[j - 1] > d) {
                    s.outD[j] = s.outD[j - 1];
                    s.outN[j] = s.outN[j - 1];
                    j--;
                }
                s.outD[j] = d;
                s.outN[j] = r;
            }
        Hit[] out = new Hit[Math.min(k, m)];
        int c = 0;
        for (int i = 0; i < m && c < k; i++) {
            int r = s.outN[i];
            if (isDead(r)) continue;
            out[c++] = new Hit(ids[r], mode == GraphIndex.COS ? 1f - s.outD[i] : -s.outD[i]);
        }
        return c == out.length ? out : Arrays.copyOf(out, c);
    }

    /** the rows that a scan on SQ8 codes rescores in fp32 (issue #326): at least k, and this many */
    static final int SCAN_RESCORE = 100;
    /** screen switch of issue #326, on by default: {@code -Dai.humem.tiervec.scanOnCodes=false} gives the scan that reads every passing row in fp32 */
    static final boolean SCAN_ON_CODES = !"false".equals(System.getProperty("ai.humem.tiervec.scanOnCodes"));

    /** the exact scan, or when {@code later} is not null a note in {@code later[0]} that the caller runs it (null returned) */
    private Hit[] scanOr(
            boolean[] later, Sc s, int k, LongPredicate allow, IntPredicate rows, Poll poll, Found[] defer) {
        if (later != null) {
            later[0] = true;
            return null;
        }
        return scanExact(s, k, allow, rows, poll, defer);
    }

    private Hit[] scanExact(Sc s, int k, LongPredicate allow, IntPredicate rows, Poll poll) {
        return scanExact(s, k, allow, rows, poll, null);
    }

    /** {@code defer} not null and the scan on codes: the best rows by code distance go to {@code defer[0]}, nothing is rescored, and null returns */
    private Hit[] scanExact(Sc s, int k, LongPredicate allow, IntPredicate rows, Poll poll, Found[] defer) {
        // with codes the scan ranks the passing rows on the codes, which are in memory, and rescores the best
        // SCAN_RESCORE in fp32; without codes it reads
        // the fp32 vector of every passing row (issue #326)
        final boolean onCodes = SCAN_ON_CODES && codes != null && params.sq8();
        final int keep = onCodes ? Math.max(k, SCAN_RESCORE) : k;
        while (true) {
            Heap h = s.res;
            h.clear();
            for (int from = 0;
                    from < n;
                    from += 64) { // counted by the block: a count per row costs more than a cheap predicate
                int to = Math.min(n, from + 64);
                if (poll != null) poll.before(to - from);
                // one volatile read of the dead bits per block of 64 rows, not one per row: a delete that lands inside
                // the block is caught by the
                // re-check of collect and the repeat below (issue #230), as a delete between two blocks is
                final long deadBits = dead.get(from >>> 6);
                for (int r = from; r < to; r++) {
                    if ((deadBits >>> (r & 63) & 1L) != 0 || !passes(r, allow, rows)) continue;
                    float d = onCodes ? dist(s, r, true) : distFp(s, r);
                    if (h.n < keep) h.push(-d, r);
                    else if (d < -h.topKey()) {
                        h.pop();
                        h.push(-d, r);
                    }
                }
            }
            int m = h.n;
            if (s.outN.length < m) {
                s.outN = new int[m * 2];
                s.outD = new float[m * 2];
            }
            s.outCount = m;
            for (int i = m - 1; i >= 0; i--) {
                s.outD[i] = -h.topKey();
                s.outN[i] = h.topVal();
                h.pop();
            }
            if (onCodes && defer != null) {
                defer[0] = new Found(this, null, Arrays.copyOf(s.outN, m), Arrays.copyOf(s.outD, m));
                return null;
            }
            Hit[] hits = collect(s, k, onCodes, poll);
            // a delete took a row that this pass had picked: pick again among the rows that are left (issue #230)
            if (hits.length == Math.min(k, m)) return hits;
        }
    }

    @Override
    public long bytesHeld() {
        long b = vectors.heapBytes()
                + (codes != null ? codes.length + 12L * n : 0)
                + 8L * n
                + n
                + 4L * (off0.length + edges0.length + upIdx.length + upOff.length + upEdges.length)
                + 12L * n
                + 8L * ((n + 63) / 64);
        return b;
    }
}
