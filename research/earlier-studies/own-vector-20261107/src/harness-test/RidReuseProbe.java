package com.humemai.vec.harness;

import com.humemai.vec.Hit;
import com.humemai.vec.Metric;
import com.humemai.vec.TieredIndex;

import java.util.Arrays;
import java.util.HashSet;
import java.util.LinkedHashMap;
import java.util.Map;
import java.util.SplittableRandom;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicLongArray;
import java.util.function.LongPredicate;

/**
 * RidReuseProbe (queue line ownvec-tier-ridreuse-test, script harness/test-ridreuse.sh; README, "Record-id reuse probe: rules T23 to T25"). ArcadeDB reuses a freed record id for the next
 * insert, so the tier sees delete(id) and later add(id, newVector). The probe drives a TieredIndex with that pattern in the places a stale vector or a lost delete could hide (old copy in the
 * tail, in a sealed segment, in a segment being merged, after a merge, after the version floor moved, inside a seal's publish window, under a background worker) and compares every answer with a
 * model of the current vector of every id (the older vectors are kept to recognise a resurrected one). Synthetic data only, fixed seeds. Counts and exact score checks, no timing.
 * Usage: RidReuseProbe [--variant NAME] [--matrix full|mut|one] [--seeds 11,12,13] [--big-seeds 21,22] [--reader on|off]
 * v2 (2026-11-08, research/ridreuse-v2-AMENDMENT-20261108.md): oldRank1 counts a rank 1 hit of the id only when its score is the OLD vector's own score (the rule of tiervec's RidReuseProbe); the count of the
 * rule as first written (any score) stays as the informational oldRank1Any; --reader off starts no free-running reader thread (c1, c2, f), so the run is deterministic and the concurrent-reader rate is not
 * required; --matrix one = n3000d32c with the first seed only (the test script). Defaults (reader on, matrix full) are the first version's, apart from the amended oldRank1 rule.
 * Prints "tier-class=..." (where TieredIndex was loaded from), one "CASE" and "CK" line per case and checkpoint, one "RUN ..." line per (config, seed) with all counters, and "SUMMARY ...".
 * Exit 0 when every run passes, 1 otherwise (the runner inverts that for the mutants of T25).
 */
public final class RidReuseProbe {
    static final int K = 10;
    static final int EF = 200;
    static boolean READER = true; // --reader off: no free-running reader thread (see the header)
    static final int EFT = 400; // the allow-one search: the graph budget max(50 * ef, n / 20) then covers a segment of 20000 rows, so it ends in an exact scan

    record Cfg(String name, int n, int dim, Metric metric, int sample, boolean big) {}

    static final Cfg[] ALL = {
        new Cfg("n3000d32", 3000, 32, Metric.L2, 1200, false),
        new Cfg("n3000d128", 3000, 128, Metric.COSINE, 1200, false),
        new Cfg("n3000d32c", 3000, 32, Metric.COSINE, 1200, false),
        new Cfg("n20000d32", 20000, 32, Metric.COSINE, 800, true),
        new Cfg("n20000d128", 20000, 128, Metric.L2, 800, true),
    };

    static final String[] CASES = {"a_tail", "a2_tail_and_segments", "b_sealed", "c1_reuse_in_merge", "c2_delete_in_merge", "e_floor_chain", "s_seal_window", "f_fuzz_background"};

    // ------------------------------------------------------------------------------------------------------------------
    // counters

    static final class Cnt {
        long searches, hitsChecked, idsChecked;
        long lostDeletes, staleHits, wrongScore, dups, unsorted, phantoms, oldRank1, sizeMismatch, badDeleteReturn;
        long oldRank1Any; // informational, not in hard(): the old vector's id at rank 1 with ANY score (the rule as first written)
        long tierFailures, coverageFail, timeouts, readerErrors;
        long floorNonEmpty; // informational
        final long[] selfQ = new long[2], selfMiss1 = new long[2], selfMissK = new long[2], exQ = new long[2], exMiss = new long[2]; // index 1 = touched live ids (reused or replaced), 0 = untouched
        long cSelfQ, cSelfMiss1;                    // the concurrent reader's self queries
        long opsTotal, opsInSeal, opsInMerge, windowGroups, windowGroupsConfirmed;

        long hard() {
            return lostDeletes + staleHits + wrongScore + dups + unsorted + phantoms + oldRank1 + sizeMismatch + badDeleteReturn + tierFailures + coverageFail + timeouts + readerErrors;
        }

        void add(Cnt o) {
            searches += o.searches; hitsChecked += o.hitsChecked; idsChecked += o.idsChecked;
            lostDeletes += o.lostDeletes; staleHits += o.staleHits; wrongScore += o.wrongScore; dups += o.dups; unsorted += o.unsorted; phantoms += o.phantoms;
            oldRank1 += o.oldRank1; oldRank1Any += o.oldRank1Any; sizeMismatch += o.sizeMismatch; badDeleteReturn += o.badDeleteReturn;
            tierFailures += o.tierFailures; coverageFail += o.coverageFail; timeouts += o.timeouts; readerErrors += o.readerErrors; floorNonEmpty += o.floorNonEmpty;
            for (int i = 0; i < 2; i++) {
                selfQ[i] += o.selfQ[i]; selfMiss1[i] += o.selfMiss1[i]; selfMissK[i] += o.selfMissK[i]; exQ[i] += o.exQ[i]; exMiss[i] += o.exMiss[i];
            }
            cSelfQ += o.cSelfQ; cSelfMiss1 += o.cSelfMiss1;
            opsTotal += o.opsTotal; opsInSeal += o.opsInSeal; opsInMerge += o.opsInMerge; windowGroups += o.windowGroups; windowGroupsConfirmed += o.windowGroupsConfirmed;
        }
    }

