package com.humemai.vec.harness;

import com.humemai.vec.Hit;
import com.humemai.vec.Metric;
import com.humemai.vec.VecIndex;

import java.util.ArrayList;
import java.util.List;
import java.util.function.LongPredicate;

/**
 * IvfFix4Test (queue line ownvec-ivf-fix4-test, script harness/test-ivf-fix4.sh; README, "IVF rules"): what the int of search(q, k, allow, int) means in TierShims.Wrap, with a stub index that
 * records the int it receives. Before fix4 setNprobe called setEfSearch, so nprobe 1, 4 and 8 reached the index as Math.max(k, nprobe) = 10 at k = 10 and three IVF sweep rows were identical.
 *  A  setNprobe(v) reaches the index as v (1, 2, 4, 8 each, then 16 to 128, and for k = 1 and k = 100)
 *  B  setEfSearch keeps the clamp: Math.max(k, ef)
 *  C  the last setter wins (the flag is reset by setEfSearch and set by setNprobe)
 *  D  sweepMeaning and the sweep_meaning row column (TierShims.sweepFields); no column for other keys or for an index outside a Wrap
 *  E  a value of 0 uses the plain overload (the index's own default); an index without the overload throws
 * No dataset and no real index. Prints PASS or FAIL per check and a last line with the counts; exit code 1 on any failure or on fewer checks than expected.
 */
public final class IvfFix4Test {
    static final int MIN_CHECKS = 21;
    static int checks = 0, failures = 0;
    static final float[] Q = new float[] {0f, 1f};

    static void check(String name, boolean ok, String detail) {
        checks++;
        if (ok) System.out.println("PASS " + name);
        else { failures++; System.out.println("FAIL " + name + " " + detail); }
    }

    /** public, with a public overload: Wrap finds it with Class.getMethod, which sees only public members */
    public static class Stub implements VecIndex {
        public final List<Integer> seen = new ArrayList<>();
        public int plain = 0;
        @Override public int dim() { return 2; }
        @Override public Metric metric() { return Metric.L2; }
        @Override public void add(long id, float[] v) { }
        @Override public boolean delete(long id) { return false; }
        @Override public Hit[] search(float[] q, int k, LongPredicate allow) { plain++; return new Hit[0]; }
        public Hit[] search(float[] q, int k, LongPredicate allow, int n) { seen.add(n); return new Hit[0]; }
        @Override public int size() { return 0; }
        @Override public long bytesHeld() { return 0; }
    }

    /** an index without the four-argument overload */
    public static class Plain implements VecIndex {
        @Override public int dim() { return 2; }
        @Override public Metric metric() { return Metric.L2; }
        @Override public void add(long id, float[] v) { }
        @Override public boolean delete(long id) { return false; }
        @Override public Hit[] search(float[] q, int k, LongPredicate allow) { return new Hit[0]; }
        @Override public int size() { return 0; }
        @Override public long bytesHeld() { return 0; }
    }

    /** the int the stub received for one search at this k, or -1 when it did not receive exactly one */
    static int through(TierShims.Wrap w, Stub s, int k) {
        s.seen.clear();
        w.search(Q, k, null);
        return s.seen.size() == 1 ? s.seen.get(0) : -1;
    }

    static boolean sameFields(Object[] got, String... want) {
        if (got.length != want.length) return false;
        for (int i = 0; i < want.length; i++) if (!want[i].equals(got[i])) return false;
        return true;
    }

