package ai.humem.tiervec;

import java.util.HashSet;
import java.util.Set;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicInteger;

/** Functional tests of the graph tier. Usage: GraphTest [quick|all|bench]. Sizes are capped at 100000 vectors. */
public final class GraphTest {

    static final int DIM = 128;

    static float[][] data(GraphT.Gen g, int n) {
        float[][] d = new float[n][];
        for (int i = 0; i < n; i++) d[i] = g.vec(i);
        return d;
    }

    static void buildParallel(GraphIndex idx, float[][] d, int threads) throws Exception {
        ExecutorService ex = Executors.newFixedThreadPool(threads);
        AtomicInteger next = new AtomicInteger();
        for (int t = 0; t < threads; t++) ex.submit(() -> {
            int i;
            while ((i = next.getAndIncrement()) < d.length) idxAdd(idx, i, d[i]);
        });
        ex.shutdown();
        if (!ex.awaitTermination(300, TimeUnit.SECONDS)) throw new IllegalStateException("build timeout");
    }

    static void idxAdd(GraphIndex idx, int id, float[] v) {
        idx.add(id, v);
    }

    static void recallCurve(String label, GraphIndex.Params p, GraphT.Gen g, int n, int nq, boolean[] needTarget) {
        float[][] d = data(g, n);
        GraphIndex idx = new GraphIndex(DIM, Metric.COSINE, p);
        long t0 = System.nanoTime();
        for (int i = 0; i < n; i++) idx.add(i, d[i]);
        double buildS = (System.nanoTime() - t0) / 1e9;
        System.out.printf(
            "  [%s] n=%d build(1 thread)=%.1fs (%.0f inserts/s) size=%d bytesHeld=%.1f MB%n",
            label,
            n,
            buildS,
            n / buildS,
            idx.size(),
            idx.bytesHeld() / 1e6
        );
        GraphT.Gen qg = new GraphT.Gen(DIM, g.seed, g.cent.length, 0.4f); // same centroids, different noise
        float[][] qs = new float[nq][];
        long[][] truth = new long[nq][];
        for (int i = 0; i < nq; i++) {
            qs[i] = qg.vec(1_000_000L + i);
            truth[i] = GraphT.brute(d, null, qs[i], 10, null, Metric.COSINE);
        }
        int[] efs = { 10, 20, 40, 80, 100, 200, 400, 800, 1600 };
        double best = 0;
        for (int ef : efs) {
            double r = 0;
            long[] lat = new long[nq];
            for (int i = 0; i < nq; i++) {
                long a = System.nanoTime();
                Hit[] h = idx.search(qs[i], 10, null, ef);
                lat[i] = System.nanoTime() - a;
                r += GraphT.recall(h, truth[i]);
            }
            r /= nq;
            best = Math.max(best, r);
            long[] s = GraphT.sorted(lat, nq);
            System.out.printf("    ef=%-4d recall@10=%.4f  p50=%d us  p99=%d us%n", ef, r, GraphT.pct(s, 0.5) / 1000, GraphT.pct(s, 0.99) / 1000);
        }
        GraphT.check(best >= 0.95, label + ": recall@10 >= 0.95 at some ef (best " + best + ")");
    }

    static void testRecall() {
        recallCurve("clustered fp32", GraphIndex.Params.defaults(), new GraphT.Gen(DIM, 7, 50, 0.4f), 20000, 300, null);
        recallCurve("uniform fp32", GraphIndex.Params.defaults(), new GraphT.Gen(DIM, 11, 1, 100f), 20000, 300, null);
        recallCurve("clustered sq8", GraphIndex.Params.defaults().withSq8(true), new GraphT.Gen(DIM, 7, 50, 0.4f), 20000, 300, null);
    }

    static void testL2Dot() {
        for (Metric m : new Metric[] { Metric.L2, Metric.DOT }) {
            int n = 5000;
            GraphT.Gen g = new GraphT.Gen(DIM, 3, 20, 0.4f);
            float[][] d = data(g, n);
            GraphIndex idx = new GraphIndex(DIM, m);
            for (int i = 0; i < n; i++) idx.add(i, d[i]);
            double r = 0;
            int nq = 100;
            for (int i = 0; i < nq; i++) {
                float[] q = g.vec(900000 + i);
                Hit[] h = idx.search(q, 10, null, 200);
                r += GraphT.recall(h, GraphT.brute(d, null, q, 10, null, m));
            }
            r /= nq;
            System.out.printf("  %s recall@10 (ef 200, n=5000) = %.4f%n", m, r);
            GraphT.check(r >= 0.95, m + " recall >= 0.95 (" + r + ")");
            Hit[] h = idx.search(d[42], 3, null);
            GraphT.check(h[0].id() == 42, m + " self is best (got " + h[0].id() + ")");
            if (m == Metric.L2) GraphT.check(Math.abs(h[0].score()) < 1e-4, "L2 self score ~ 0, got " + h[0].score());
        }
    }