    // ------------------------------------------------------------------------------------------------------------------
    // model: the truth the index is compared with

    static final class Model {
        final int cap, dim;
        final Metric metric;
        final float[][][] hist; // hist[id] = every vector ever added under id, oldest first (copy on write: the concurrent reader may read the reference)
        final int[] cur;        // index into hist[id] of the live vector, -1 when the id is not live
        final boolean[] touched; // deleted or replaced at least once
        int live;

        Model(int cap, int dim, Metric metric) {
            this.cap = cap;
            this.dim = dim;
            this.metric = metric;
            hist = new float[cap][][];
            cur = new int[cap];
            Arrays.fill(cur, -1);
            touched = new boolean[cap];
        }

        void put(int id, float[] v) {
            float[][] h = hist[id];
            int n = h == null ? 0 : h.length;
            float[][] nh = h == null ? new float[1][] : Arrays.copyOf(h, n + 1);
            nh[n] = v;
            hist[id] = nh;
            if (n > 0) touched[id] = true;
            if (cur[id] < 0) live++;
            cur[id] = n;
        }

        boolean kill(int id) {
            if (cur[id] < 0) return false;
            cur[id] = -1;
            touched[id] = true;
            live--;
            return true;
        }
    }

    /** deterministic unit vector by (seed, id, generation) */
    static float[] vec(long seed, long id, int gen, int dim) {
        SplittableRandom r = new SplittableRandom(seed * 0x9E3779B97F4A7C15L + id * 0xD1B54A32D192ED03L + gen * 0x2545F4914F6CDD1DL + 17L);
        float[] v = new float[dim];
        double nn = 0;
        for (int i = 0; i < dim; i++) {
            v[i] = (float) r.nextGaussian();
            nn += (double) v[i] * v[i];
        }
        float inv = (float) (1.0 / Math.sqrt(nn));
        for (int i = 0; i < dim; i++) v[i] *= inv;
        return v;
    }

    /** higher is better for every metric, the convention of Hit.score */
    static float score(Metric m, float[] q, float[] v) {
        double dot = 0, nq = 0, nv = 0, l2 = 0;
        for (int i = 0; i < q.length; i++) {
            dot += (double) q[i] * v[i];
            nq += (double) q[i] * q[i];
            nv += (double) v[i] * v[i];
            double d = (double) q[i] - v[i];
            l2 += d * d;
        }
        if (m == Metric.L2) return (float) -l2;
        if (m == Metric.DOT) return (float) dot;
        return (float) (dot / Math.sqrt(nq * nv));
    }

    static boolean close(float got, float want) {
        return Math.abs(got - want) <= 1e-3f * (1f + Math.abs(want));
    }

    static boolean has(Hit[] r, long id) {
        for (Hit h : r) if (h.id() == id) return true;
        return false;
    }

    /**
     * Verify one result against the model. before == null: quiet index, every id counts. Otherwise (concurrent reader): before[id] is the id's sequence number read before the search; a hit counts only when
     * that number was even and is still the same after the model entry was read (the id was untouched for the whole search).
     */
    static boolean verifyHits(Cnt c, Model m, float[] q, Hit[] h, long[] before, AtomicLongArray st) {
        boolean ok = true;
        c.searches++;
        float prev = Float.POSITIVE_INFINITY;
        HashSet<Long> seen = new HashSet<>();
        for (Hit hit : h) {
            if (!(hit.score() <= prev)) { c.unsorted++; ok = false; }
            prev = hit.score();
            if (!seen.add(hit.id())) { c.dups++; ok = false; }
            long idl = hit.id();
            if (idl < 0 || idl >= m.cap) { c.phantoms++; ok = false; continue; }
            int id = (int) idl;
            long a = 0;
            if (before != null) {
                a = before[id];
                if ((a & 1L) != 0) continue;
            }
            int cu = m.cur[id];
            float[][] hl = m.hist[id];
            if (before != null && st.get(id) != a) continue;
            c.hitsChecked++;
            if (hl == null) { c.phantoms++; ok = false; continue; }
            if (cu < 0) { c.lostDeletes++; ok = false; continue; }
            float want = score(m.metric, q, hl[cu]);
            if (close(hit.score(), want)) continue;
            boolean stale = false;
            for (int g = 0; g < hl.length; g++) {
                if (g != cu && close(hit.score(), score(m.metric, q, hl[g]))) { stale = true; break; }
            }
            if (stale) c.staleHits++; else c.wrongScore++;
            ok = false;
        }
        return ok;
    }

    static void sleepMs(long ms) {
        try {
            Thread.sleep(ms);
        } catch (InterruptedException e) {
            Thread.currentThread().interrupt();
        }
    }

    static int[] slice(int[] a, int from, int to) {
        return Arrays.copyOfRange(a, Math.min(from, a.length), Math.min(to, a.length));
    }

    static int[] range(int from, int to) {
        int[] r = new int[Math.max(0, to - from)];
        for (int i = 0; i < r.length; i++) r[i] = from + i;
        return r;
    }

    // ------------------------------------------------------------------------------------------------------------------
    // one index with its model