    public static void main(String[] args) {
        final Stub s = new Stub();
        final TierShims.Wrap w = new TierShims.Wrap(s, false);

        final int[] low = {1, 2, 4, 8};
        for (int i = 0; i < low.length; i++) {
            w.setNprobe(low[i]);
            final int got = through(w, s, 10);
            check("A" + (i + 1) + " setNprobe(" + low[i] + ") reaches the index as " + low[i] + " at k = 10", got == low[i], "got " + got);
        }
        boolean high = true;
        String seenHigh = "";
        for (final int v : new int[] {16, 32, 64, 128}) { w.setNprobe(v); final int got = through(w, s, 10); seenHigh += " " + got; if (got != v) high = false; }
        check("A5 setNprobe(16, 32, 64, 128) reaches the index unchanged", high, "got" + seenHigh);
        w.setNprobe(1);
        final int k1 = through(w, s, 1), k100 = through(w, s, 100);
        check("A6 setNprobe(1) stays 1 for k = 1 and k = 100", k1 == 1 && k100 == 1, "k1=" + k1 + " k100=" + k100);

        final Stub s2 = new Stub();
        final TierShims.Wrap e = new TierShims.Wrap(s2, false);
        e.setEfSearch(1);
        check("B1 setEfSearch(1) at k = 10 reaches the index as 10", through(e, s2, 10) == 10, "got " + through(e, s2, 10));
        e.setEfSearch(10);
        check("B2 setEfSearch(10) at k = 10 reaches the index as 10", through(e, s2, 10) == 10, "got " + through(e, s2, 10));
        e.setEfSearch(200);
        check("B3 setEfSearch(200) at k = 10 reaches the index as 200", through(e, s2, 10) == 200, "got " + through(e, s2, 10));
        e.setEfSearch(50);
        check("B4 setEfSearch(50) at k = 100 reaches the index as 100", through(e, s2, 100) == 100, "got " + through(e, s2, 100));

        final Stub s3 = new Stub();
        final TierShims.Wrap c = new TierShims.Wrap(s3, false);
        c.setNprobe(1);
        c.setEfSearch(1);
        check("C1 setEfSearch after setNprobe clamps to k again", through(c, s3, 10) == 10, "got " + through(c, s3, 10));
        c.setEfSearch(1);
        c.setNprobe(1);
        check("C2 setNprobe after setEfSearch passes 1 unchanged", through(c, s3, 10) == 1, "got " + through(c, s3, 10));

        final Stub s4 = new Stub();
        final TierShims.Wrap d = new TierShims.Wrap(s4, false);
        check("D1 a fresh wrapper has no sweep meaning and searches with the plain overload", d.sweepMeaning().isEmpty() && through(d, s4, 10) == -1 && s4.plain == 1, "meaning=" + d.sweepMeaning() + " plain=" + s4.plain);
        d.setNprobe(4);
        check("D2 after setNprobe the meaning is nprobe-raw", d.sweepMeaning().equals("nprobe-raw"), d.sweepMeaning());
        check("D3 sweepFields for the key nprobe is the column sweep_meaning=nprobe-raw", sameFields(TierShims.sweepFields(d, "nprobe"), "sweep_meaning", "nprobe-raw"), java.util.Arrays.toString(TierShims.sweepFields(d, "nprobe")));
        d.setEfSearch(50);
        check("D4 after setEfSearch the meaning is ef-clamped-to-k", d.sweepMeaning().equals("ef-clamped-to-k"), d.sweepMeaning());
        check("D5 sweepFields for the key efSearch is the column sweep_meaning=ef-clamped-to-k", sameFields(TierShims.sweepFields(d, "efSearch"), "sweep_meaning", "ef-clamped-to-k"), java.util.Arrays.toString(TierShims.sweepFields(d, "efSearch")));
        check("D6 no column for another sweep key", TierShims.sweepFields(d, "rerankFactor").length == 0 && TierShims.sweepFields(d, "").length == 0, "columns for a key that does not route");
        check("D7 no column for an index outside a Wrap or no index", TierShims.sweepFields(new Stub(), "nprobe").length == 0 && TierShims.sweepFields(null, "nprobe").length == 0, "columns without a wrapper");

        final Stub s5 = new Stub();
        final TierShims.Wrap z = new TierShims.Wrap(s5, false);
        z.setNprobe(0);
        check("E1 setNprobe(0) uses the plain overload (the index default) and has no sweep meaning", through(z, s5, 10) == -1 && s5.plain == 1 && z.sweepMeaning().isEmpty(), "plain=" + s5.plain + " meaning=" + z.sweepMeaning());
        boolean threw = false;
        try { new TierShims.Wrap(new Plain(), false).setNprobe(4); } catch (IllegalStateException ex) { threw = true; }
        check("E2 setNprobe on an index without the overload throws", threw, "no exception");

        System.out.println("CHECKS " + checks + " FAILURES " + failures + " (expected at least " + MIN_CHECKS + ")");
        if (failures > 0 || checks < MIN_CHECKS) System.exit(1);
    }
}