    static void testReadYourWritesSingleThread() {
        GraphT.Gen g = new GraphT.Gen(DIM, 5, 30, 0.4f);
        GraphIndex idx = new GraphIndex(DIM, Metric.COSINE);
        int miss = 0;
        for (int i = 0; i < 3000; i++) {
            float[] v = g.vec(i);
            idx.add(i, v);
            Hit[] h = idx.search(v, 5, null, 50);
            boolean f = false;
            for (Hit x : h) if (x.id() == i) f = true;
            if (!f) miss++;
        }
        GraphT.check(miss == 0, "every add immediately findable, misses=" + miss);
    }

    static void testDeleteConsolidate() {
        int n = 6000;
        GraphT.Gen g = new GraphT.Gen(DIM, 9, 40, 0.4f);
        float[][] d = data(g, n);
        GraphIndex idx = new GraphIndex(DIM, Metric.COSINE);
        for (int i = 0; i < n; i++) idx.add(i, d[i]);
        boolean[] del = new boolean[n];
        Set<Long> delIds = new HashSet<>();
        for (int i = 0; i < n; i++) if (i % 10 < 4) {
            GraphT.check(idx.delete(i), "delete existing " + i);
            del[i] = true;
            delIds.add((long) i);
        }
        GraphT.check(!idx.delete(0), "second delete of 0 returns false");
        GraphT.check(!idx.delete(99999999L), "delete of unknown id returns false");
        GraphT.check(idx.size() == n - delIds.size(), "size after deletes " + idx.size());
        GraphT.check(idx.tombstoneCount() == delIds.size(), "tombstone count " + idx.tombstoneCount());
        int nq = 200;
        double rBefore = 0;
        boolean leaked = false;
        float[][] qs = new float[nq][];
        long[][] truth = new long[nq][];
        for (int i = 0; i < nq; i++) {
            qs[i] = g.vec(800000 + i);
            truth[i] = GraphT.brute(d, del, qs[i], 10, null, Metric.COSINE);
        }
        for (int i = 0; i < nq; i++) {
            Hit[] h = idx.search(qs[i], 10, null, 100);
            rBefore += GraphT.recall(h, truth[i]);
            for (Hit x : h) if (delIds.contains(x.id())) leaked = true;
        }
        rBefore /= nq;
        GraphT.check(!leaked, "deleted ids never returned (before consolidate)");
        int hiBefore = idx.ordinalsAllocated();
        long b0 = idx.bytesHeld();
        long t0 = System.nanoTime();
        int recycled = idx.consolidate();
        double ms = (System.nanoTime() - t0) / 1e6;
        double rAfter = 0;
        leaked = false;
        for (int i = 0; i < nq; i++) {
            Hit[] h = idx.search(qs[i], 10, null, 100);
            rAfter += GraphT.recall(h, truth[i]);
            for (Hit x : h) if (delIds.contains(x.id())) leaked = true;
        }
        rAfter /= nq;
        System.out.printf(
            "  recall@10 ef=100 before consolidate=%.4f after=%.4f; recycled=%d in %.0f ms; orphansRepaired=%d; bytes %.1f -> %.1f MB%n",
            rBefore,
            rAfter,
            recycled,
            ms,
            idx.orphansRepaired(),
            b0 / 1e6,
            idx.bytesHeld() / 1e6
        );
        GraphT.check(recycled == delIds.size(), "all tombstones recycled: " + recycled);
        GraphT.check(idx.tombstoneCount() == 0, "no tombstones after consolidate: " + idx.tombstoneCount());
        GraphT.check(!leaked, "deleted ids never returned (after consolidate)");
        GraphT.check(rAfter >= 0.93, "recall after consolidate >= 0.93 (" + rAfter + ")");
        // no list may reference a recycled (REMOVED) slot: reinsert and check slot reuse
        int extra = 2000;
        float[][] d2 = new float[extra][];
        for (int i = 0; i < extra; i++) {
            d2[i] = g.vec(n + i);
            idx.add(n + i, d2[i]);
        }
        GraphT.check(idx.ordinalsAllocated() == hiBefore, "freed slots reused: ordinals " + hiBefore + " -> " + idx.ordinalsAllocated());
        int miss = 0;
        for (int i = 0; i < extra; i++) {
            Hit[] h = idx.search(d2[i], 10, null, 100);
            boolean f = false;
            for (Hit x : h) if (x.id() == n + i) f = true;
            if (!f) miss++;
        }
        GraphT.check(miss == 0, "recycled-slot inserts all findable, misses=" + miss);
        // second consolidate with nothing to do is a no-op
        GraphT.check(idx.consolidate() == 0, "idempotent consolidate");
        // delete everything and the index must keep working
        for (int i = 0; i < n + extra; i++) idx.delete(i);
        GraphT.check(idx.size() == 0, "size 0 after deleting all");
        GraphT.check(idx.search(qs[0], 10, null).length == 0, "empty search after deleting all");
        idx.consolidate();
        idx.add(1, d[1]);
        idx.add(2, d[2]);
        Hit[] h = idx.search(d[2], 2, null);
        GraphT.check(h.length == 2 && h[0].id() == 2, "index usable after full delete + consolidate");
    }