    static TieredIndex.Config tcfg(int tailLimit, int smallLimit, int maxSeg, int fan, double dead, int rate) {
        TieredIndex.Config d = TieredIndex.Config.defaults();
        return new TieredIndex.Config(tailLimit, 0L, smallLimit, maxSeg, fan, dead, rate, 4, d.tailQuant(), d.graph(), 2);
    }

    /** only sealNow and mergeNow seal and merge: no tail limit, no age seal, no segment cap, no dead-fraction compaction */
    static TieredIndex.Config detCfg(int mergeRate) {
        return tcfg(1 << 28, 1000, 1000, 4, 1.01, mergeRate);
    }

    static final class Ctx {
        final Cfg cfg;
        final String name;
        final long seed;
        final Model m;
        final TieredIndex ix;
        final Cnt c;
        final AtomicLongArray st;
        final SplittableRandom rng;

        Ctx(Cfg cfg, String name, long seed, TieredIndex.Config tc, Cnt c) {
            this.cfg = cfg;
            this.name = name;
            this.seed = seed;
            this.c = c;
            int cap = cfg.n + cfg.n / 10 + 16;
            this.m = new Model(cap, cfg.dim, cfg.metric);
            this.st = new AtomicLongArray(cap);
            this.rng = new SplittableRandom(seed * 7919L + name.hashCode());
            this.ix = new TieredIndex(cfg.dim, cfg.metric, tc);
        }

        void log(String s) {
            System.out.println("[" + cfg.name + " seed=" + seed + " " + name + "] " + s);
        }

        // ---- writer operations: model first, then the index, with the id's sequence number odd in between ----

        void add(int id) {
            int g = m.hist[id] == null ? 0 : m.hist[id].length;
            float[] v = vec(seed, id, g, m.dim);
            st.incrementAndGet(id);
            m.put(id, v);
            ix.add(id, v);
            st.incrementAndGet(id);
            c.opsTotal++;
        }

        void del(int id) {
            st.incrementAndGet(id);
            boolean existed = m.kill(id);
            boolean r = ix.delete(id);
            st.incrementAndGet(id);
            if (r != existed) c.badDeleteReturn++;
            c.opsTotal++;
        }

        void addAll(int[] ids) {
            for (int id : ids) add(id);
        }

        void delAll(int[] ids) {
            for (int id : ids) del(id);
        }

        void fill(int from, int to) {
            for (int id = from; id < to; id++) add(id);
        }

        /** all live ids in random order */
        int[] liveShuffled() {
            int[] buf = new int[m.cap];
            int k = 0;
            for (int id = 0; id < m.cap; id++) if (m.cur[id] >= 0) buf[k++] = id;
            for (int i = k - 1; i > 0; i--) {
                int j = rng.nextInt(i + 1);
                int t = buf[i];
                buf[i] = buf[j];
                buf[j] = t;
            }
            return Arrays.copyOf(buf, k);
        }

        void quiet() {
            if (!ix.awaitIdle(120_000)) {
                c.timeouts++;
                log("awaitIdle timed out");
            }
        }

        /** the free-running reader of a merge or background case; null with --reader off */
        Reader startReader(long readerSeed) {
            if (!READER) return null;
            Reader r = new Reader(this, readerSeed);
            r.start();
            return r;
        }

        void precond(String what, boolean ok) {
            if (!ok) {
                c.coverageFail++;
                log("VOID: precondition not met: " + what);
            }
        }

        void floorNote(String label) {
            int fe = ix.stats().floorEntries();
            if (fe != 0) {
                c.floorNonEmpty++;
                log("FLOOR " + label + ": the floor map holds " + fe + " entries after a full merge with no seal running (informational)");
            }
        }

        // ---- checks ----

        /** category 2 = dead ids, 1 = touched live ids, 0 = untouched live ids; a random sample of at most max */
        int[] sampleOf(int cat, int max) {
            int[] buf = new int[m.cap];
            int k = 0;
            for (int id = 0; id < m.cap; id++) {
                if (m.hist[id] == null) continue;
                boolean live = m.cur[id] >= 0;
                boolean ok = cat == 2 ? !live : cat == 1 ? (live && m.touched[id]) : (live && !m.touched[id]);
                if (ok) buf[k++] = id;
            }
            int take = Math.min(k, max);
            for (int i = 0; i < take; i++) {
                int j = i + rng.nextInt(k - i);
                int t = buf[i];
                buf[i] = buf[j];
                buf[j] = t;
            }
            return Arrays.copyOf(buf, take);
        }

        void checkId(int id) {
            float[][] h = m.hist[id];
            int cu = m.cur[id];
            boolean live = cu >= 0;
            int grp = m.touched[id] ? 1 : 0;
            final long tid = id;
            LongPredicate only = z -> z == tid;
            float[] q = live ? h[cu] : h[h.length - 1];
            c.idsChecked++;
            Hit[] r = ix.search(q, K, null, EF);
            verifyHits(c, m, q, r, null, null);
            Hit[] t = ix.search(q, 1, only, EFT); // the id alone is allowed: a live id must come back, a dead id must still not
            verifyHits(c, m, q, t, null, null);
            if (live) {
                c.selfQ[grp]++;
                if (r.length == 0 || r[0].id() != id) c.selfMiss1[grp]++;
                if (!has(r, id)) c.selfMissK[grp]++;
                c.exQ[grp]++;
                if (t.length == 0 || t[0].id() != id) c.exMiss[grp]++;
            }
            if (h.length >= 2) { // an OLDER vector of the same id as the query: the id must not come back with that vector
                int og = rng.nextInt(h.length);
                if (og == cu) og = (og + 1) % h.length;
                float[] qo = h[og];
                Hit[] ro = ix.search(qo, K, null, EF);
                verifyHits(c, m, qo, ro, null, null);
                if (ro.length > 0 && ro[0].id() == id) {
                    c.oldRank1Any++;
                    if (RidReuseProbe.close(ro[0].score(), score(m.metric, qo, qo))) c.oldRank1++; // amended rule: the OLD vector's own score, a resurrected ghost; any other score is a chance rank 1 of the id's current vector
                }
                Hit[] to = ix.search(qo, 1, only, EFT);
                verifyHits(c, m, qo, to, null, null);
            }
        }

        void checkpoint(String label) {
            long h0 = c.hard();
            int sz = ix.size();
            if (sz != m.live) {
                c.sizeMismatch++;
                log(label + ": size() " + sz + " != model " + m.live);
            }
            int[] dead = sampleOf(2, cfg.sample / 4);
            int[] tl = sampleOf(1, cfg.sample / 2);
            int[] pr = sampleOf(0, cfg.sample / 4);
            for (int id : dead) checkId(id);
            for (int id : tl) checkId(id);
            for (int id : pr) checkId(id);
            TieredIndex.Stats s = ix.stats();
            log(String.format("CK %s | live=%d segs=%d tail=%d floor=%d checked dead/touched/untouched=%d/%d/%d | hard+%d", label, m.live, s.segments(), s.tailSize(), s.floorEntries(),
                    dead.length, tl.length, pr.length, c.hard() - h0));
        }

        void close() {
            try {
                Throwable le = ix.lastError();
                TieredIndex.Stats s = ix.stats();
                if (le != null || s.failures() > 0) {
                    c.tierFailures++;
                    log("tier worker error: failures=" + s.failures() + " lastError=" + le);
                }
            } finally {
                ix.close();
            }
        }
    }

    // ------------------------------------------------------------------------------------------------------------------
    // the concurrent reader and the merge window

    static final class Reader extends Thread {
        final Ctx x;
        final Cnt rc = new Cnt();
        final AtomicBoolean stop = new AtomicBoolean();
        final SplittableRandom r;
        final long[] before;
        volatile Throwable err;

        Reader(Ctx x, long seed) {
            super("ridreuse-reader");
            setDaemon(true);
            this.x = x;
            this.r = new SplittableRandom(seed);
            this.before = new long[x.m.cap];
        }

        @Override
        public void run() {
            try {
                Model m = x.m;
                AtomicLongArray st = x.st;
                while (!stop.get()) {
                    for (int i = 0; i < before.length; i++) before[i] = st.get(i);
                    int id = r.nextInt(m.cap);
                    long a = before[id];
                    if ((a & 1L) != 0) continue;
                    float[][] hl = m.hist[id];
                    int cu = m.cur[id];
                    if (hl == null) continue;
                    if (st.get(id) != a) continue;
                    boolean useOld = hl.length >= 2 && r.nextInt(2) == 0;
                    int g;
                    if (useOld) {
                        g = r.nextInt(hl.length);
                        if (g == cu) g = (g + 1) % hl.length;
                    } else {
                        g = cu >= 0 ? cu : hl.length - 1;
                    }
                    boolean current = !useOld && cu >= 0;
                    float[] q = hl[g];
                    Hit[] h = x.ix.search(q, K, null, EF);
                    verifyHits(rc, m, q, h, before, st);
                    if (st.get(id) == a) {
                        if (current) {
                            rc.cSelfQ++;
                            if (h.length == 0 || h[0].id() != id) rc.cSelfMiss1++;
                        }
                        if (useOld && h.length > 0 && h[0].id() == id) {
                            rc.oldRank1Any++;
                            if (RidReuseProbe.close(h[0].score(), score(m.metric, q, q))) rc.oldRank1++; // amended rule, as in checkId
                        }
                    }
                }
            } catch (Throwable t) {
                err = t;
            }
        }

        /** stop, join and fold the reader's counters into the case's */
        void finish() {
            stop.set(true);
            try {
                join(60_000);
            } catch (InterruptedException e) {
                Thread.currentThread().interrupt();
            }
            if (isAlive()) x.c.timeouts++;
            if (err != null) {
                x.c.readerErrors++;
                x.log("reader failed: " + err);
            }
            x.c.add(rc);
        }
    }

    /** mergeNow on a helper thread, and the means to run writer operations inside its build phase */
    static final class Mrg {
        final Ctx x;
        final Throwable[] err = new Throwable[1];
        Thread t;
        long m0;

        Mrg(Ctx x) {
            this.x = x;
        }

        boolean inWindow() {
            return x.ix.activity() == 2 && x.ix.stats().merges() == m0;
        }

        /** true when the merge was found in its build phase (activity 2) and still was 250 ms later; the collect loop over the rows is done by then */
        boolean start() {
            m0 = x.ix.stats().merges();
            t = new Thread(() -> {
                try {
                    x.ix.mergeNow();
                } catch (Throwable e) {
                    err[0] = e;
                }
            }, "ridreuse-merge");
            t.setDaemon(true);
            t.start();
            long end = System.nanoTime() + 20_000_000_000L;
            while (System.nanoTime() < end) {
                if (x.ix.activity() == 2) {
                    sleepMs(250);
                    return inWindow();
                }
                sleepMs(1);
            }
            return false;
        }