    static void testFilter() {
        int n = 10000;
        GraphT.Gen g = new GraphT.Gen(DIM, 13, 40, 0.4f);
        float[][] d = data(g, n);
        GraphIndex idx = new GraphIndex(DIM, Metric.COSINE);
        for (int i = 0; i < n; i++) idx.add(i, d[i]);
        for (int mod : new int[] { 2, 10, 100, 1000 }) {
            java.util.function.LongPredicate allow = id -> id % mod == 0;
            double r = 0;
            int nq = 100;
            boolean bad = false;
            int short_ = 0;
            for (int i = 0; i < nq; i++) {
                float[] q = g.vec(700000 + i);
                Hit[] h = idx.search(q, 10, allow, 100);
                long[] t = GraphT.brute(d, null, q, 10, allow, Metric.COSINE);
                r += GraphT.recall(h, t);
                for (Hit x : h) if (x.id() % mod != 0) bad = true;
                if (h.length < t.length) short_++;
                for (int j = 1; j < h.length; j++) if (h[j].score() > h[j - 1].score() + 1e-6f) bad = true;
            }
            r /= nq;
            System.out.printf("  filter 1/%d: recall@10=%.4f%n", mod, r);
            GraphT.check(!bad, "filter 1/" + mod + ": only allowed ids, best first");
            GraphT.check(short_ == 0, "filter 1/" + mod + ": returns k when k qualify, short=" + short_);
            GraphT.check(r >= (mod >= 100 ? 0.99 : 0.9), "filter 1/" + mod + " recall " + r);
        }
        GraphT.check(idx.search(g.vec(1), 10, id -> false).length == 0, "reject-all filter returns nothing");
    }

    interface Searcher {
        Hit[] run(float[] q, java.util.function.LongPredicate allow);
    }