        void group(String what, Runnable ops) {
            boolean b = inWindow();
            ops.run();
            boolean a = inWindow();
            x.c.windowGroups++;
            if (b && a) {
                x.c.windowGroupsConfirmed++;
            } else {
                x.c.coverageFail++;
                x.log("VOID: group '" + what + "' not inside the running merge (running before=" + b + ", after=" + a + "); the merge throttle is too fast for this size");
            }
        }

        void join() {
            try {
                t.join(180_000);
            } catch (InterruptedException e) {
                Thread.currentThread().interrupt();
            }
            if (t.isAlive()) {
                x.c.timeouts++;
                x.log("mergeNow thread still running after 180 s");
            }
            if (err[0] != null) {
                x.c.tierFailures++;
                x.log("mergeNow failed: " + err[0]);
            }
        }
    }

    // ------------------------------------------------------------------------------------------------------------------
    // cases

    static void threeSegments(Ctx x) {
        int n = x.cfg.n;
        for (int b = 0; b < 3; b++) {
            x.fill(b * n / 3, (b + 1) * n / 3);
            x.ix.sealNow();
        }
        x.precond("3 sealed segments and an empty tail", x.ix.segmentCount() == 3 && x.ix.pendingTail() == 0);
    }

    static void caseTail(Ctx x) {
        int n = x.cfg.n;
        x.fill(0, n);
        x.precond("all n vectors in the tail, no segment", x.ix.segmentCount() == 0 && x.ix.pendingTail() == n);
        int[] lv = x.liveShuffled();
        int nd = (int) (0.30 * lv.length);
        int[] dead = slice(lv, 0, nd);
        x.delAll(dead);
        x.checkpoint("a/30 percent deleted, all copies in the tail");
        x.addAll(slice(dead, 0, (int) (0.80 * nd)));
        x.checkpoint("a/80 percent of the deleted ids reused with new vectors B");
        int[] lv2 = x.liveShuffled();
        int[] g2 = slice(lv2, 0, (int) (0.30 * lv2.length));
        x.delAll(g2);
        x.addAll(g2);
        x.checkpoint("a/30 percent deleted and reused again (vectors C)");
        x.ix.sealNow();
        x.checkpoint("a/sealed after the reuse");
        x.quiet();
    }

    static void caseTailAndSegments(Ctx x) {
        int n = x.cfg.n;
        x.fill(0, n / 2);
        x.ix.sealNow();
        x.fill(n / 2, n);
        x.precond("one segment and n/2 vectors in the tail", x.ix.segmentCount() == 1 && x.ix.pendingTail() == n - n / 2);
        int[] lv = x.liveShuffled();
        int nd = (int) (0.30 * lv.length);
        int[] dead = slice(lv, 0, nd);
        x.delAll(dead);
        x.checkpoint("a2/30 percent deleted across the segment and the tail");
        x.addAll(slice(dead, 0, (int) (0.80 * nd)));
        x.checkpoint("a2/80 percent reused (B in the tail, old copies in the segment or the tail)");
        x.ix.sealNow();
        x.checkpoint("a2/sealed");
        x.ix.mergeNow();
        x.checkpoint("a2/merged");
        x.floorNote("a2");
    }

    static void caseSealed(Ctx x) {
        threeSegments(x);
        int[] lv = x.liveShuffled();
        int nd = (int) (0.30 * lv.length);
        int[] dead = slice(lv, 0, nd);
        x.delAll(dead);
        x.checkpoint("b/30 percent deleted, old copies in sealed segments");
        x.addAll(slice(dead, 0, (int) (0.80 * nd)));
        x.checkpoint("b/80 percent reused, B in the tail and A in the segments");
        x.ix.sealNow();
        x.precond("a 4th segment holds the reused copies", x.ix.segmentCount() == 4);
        x.checkpoint("b/B sealed beside the old copies (a 4th segment)");
        int[] lv2 = x.liveShuffled();
        int[] g2 = slice(lv2, 0, (int) (0.30 * lv2.length));
        x.delAll(g2);
        x.addAll(g2);
        x.checkpoint("b/30 percent deleted and reused again (C)");
        x.ix.sealNow();
        x.checkpoint("b/sealed again (5th segment)");
        x.ix.mergeNow();
        x.checkpoint("b/merged");
        x.floorNote("b");
    }

    static void caseReuseInMerge(Ctx x) {
        threeSegments(x);
        int[] lv = x.liveShuffled();
        int nd = (int) (0.30 * lv.length);
        int[] dead = slice(lv, 0, nd);
        int[] redo = slice(lv, nd, nd + lv.length / 10);
        x.delAll(dead);
        x.checkpoint("c1/30 percent deleted before the merge");
        final int[] reuse = slice(dead, 0, (int) (0.80 * nd));
        final int[] rest = slice(dead, (int) (0.80 * nd), nd);
        Reader rd = x.startReader(x.seed * 31 + 7);
        Mrg mg = new Mrg(x);
        boolean ok = mg.start();
        x.precond("mergeNow found in its build phase", ok);
        if (ok) {
            mg.group("re-add 80 percent of the deleted ids", () -> x.addAll(reuse));
            mg.group("delete then re-add 10 percent of the live ids", () -> {
                x.delAll(redo);
                x.addAll(redo);
            });
        }
        mg.join();
        if (rd != null) rd.finish();
        x.precond("exactly one merge ran", x.ix.stats().merges() == mg.m0 + 1 && x.ix.segmentCount() == 1);
        x.checkpoint("c1/after the merge swap");
        x.ix.sealNow();
        x.checkpoint("c1/B copies sealed beside the merged segment");
        // (d) after a merge completed
        x.addAll(rest);
        x.checkpoint("d/dead ids reused after the merge dropped their stale copies");
        int[] lv2 = x.liveShuffled();
        int[] g2 = slice(lv2, 0, (int) (0.30 * lv2.length));
        x.delAll(g2);
        x.addAll(g2);
        x.checkpoint("d/30 percent of the merged segment deleted and reused");
        x.ix.sealNow();
        x.ix.mergeNow();
        x.checkpoint("d/sealed and merged again");
        x.floorNote("d");
    }