    /**
     * filterScanBelow: with the option on and a small allowed share, a filtered search calls the predicate at most SAMPLE times for the
     * estimate (a slot that is not live is not asked) and once per live id for the scan, and equals brute force; the mutable graph takes the
     * sample before its walk, and a sealed graph walks first (issue #298), so its walk asks more than WALK_FIRST times ef and at most one
     * neighbor list more before the sample; a share above the threshold walks as
     * before and returns the same hits as with the option off; the option is validated; the default is 0.02 and the 4-argument search uses
     * it; 0 can be set to turn the plan off.
     */
    static void testFilterScanBelow() {
        int n = 10000;
        GraphT.Gen g = new GraphT.Gen(DIM, 31, 40, 0.4f);
        float[][] d = data(g, n);
        GraphIndex idx = new GraphIndex(DIM, Metric.COSINE);
        for (int i = 0; i < n; i++) idx.add(i, d[i]);
        for (int i = 0; i < n; i += 9) idx.delete(i); // slots that are not live must not be sampled as live
        boolean[] del = new boolean[n];
        for (int i = 0; i < n; i += 9) del[i] = true;
        int live = idx.size();
        GraphT.check(idx.filterScanBelow() == 0.02, "filterScanBelow is 0.02 by default");
        SealedGraph sg = idx.seal();
        GraphT.check(sg.filterScanBelow() == 0.02, "sealed filterScanBelow is 0.02 by default");
        for (double bad : new double[] { -0.1, 1.5, Double.NaN }) {
            try {
                idx.filterScanBelow(bad);
                GraphT.check(false, "filterScanBelow " + bad + " must throw");
            } catch (IllegalArgumentException ok) {}
            try {
                sg.filterScanBelow(bad);
                GraphT.check(false, "sealed filterScanBelow " + bad + " must throw");
            } catch (IllegalArgumentException ok) {}
            try {
                idx.search(g.vec(1), 10, id -> true, 100, bad);
                GraphT.check(false, "search with " + bad + " must throw");
            } catch (IllegalArgumentException ok) {}
        }
        String[] names = { "mutable", "sealed" };
        long walk = FilterPlan.WALK_FIRST * 100L,
            deg0 = 2L * idx.params().M(); // the walk first of a sealed graph, and one neighbor list of layer 0
        for (int which = 0; which < 2; which++) {
            final int w = which;
            Searcher on = (q, allow) -> w == 0 ? idx.search(q, 10, allow, 100, 0.05) : sg.search(q, 10, allow, 100, 0.05);
            Searcher off = (q, allow) -> w == 0 ? idx.search(q, 10, allow, 100, 0.0) : sg.search(q, 10, allow, 100, 0.0);
            for (int mod : new int[] { 100, 1000 }) {
                // shares 0.01 and 0.001, below 0.05
                long[] calls = { 0 };
                java.util.function.LongPredicate allow = id -> {
                    calls[0]++;
                    return id % mod == 0;
                };
                int nq = 20;
                double r = 0;
                int shortQ = 0;
                boolean badIds = false;
                for (int i = 0; i < nq; i++) {
                    float[] q = g.vec(800000 + i);
                    calls[0] = 0;
                    Hit[] h = on.run(q, allow);
                    long c = calls[0];
                    long lo = live + (w == 1 ? walk : 0),
                        hi = live + FilterPlan.SAMPLE + (w == 1 ? walk + deg0 : 0);
                    GraphT.check(
                        c > lo && c <= hi,
                        names[w] +
                            " 1/" +
                            mod +
                            ": " +
                            (w == 1 ? "a walk first that does not end, " : "") +
                            "one estimate and one scan, " +
                            c +
                            " predicate calls for " +
                            live +
                            " live ids"
                    );
                    long[] t = GraphT.brute(d, del, q, 10, id -> id % mod == 0, Metric.COSINE);
                    r += GraphT.recall(h, t);
                    if (h.length != t.length) shortQ++;
                    for (Hit x : h) if (x.id() % mod != 0 || del[(int) x.id()]) badIds = true;
                }
                r /= nq;
                GraphT.check(
                    r >= 0.995 && shortQ == 0,
                    names[w] + " 1/" + mod + ": scan-first equals brute force up to float ties, recall " + r + ", short " + shortQ
                );
                GraphT.check(!badIds, names[w] + " 1/" + mod + ": only allowed live ids");
            }
            // above the threshold: the walk, same hits as with the option off, fewer predicate calls than a scan
            long[] calls = { 0 };
            java.util.function.LongPredicate half = id -> {
                calls[0]++;
                return id % 2 == 0;
            };
            boolean same = true;
            boolean walked = true;
            for (int i = 0; i < 10; i++) {
                float[] q = g.vec(900000 + i);
                calls[0] = 0;
                Hit[] a = on.run(q, half);
                long ca = calls[0];
                Hit[] b = off.run(q, half);
                if (ca >= live) walked = false;
                if (a.length != b.length) same = false;
                else for (int j = 0; j < a.length; j++) if (a[j].id() != b[j].id()) same = false;
            }
            GraphT.check(same, names[w] + " share 0.5 with the option on returns the same hits as with it off");
            GraphT.check(walked, names[w] + " share 0.5 walks (fewer predicate calls than live ids)");
        }
        // the instance setting is what the 4-argument search uses
        idx.filterScanBelow(0.05);
        long[] calls = { 0 };
        Hit[] h = idx.search(
            g.vec(5),
            10,
            id -> {
                calls[0]++;
                return id % 500 == 0;
            },
            100
        );
        GraphT.check(
            calls[0] > live && calls[0] <= live + FilterPlan.SAMPLE && h.length > 0,
            "instance setting is used by search(q, k, allow, ef): " + calls[0] + " calls"
        );
        idx.filterScanBelow(0.0);
        GraphT.check(idx.search(g.vec(5), 10, id -> id % 500 == 0, 100).length > 0, "option off again");
        GraphT.check(idx.search(g.vec(5), 10, id -> false, 100, 0.05).length == 0, "reject-all with scan-first returns nothing");
        GraphT.check(idx.filterScanBelow() == 0.0, "0 stays available as an explicit setting");
        // the default: a new index has 0.02, and a sealed graph that keeps it walks first, then samples and scans at a small share in the 4-argument search
        GraphT.check(new GraphIndex(DIM, Metric.COSINE).filterScanBelow() == 0.02, "a new GraphIndex has filterScanBelow 0.02");
        long[] sealedCalls = { 0 };
        Hit[] hs = sg.search(
            g.vec(6),
            10,
            id -> {
                sealedCalls[0]++;
                return id % 500 == 0;
            },
            100
        );
        GraphT.check(
            sealedCalls[0] > live + walk && sealedCalls[0] <= live + FilterPlan.SAMPLE + walk + deg0 && hs.length > 0,
            "the default 0.02 walks first, then samples and scans in search(q, k, allow, ef): " + sealedCalls[0] + " calls for " + live + " live ids"
        );
    }