    static void caseDeleteInMerge(Ctx x) {
        threeSegments(x);
        int n = x.cfg.n;
        int[] lv = x.liveShuffled();
        final int[] dDel = slice(lv, 0, n / 10);
        final int[] dDr = slice(lv, n / 10, 2 * (n / 10));
        final int[] dDdd = slice(lv, 2 * (n / 10), 2 * (n / 10) + n / 20);
        final int[] dRep = slice(lv, 2 * (n / 10) + n / 20, 2 * (n / 10) + 2 * (n / 20));
        final int[] dNew = range(n, n + n / 20);
        Reader rd = x.startReader(x.seed * 31 + 11);
        Mrg mg = new Mrg(x);
        boolean ok = mg.start();
        x.precond("mergeNow found in its build phase", ok);
        if (ok) {
            mg.group("delete 10 percent", () -> x.delAll(dDel));
            mg.group("delete then re-add 10 percent", () -> {
                x.delAll(dDr);
                sleepMs(20);
                x.addAll(dDr);
            });
            mg.group("delete, re-add, delete 5 percent", () -> {
                for (int id : dDdd) {
                    x.del(id);
                    x.add(id);
                    x.del(id);
                }
            });
            mg.group("replace 5 percent", () -> x.addAll(dRep));
            mg.group("add 5 percent brand-new ids", () -> x.addAll(dNew));
        }
        mg.join();
        if (rd != null) rd.finish();
        x.precond("exactly one merge ran", x.ix.stats().merges() == mg.m0 + 1 && x.ix.segmentCount() == 1);
        x.checkpoint("c2/after the merge swap");
        x.ix.sealNow();
        x.checkpoint("c2/sealed");
        x.ix.mergeNow();
        x.checkpoint("c2/merged again");
        x.floorNote("c2");
    }

    static void caseFloorChain(Ctx x) {
        int n = x.cfg.n;
        x.fill(0, n);
        x.ix.sealNow();
        int[] lv = x.liveShuffled();
        int e = Math.max(60, n / 50);
        int[] chain = slice(lv, 0, e);
        for (int gen = 1; gen <= 4; gen++) {
            x.delAll(chain);
            x.checkpoint("e/generation " + gen + ": chain ids deleted (the floor moves up)");
            x.addAll(chain);
            x.ix.sealNow();
            x.checkpoint("e/generation " + gen + ": re-added and sealed (older generations sit in older segments)");
            if (gen == 2) x.precond("floor holds at least n/100 entries after generation 2", x.ix.stats().floorEntries() >= n / 100);
        }
        x.ix.mergeNow();
        x.checkpoint("e/merged (every older generation dropped)");
        x.floorNote("e");
        x.delAll(chain);
        x.addAll(chain);
        x.checkpoint("e/one more delete and re-add after the merge");
    }

    static void caseSealWindow(Ctx x) {
        int n = x.cfg.n;
        x.fill(0, n);
        int[] lv = x.liveShuffled();
        final int a = n / 10, b = 2 * (n / 10), cc = 3 * (n / 10), d = cc + n / 20;
        final int[] dDel = slice(lv, 0, a);
        final int[] dDr = slice(lv, a, b);
        final int[] dRep = slice(lv, b, cc);
        final int[] dDdd = slice(lv, cc, d);
        final int[] dLate = slice(lv, d, d + n / 20);
        final int[] dNew = range(n, n + n / 20);
        final int[] seen = new int[2];
        final long[] pend = new long[2];
        x.ix.setSealHooks(() -> {
            pend[0] = x.ix.pendingTail();
            x.delAll(dDel);
            x.delAll(dDr);
            x.addAll(dDr);
            x.addAll(dRep);
            for (int id : dDdd) {
                x.del(id);
                x.add(id);
                x.del(id);
            }
            x.addAll(dNew);
            x.checkpoint("s/inside the hook before the publish (the frozen tail still holds the old copies)");
            seen[0]++;
        }, () -> {
            pend[1] = x.ix.pendingTail();
            x.delAll(dLate);
            x.checkpoint("s/inside the hook right after the swap");
            seen[1]++;
        });
        x.ix.sealNow();
        x.ix.setSealHooks(null, null);
        x.precond("both seal hooks ran once", seen[0] == 1 && seen[1] == 1);
        x.precond("the frozen tail held all n vectors at hook entry", pend[0] == n);
        x.checkpoint("s/after the seal");
        x.ix.sealNow();
        x.checkpoint("s/second seal (the new copies)");
        x.ix.mergeNow();
        x.checkpoint("s/merged");
        x.floorNote("s");
    }