    /**
     * Walk first (issue #298, the default of a sealed graph, {@link FilterPlan#walkFirst}): a filtered search at 0.02 returns, query by query,
     * the hits of the search at 0 when its walk ends, with the same predicate calls (the walk ended within its budget) or SAMPLE more (it went on
     * after the sample), and the hits of the search at 0.02 without walk first when the sample sends it to the scan: a walk that has not ended
     * falls back to the exact scan, which equals brute force. All three happen. The 4-argument search, with the default threshold, takes the
     * same plan with the same predicate calls.
     */
    static void testWalkFirst() {
        int n = 10000;
        GraphT.Gen g = new GraphT.Gen(DIM, 37, 40, 0.4f);
        float[][] d = data(g, n);
        GraphIndex idx = new GraphIndex(DIM, Metric.COSINE);
        for (int i = 0; i < n; i++) idx.add(i, d[i]);
        SealedGraph sg = idx.seal();
        GraphT.check(FilterPlan.walkFirst && sg.filterScanBelow() == 0.02, "walk first at 0.02 is the default plan");
        int ended = 0,
            wentOn = 0,
            scanned = 0;
        double scanRecall = 0;
        long[] calls = { 0 };
        for (int i = 0; i < 20; i++) {
            float[] q = g.vec(600000 + i);
            Set<Long> near = new HashSet<>();
            for (long id : GraphT.brute(d, null, q, 500, null, Metric.COSINE)) near.add(id);
            java.util.function.LongPredicate[] filters = {
                id -> {
                    calls[0]++;
                    return near.contains(id);
                }, // the 500 rows nearest the query: share 0.05
                id -> {
                    calls[0]++;
                    return id % 2 == 0;
                },
                id -> {
                    calls[0]++;
                    return id % 20 == 0;
                },
                id -> {
                    calls[0]++;
                    return id % 100 == 0;
                },
                id -> {
                    calls[0]++;
                    return id % 1000 == 0;
                }
            };
            String[] names = { "nearest 500", "1/2", "1/20", "1/100", "1/1000" };
            for (int f = 0; f < filters.length; f++) {
                calls[0] = 0;
                Hit[] off = sg.search(q, 10, filters[f], 100, 0.0);
                long c0 = calls[0];
                calls[0] = 0;
                Hit[] on = sg.search(q, 10, filters[f], 100, 0.02);
                long cw = calls[0];
                calls[0] = 0;
                Hit[] byDefault = sg.search(q, 10, filters[f], 100);
                long cd = calls[0];
                Hit[] plain;
                long cs;
                FilterPlan.walkFirst = false; // the plan before #298: the sample before the walk
                try {
                    calls[0] = 0;
                    plain = sg.search(q, 10, filters[f], 100, 0.02);
                    cs = calls[0];
                } finally {
                    FilterPlan.walkFirst = true;
                }
                GraphT.check(
                    cd == cw && identicalHits(byDefault, on),
                    "walk first, " +
                        names[f] +
                        ", query " +
                        i +
                        ": the 4-argument search takes the plan of 0.02 with walk first, " +
                        cd +
                        " predicate calls against " +
                        cw
                );
                if (cw == c0 && identicalHits(on, off)) ended++;
                else if (cw == c0 + FilterPlan.SAMPLE && identicalHits(on, off)) wentOn++;
                else if (cw > cs && cs >= n && identicalHits(on, plain)) {
                    scanned++;
                    scanRecall += GraphT.recall(on, GraphT.brute(d, null, q, 10, filters[f], Metric.COSINE));
                } else GraphT.check(
                    false,
                    "walk first, " +
                        names[f] +
                        ", query " +
                        i +
                        ": " +
                        cw +
                        " predicate calls against " +
                        c0 +
                        " at 0 and " +
                        cs +
                        " at 0.02; the hits of 0: " +
                        identicalHits(on, off) +
                        ", of 0.02: " +
                        identicalHits(on, plain)
                );
            }
        }
        System.out.printf("  walk first: %d walks ended within the budget, %d went on after the sample, %d fell back to the scan%n", ended, wentOn, scanned);
        GraphT.check(ended > 0 && wentOn > 0 && scanned > 0, "walk first takes all three ways: " + ended + " / " + wentOn + " / " + scanned);
        GraphT.check(
            scanRecall / Math.max(1, scanned) >= 0.995,
            "a walk that does not end falls back to the exact scan: recall " + scanRecall / Math.max(1, scanned)
        );
        GraphT.check(FilterPlan.walkFirst, "walk first is on again after the test");
    }