    static void caseFuzz(Ctx x) {
        int n = x.cfg.n;
        x.fill(0, n);
        x.quiet();
        x.checkpoint("f/after the initial fill and settle");
        Reader rd = x.startReader(x.seed * 31 + 13);
        SplittableRandom r = new SplittableRandom(x.seed * 977L + 5L);
        int nextNew = n;
        int ops = n;
        for (int i = 0; i < ops; i++) {
            int act0 = x.ix.activity();
            int kind = r.nextInt(100);
            if (kind < 35) {
                for (int t = 0; t < 6; t++) {
                    int id = r.nextInt(nextNew);
                    if (x.m.cur[id] >= 0) { x.del(id); break; }
                }
            } else if (kind < 65) {
                for (int t = 0; t < 10; t++) {
                    int id = r.nextInt(nextNew);
                    if (x.m.cur[id] < 0) { x.add(id); break; }
                }
            } else if (kind < 80) {
                for (int t = 0; t < 6; t++) {
                    int id = r.nextInt(nextNew);
                    if (x.m.cur[id] >= 0) { x.add(id); break; }
                }
            } else if (kind < 90) {
                for (int t = 0; t < 6; t++) {
                    int id = r.nextInt(nextNew);
                    if (x.m.cur[id] >= 0) { x.del(id); x.add(id); break; }
                }
            } else if (kind < 95) {
                for (int t = 0; t < 6; t++) {
                    int id = r.nextInt(nextNew);
                    if (x.m.cur[id] >= 0) { x.del(id); x.add(id); x.del(id); break; }
                }
            } else if (nextNew < x.m.cap) {
                x.add(nextNew++);
            }
            int act1 = x.ix.activity();
            if (act0 == 1 && act1 == 1) x.c.opsInSeal++;
            if (act0 == 2 && act1 == 2) x.c.opsInMerge++;
        }
        if (rd != null) rd.finish();
        x.quiet();
        x.checkpoint("f/final, quiet, after the background seals and merges");
        TieredIndex.Stats s = x.ix.stats();
        x.precond("the background worker sealed at least 3 times and merged at least once (seals=" + s.seals() + ", merges=" + s.merges() + ")", s.seals() >= 3 && s.merges() >= 1);
        x.ix.sealNow();
        x.ix.mergeNow();
        x.checkpoint("f/after sealNow and mergeNow");
        x.floorNote("f");
    }

    // ------------------------------------------------------------------------------------------------------------------
    // driver

    static TieredIndex.Config configFor(String name, Cfg cfg) {
        int n = cfg.n;
        switch (name) {
            case "c1_reuse_in_merge": return detCfg(Math.max(300, n / 5));
            case "c2_delete_in_merge": return detCfg(Math.max(300, n / 5));
            case "f_fuzz_background": return tcfg(Math.max(200, n / 12), 100, 3, 2, 0.3, Math.max(1000, n * 2));
            default: return detCfg(0);
        }
    }

    static void runCase(String name, Ctx x) {
        switch (name) {
            case "a_tail" -> caseTail(x);
            case "a2_tail_and_segments" -> caseTailAndSegments(x);
            case "b_sealed" -> caseSealed(x);
            case "c1_reuse_in_merge" -> caseReuseInMerge(x);
            case "c2_delete_in_merge" -> caseDeleteInMerge(x);
            case "e_floor_chain" -> caseFloorChain(x);
            case "s_seal_window" -> caseSealWindow(x);
            case "f_fuzz_background" -> caseFuzz(x);
            default -> throw new IllegalStateException("unknown case " + name);
        }
    }

    static boolean rateBad(long missR, long qR, long missP, long qP, double floor) {
        if (qR == 0) return true; // not exercised
        double rr = (double) missR / qR;
        double rp = qP == 0 ? 0.0 : (double) missP / qP;
        return rr > Math.max(floor, 3.0 * rp);
    }

    static boolean runOne(String variant, Cfg cfg, long seed, Cnt grand) {
        long t0 = System.nanoTime();
        Cnt c = new Cnt();
        LinkedHashMap<String, Long> per = new LinkedHashMap<>();
        for (String name : CASES) {
            long h0 = c.hard();
            Ctx x = new Ctx(cfg, name, seed, configFor(name, cfg), c);
            try {
                runCase(name, x);
            } catch (Throwable t) {
                c.tierFailures++;
                x.log("EXCEPTION " + t);
                t.printStackTrace(System.out);
            } finally {
                x.close();
            }
            long dv = c.hard() - h0;
            per.put(name, dv);
            System.out.println("CASE cfg=" + cfg.name + " seed=" + seed + " case=" + name + " violations=" + dv + " hard_total=" + c.hard());
        }
        int rateFail = 0;
        if (rateBad(c.exMiss[1], c.exQ[1], c.exMiss[0], c.exQ[0], 0.002)) rateFail++;
        if (rateBad(c.selfMiss1[1], c.selfQ[1], c.selfMiss1[0], c.selfQ[0], 0.01)) rateFail++;
        if (rateBad(c.selfMissK[1], c.selfQ[1], c.selfMissK[0], c.selfQ[0], 0.005)) rateFail++;
        if (READER && rateBad(c.cSelfMiss1, c.cSelfQ, 0, 0, 0.01)) rateFail++; // without a reader there is no concurrent miss rate to require
        boolean pass = c.hard() == 0 && rateFail == 0;
        StringBuilder sb = new StringBuilder();
        sb.append("RUN variant=").append(variant).append(" cfg=").append(cfg.name).append(" seed=").append(seed).append(" pass=").append(pass);
        sb.append(" hard=").append(c.hard()).append(" lostDeletes=").append(c.lostDeletes).append(" staleHits=").append(c.staleHits).append(" wrongScore=").append(c.wrongScore);
        sb.append(" dups=").append(c.dups).append(" unsorted=").append(c.unsorted).append(" phantoms=").append(c.phantoms).append(" oldRank1=").append(c.oldRank1).append(" oldRank1Any=").append(c.oldRank1Any);
        sb.append(" sizeMismatch=").append(c.sizeMismatch).append(" badDeleteReturn=").append(c.badDeleteReturn).append(" tierFailures=").append(c.tierFailures);
        sb.append(" coverageFail=").append(c.coverageFail).append(" timeouts=").append(c.timeouts).append(" readerErrors=").append(c.readerErrors).append(" rateFail=").append(rateFail);
        sb.append(" exMissReused=").append(c.exMiss[1]).append("/").append(c.exQ[1]).append(" exMissUntouched=").append(c.exMiss[0]).append("/").append(c.exQ[0]);
        sb.append(" self1MissReused=").append(c.selfMiss1[1]).append("/").append(c.selfQ[1]).append(" self1MissUntouched=").append(c.selfMiss1[0]).append("/").append(c.selfQ[0]);
        sb.append(" selfKMissReused=").append(c.selfMissK[1]).append("/").append(c.selfQ[1]).append(" selfKMissUntouched=").append(c.selfMissK[0]).append("/").append(c.selfQ[0]);
        sb.append(" concSelfMiss=").append(c.cSelfMiss1).append("/").append(c.cSelfQ);
        sb.append(" windowGroups=").append(c.windowGroupsConfirmed).append("/").append(c.windowGroups);
        sb.append(" opsTotal=").append(c.opsTotal).append(" opsInSeal=").append(c.opsInSeal).append(" opsInMerge=").append(c.opsInMerge);
        sb.append(" floorNonEmpty=").append(c.floorNonEmpty).append(" searches=").append(c.searches).append(" hitsChecked=").append(c.hitsChecked).append(" idsChecked=").append(c.idsChecked);
        sb.append(String.format(" secs=%.1f", (System.nanoTime() - t0) / 1e9));
        for (Map.Entry<String, Long> e : per.entrySet()) sb.append(" case_").append(e.getKey()).append("=").append(e.getValue());
        sb.append(" end=1");
        System.out.println(sb);
        grand.add(c);
        return pass;
    }

    static long[] parseSeeds(String s) {
        String[] p = s.split(",");
        long[] r = new long[p.length];
        for (int i = 0; i < p.length; i++) r[i] = Long.parseLong(p[i].trim());
        return r;
    }

    /** matrix mut and one: n3000d32c only */
    static boolean skip(String matrix, Cfg cfg) {
        return (matrix.equals("mut") || matrix.equals("one")) && !cfg.name.equals("n3000d32c");
    }

    /** matrix one: the first small seed only */
    static long[] seedsOf(String matrix, Cfg cfg, long[] seeds, long[] bigSeeds) {
        if (matrix.equals("one")) return new long[] {seeds[0]};
        return cfg.big ? bigSeeds : seeds;
    }

    public static void main(String[] args) {
        String variant = "REAL";
        String matrix = "full";
        long[] seeds = {11, 12, 13};
        long[] bigSeeds = {21, 22};
        for (int i = 0; i < args.length; i++) {
            switch (args[i]) {
                case "--variant": variant = args[++i]; break;
                case "--matrix": matrix = args[++i]; break;
                case "--seeds": seeds = parseSeeds(args[++i]); break;
                case "--big-seeds": bigSeeds = parseSeeds(args[++i]); break;
                case "--reader": {
                    String v = args[++i];
                    if (v.equals("on")) READER = true; else if (v.equals("off")) READER = false; else throw new IllegalArgumentException("--reader on|off, got " + v);
                    break;
                }
                default: throw new IllegalArgumentException("unknown argument " + args[i]);
            }
        }
        System.out.println("RidReuseProbe variant=" + variant + " matrix=" + matrix + " reader=" + (READER ? "on" : "off") + " oldrank1=own-score java=" + System.getProperty("java.version"));
        System.out.println("tier-class=" + TieredIndex.class.getProtectionDomain().getCodeSource().getLocation());
        int planned = 0;
        for (Cfg cfg : ALL) {
            if (skip(matrix, cfg)) continue;
            planned += seedsOf(matrix, cfg, seeds, bigSeeds).length;
        }
        System.out.println("PLAN runs=" + planned);
        Cnt grand = new Cnt();
        int runs = 0, failed = 0;
        long t0 = System.nanoTime();
        for (Cfg cfg : ALL) {
            if (skip(matrix, cfg)) continue;
            for (long seed : seedsOf(matrix, cfg, seeds, bigSeeds)) {
                runs++;
                if (!runOne(variant, cfg, seed, grand)) failed++;
            }
        }
        System.out.println(String.format("SUMMARY variant=%s runs=%d failed=%d hard=%d lostDeletes=%d staleHits=%d wrongScore=%d dups=%d coverageFail=%d secs=%.1f end=1", variant, runs, failed, grand.hard(),
                grand.lostDeletes, grand.staleHits, grand.wrongScore, grand.dups, grand.coverageFail, (System.nanoTime() - t0) / 1e9));
        System.exit(failed == 0 && runs == planned ? 0 : 1);
    }
}