    /** the same ids with the same score bits, in the same order */
    static boolean identicalHits(Hit[] a, Hit[] b) {
        if (a.length != b.length) return false;
        for (int j = 0; j < a.length; j++) if (
            a[j].id() != b[j].id() || Float.floatToRawIntBits(a[j].score()) != Float.floatToRawIntBits(b[j].score())
        ) return false;
        return true;
    }

    static void testReplace() {
        GraphT.Gen g = new GraphT.Gen(DIM, 17, 20, 0.4f);
        GraphIndex idx = new GraphIndex(DIM, Metric.COSINE);
        for (int i = 0; i < 2000; i++) idx.add(i, g.vec(i));
        float[] nv = g.vec(555555);
        idx.add(7, nv);
        GraphT.check(idx.size() == 2000, "replace keeps size: " + idx.size());
        Hit[] h = idx.search(nv, 1, null, 100);
        GraphT.check(h[0].id() == 7 && h[0].score() > 0.999f, "replaced id found with its new vector, got " + h[0]);
        Hit[] h2 = idx.search(g.vec(7), 20, null, 100);
        int c = 0;
        for (Hit x : h2) if (x.id() == 7) c++;
        GraphT.check(c <= 1, "id 7 appears at most once: " + c);
        for (Hit x : h2) if (x.id() == 7) GraphT.check(x.score() < 0.99f, "old vector of 7 no longer matches strongly: " + x.score());
    }

    static void testSealAndRoundTrip() {
        int n = 8000;
        GraphT.Gen g = new GraphT.Gen(DIM, 19, 40, 0.4f);
        float[][] d = data(g, n);
        for (boolean sq8 : new boolean[] { false, true }) {
            GraphIndex idx = new GraphIndex(DIM, Metric.COSINE, GraphIndex.Params.defaults().withSq8(sq8));
            for (int i = 0; i < n; i++) idx.add(i, d[i]);
            boolean[] del = new boolean[n];
            for (int i = 0; i < n; i += 7) {
                idx.delete(i);
                del[i] = true;
            }
            SealedGraph sg = idx.seal();
            GraphT.check(sg.size() == idx.size(), "sealed size " + sg.size() + " vs " + idx.size());
            int nq = 150;
            double rm = 0,
                rs = 0;
            boolean leak = false;
            for (int i = 0; i < nq; i++) {
                float[] q = g.vec(600000 + i);
                long[] t = GraphT.brute(d, del, q, 10, null, Metric.COSINE);
                rm += GraphT.recall(idx.search(q, 10, null, 100), t);
                Hit[] h = sg.search(q, 10, null, 100);
                rs += GraphT.recall(h, t);
                for (Hit x : h) if (del[(int) x.id()]) leak = true;
            }
            rm /= nq;
            rs /= nq;
            System.out.printf(
                "  sq8=%b recall@10 mutable=%.4f sealed=%.4f; bytes mutable=%.1f MB sealed=%.1f MB%n",
                sq8,
                rm,
                rs,
                idx.bytesHeld() / 1e6,
                sg.bytesHeld() / 1e6
            );
            GraphT.check(!leak, "sealed never returns deleted ids");
            GraphT.check(rs >= 0.93, "sealed recall " + rs);
            GraphT.check(sg.bytesHeld() < idx.bytesHeld(), "sealed form is smaller");
            // soft delete on sealed
            float[] q0 = d[1];
            Hit[] h = sg.search(q0, 1, null);
            GraphT.check(h[0].id() == 1, "sealed finds id 1");
            GraphT.check(sg.delete(1), "sealed delete returns true");
            GraphT.check(!sg.delete(1), "sealed second delete false");
            for (Hit x : sg.search(q0, 10, null)) GraphT.check(x.id() != 1, "sealed delete honoured");
            try {
                sg.add(1, q0);
                GraphT.check(false, "sealed add must throw");
            } catch (UnsupportedOperationException ok) {}
            java.util.function.LongPredicate allow = id -> id % 100 == 0;
            Hit[] fh = sg.search(g.vec(3), 10, allow);
            boolean bad = fh.length != 10;
            for (Hit x : fh) if (x.id() % 100 != 0) bad = true;
            GraphT.check(!bad, "sealed filter works incl. exact fallback");
            // fromSealed round trip
            GraphIndex back = GraphIndex.fromSealed(sg);
            GraphT.check(back.size() == sg.size(), "fromSealed size");
            double rb = 0;
            for (int i = 0; i < nq; i++) {
                float[] q = g.vec(600000 + i);
                long[] t = GraphT.brute(d, del, q, 10, null, Metric.COSINE);
                rb += GraphT.recall(back.search(q, 10, null, 100), t);
            }
            rb /= nq;
            GraphT.check(rb >= 0.93, "re-inflated recall " + rb);
            back.add(5_000_000L, d[3]);
            GraphT.check(back.search(d[3], 5, null)[0].score() > 0.999f && back.size() == sg.size() + 1, "add after fromSealed works");
        }
    }

    static void testKernels() {
        java.util.Random r = new java.util.Random(1);
        for (int dim : new int[] { 1, 7, 8, 33, 128, 768, 1536 }) {
            float[] a = new float[dim],
                b = new float[dim];
            byte[] c = new byte[dim];
            for (int i = 0; i < dim; i++) {
                a[i] = r.nextFloat() - .5f;
                b[i] = r.nextFloat() - .5f;
                c[i] = (byte) r.nextInt(256);
            }
            double dot = 0,
                l2 = 0,
                dq = 0;
            for (int i = 0; i < dim; i++) {
                dot += (double) a[i] * b[i];
                l2 += (double) (a[i] - b[i]) * (a[i] - b[i]);
                dq += (double) a[i] * c[i];
            }
            GraphT.check(Math.abs(Kern.dot(a, 0, b, 0, dim) - dot) < 1e-3 * (1 + Math.abs(dot)), "dot dim " + dim);
            GraphT.check(Math.abs(Kern.l2(a, 0, b, 0, dim) - l2) < 1e-3 * (1 + l2), "l2 dim " + dim);
            GraphT.check(Math.abs(Kern.dotQ8(a, c, 0, dim) - dq) < 1e-3 * (1 + Math.abs(dq)), "dotQ8 dim " + dim);
        }
    }

    /** descriptive timings: build (1 and 8 threads) and query latency at n=20000 and 100000 */
    static void bench(int n, int threads) throws Exception {
        GraphT.Gen g = new GraphT.Gen(DIM, 23, 100, 0.4f);
        float[][] d = data(g, n);
        GraphIndex idx = new GraphIndex(DIM, Metric.COSINE);
        long t0 = System.nanoTime();
        if (threads == 1) for (int i = 0; i < n; i++) idx.add(i, d[i]);
        else buildParallel(idx, d, threads);
        double s = (System.nanoTime() - t0) / 1e9;
        System.out.printf("  BENCH n=%d dim=%d threads=%d build=%.1fs (%.0f inserts/s) bytesHeld=%.1f MB%n", n, DIM, threads, s, n / s, idx.bytesHeld() / 1e6);
        int nq = 300;
        GraphT.Gen qg = new GraphT.Gen(DIM, 23, 100, 0.4f);
        float[][] qs = new float[nq][];
        long[][] truth = new long[nq][];
        for (int i = 0; i < nq; i++) {
            qs[i] = qg.vec(2_000_000L + i);
            truth[i] = GraphT.brute(d, null, qs[i], 10, null, Metric.COSINE);
        }
        for (int ef : new int[] { 20, 50, 100, 200, 400 }) {
            double r = 0;
            long[] lat = new long[nq];
            for (int rep = 0; rep < 2; rep++) for (int i = 0; i < nq; i++) {
                long a = System.nanoTime();
                Hit[] h = idx.search(qs[i], 10, null, ef);
                if (rep == 1) {
                    lat[i] = System.nanoTime() - a;
                    r += GraphT.recall(h, truth[i]);
                }
            }
            long[] so = GraphT.sorted(lat, nq);
            System.out.printf(
                "  BENCH n=%d ef=%-4d recall@10=%.4f p50=%d us p99=%d us (single thread, warm, 2nd pass)%n",
                n,
                ef,
                r / nq,
                GraphT.pct(so, .5) / 1000,
                GraphT.pct(so, .99) / 1000
            );
        }
        long a = System.nanoTime();
        SealedGraph sg = idx.seal();
        double sealMs = (System.nanoTime() - a) / 1e6;
        System.out.printf("  BENCH sealed in %.0f ms, bytes %.1f MB (mutable %.1f MB)%n", sealMs, sg.bytesHeld() / 1e6, idx.bytesHeld() / 1e6);
        for (int ef : new int[] { 50, 100, 200 }) {
            double r = 0;
            long[] lat = new long[nq];
            for (int rep = 0; rep < 2; rep++) for (int i = 0; i < nq; i++) {
                long t = System.nanoTime();
                Hit[] h = sg.search(qs[i], 10, null, ef);
                if (rep == 1) {
                    lat[i] = System.nanoTime() - t;
                    r += GraphT.recall(h, truth[i]);
                }
            }
            long[] so = GraphT.sorted(lat, nq);
            System.out.printf(
                "  BENCH sealed n=%d ef=%-4d recall@10=%.4f p50=%d us p99=%d us%n",
                n,
                ef,
                r / nq,
                GraphT.pct(so, .5) / 1000,
                GraphT.pct(so, .99) / 1000
            );
        }
        GraphT.check(true, "bench ran");
    }

    public static void main(String[] a) throws Exception {
        String mode = a.length > 0 ? a[0] : "all";
        System.out.println("jdk " + System.getProperty("java.version") + " lanes=" + Kern.lanes());
        if (mode.equals("bench")) {
            GraphT.run("bench 20000 1 thread", () -> {
                try {
                    bench(20000, 1);
                } catch (Exception e) {
                    throw new RuntimeException(e);
                }
            });
            GraphT.run("bench 20000 8 threads", () -> {
                try {
                    bench(20000, 8);
                } catch (Exception e) {
                    throw new RuntimeException(e);
                }
            });
            GraphT.run("bench 100000 8 threads", () -> {
                try {
                    bench(100000, 8);
                } catch (Exception e) {
                    throw new RuntimeException(e);
                }
            });
        } else {
            GraphT.run("kernels", GraphTest::testKernels);
            GraphT.run("read-your-writes (single thread)", GraphTest::testReadYourWritesSingleThread);
            GraphT.run("replace", GraphTest::testReplace);
            GraphT.run("L2 and DOT", GraphTest::testL2Dot);
            GraphT.run("filter", GraphTest::testFilter);
            GraphT.run("filter scan-first", GraphTest::testFilterScanBelow);
            GraphT.run("walk first (issue #298)", GraphTest::testWalkFirst);
            GraphT.run("delete + consolidate", GraphTest::testDeleteConsolidate);
            GraphT.run("seal + fromSealed", GraphTest::testSealAndRoundTrip);
            if (mode.equals("all")) GraphT.run("recall curve n=20000", GraphTest::testRecall);
        }
        System.out.printf("RESULT checks=%d failures=%d%n", GraphT.checks, GraphT.failures);
        if (GraphT.exitOnFailure) System.exit(GraphT.failures == 0 ? 0 : 1);
    }
}
