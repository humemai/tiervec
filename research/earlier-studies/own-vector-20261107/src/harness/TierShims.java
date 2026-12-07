package com.humemai.vec.harness;

import com.humemai.vec.Hit;
import com.humemai.vec.Metric;
import com.humemai.vec.VecIndex;

import java.lang.reflect.Constructor;
import java.lang.reflect.Method;
import java.lang.reflect.RecordComponent;
import java.util.Map;
import java.util.function.LongPredicate;

/**
 * Reflection shims so the harness compiles without src/flat, src/graph, src/ivf and src/tier and still builds them from --ctor strings.
 * flat  ctor params: quant=NONE|SQ8|BINARY, rerankFactor=int (0 = tier default); no search-time setter, so a rerankFactor sweep rebuilds the index per value.
 * graph ctor params: M, efConstruction, efSearch, alpha, sq8, seed (GraphIndex.Params, defaults M 16, efConstruction 200, efSearch 100, alpha 1.0), sealed=true to search the immutable
 *       SealedGraph made by seal() at build(). efSearch is settable between sweep values (setEfSearch routes to the tier's search(q, k, allow, ef)).
 * ivf   class com.humemai.vec.IvfIndex built by (int, Metric, Map) or (int, Metric) plus public setters for the params; sweep key nprobe (setNprobe routes to the overload
 *       search(q, k, allow, nprobe), the value unchanged since fix4 (2026-11-07, row column sweep_meaning "nprobe-raw"; before fix4 setNprobe went through the ef path, whose Math.max(k, ef) turned nprobe 1, 4 and 8 into 10 at k = 10, so three IVF
 *       rows were identical; setEfSearch keeps Math.max(k, ef), "ef-clamped-to-k", right for the graph and tier sweeps, whose ef values are all >= k); build() calls the index's build() or train() when present.
 * tier  class com.humemai.vec.TieredIndex built from its Config record: every Config component name is a param (tailLimit, tailAgeMs, smallLimit, maxSegments, mergeFan, deadFraction,
 *       mergeRatePerSec, hardTailFactor, tailQuant, buildThreads) plus the graph params M, efConstruction, ef (= graph efSearch), alpha, sq8, seed. Config is immutable, so a sweep over
 *       ef or tailLimit rebuilds the index per value. build() calls sealNow() then awaitIdle(), so the base sits in sealed segments before the first query. search uses Freshness.FRESH.
 *       Diagnostic knobs (fix3, 2026-11-07; none is a Config component, all default to the old behaviour): sealEvery=m calls sealNow() on the building thread after every m-th add of
 *       the base build (with tailLimit huge, tailAgeMs=0 and maxSegments huge the worker never seals or merges, so the layout is exactly n/m segments of m rows); noFinalSeal=true skips
 *       the sealNow() of build(), so the adds after the last periodic seal stay in the exact tail; mergeAll=true calls mergeNow() after build (all segments into one). The efSearch
 *       sweep key is a search-time setter (no rebuild); the sweep key ef rebuilds per value. statsFields() turns the tier's stats() record into row columns (tier_<component>).
 *       Policy knobs (fix5, 2026-11-07): maxSegments, mergeFan and splitBeam are Config components (so plain --ctor keys; defaults 8, 4 and false are the old behaviour); tailKernel=fp32|sq8 is an alias of
 *       the Config component tailQuant (NONE|SQ8; a conflicting tailQuant is an error). loopFields() turns the stats before and after a mixed loop into loop_<counter> columns (deltas, write amplification,
 *       tier_start_*), activityProbe() reads TieredIndex.activity() (0 idle, 1 seal, 2 merge) for the per-phase latencies of the mixed rows.
 *       fix6 (2026-11-07): sealRate=N throttles the seal builds of a tier to N inserts per second (TieredIndex.setSealRatePerSec, 0 = unthrottled); configFields() lists the Config in force as cfg_<component> columns
 *       (a knob written is not a knob in force); Wrap.settle(ms) waits for the worker to go idle; statsFields() renders long[] components (the task log) as ";" joined text like int[].
 *       fix7 (2026-11-07): mergeTriggerRatio is a Config component, so a plain --ctor key (default 0 = off); no new layout knob: the layout (n - m, m) is sealEvery=n-m (the final sealNow() of build() seals the last m rows;
 *       with noFinalSeal=true they stay in the exact tail); loopFields() adds loop_bigMerges and loop_bigMergedVectors when the stats have them.
 */
final class TierShims {
    private TierShims() {}

    static Class<?> cls(String... names) {
        for (final String n : names) { try { return Class.forName(n); } catch (ClassNotFoundException ignored) { } }
        throw new IllegalStateException("none of " + String.join(", ", names) + " on the classpath (compile the tier sources: build.sh with default TIERS)");
    }

    static VecIndex flat(int dim, Metric m, Map<String, String> p) throws Exception {
        final Class<?> c = cls("com.humemai.vec.flat.FlatIndex", "com.humemai.vec.FlatIndex");
        final Class<?> q = cls("com.humemai.vec.flat.Quant", "com.humemai.vec.Quant");
        @SuppressWarnings({"unchecked", "rawtypes"}) final Object quant = Enum.valueOf((Class) q, p.getOrDefault("quant", "NONE"));
        final Constructor<?> k = c.getConstructor(int.class, Metric.class, q, int.class);
        return new Wrap((VecIndex) k.newInstance(dim, m, quant, Integer.parseInt(p.getOrDefault("rerankFactor", "0"))), false);
    }

    /** GraphIndex.Params from the defaults overridden by p (efSearch or ef) */
    static Object makeParams(Class<?> pc, Map<String, String> p) throws Exception {
        final Object d = pc.getMethod("defaults").invoke(null);
        final int M = Integer.parseInt(p.getOrDefault("M", String.valueOf(pc.getMethod("M").invoke(d))));
        final int efc = Integer.parseInt(p.getOrDefault("efConstruction", String.valueOf(pc.getMethod("efConstruction").invoke(d))));
        final int efs = Integer.parseInt(p.getOrDefault("efSearch", p.getOrDefault("ef", String.valueOf(pc.getMethod("efSearch").invoke(d)))));
        final float alpha = Float.parseFloat(p.getOrDefault("alpha", String.valueOf(pc.getMethod("alpha").invoke(d))));
        final boolean sq8 = Boolean.parseBoolean(p.getOrDefault("sq8", String.valueOf(pc.getMethod("sq8").invoke(d))));
        final long seed = Long.parseLong(p.getOrDefault("seed", String.valueOf(pc.getMethod("seed").invoke(d))));
        return pc.getConstructor(int.class, int.class, int.class, float.class, boolean.class, long.class).newInstance(M, efc, efs, alpha, sq8, seed);
    }

    static VecIndex graph(int dim, Metric m, Map<String, String> p) throws Exception {
        final Class<?> c = cls("com.humemai.vec.graph.GraphIndex", "com.humemai.vec.GraphIndex");
        final Class<?> pc = cls("com.humemai.vec.graph.GraphIndex$Params", "com.humemai.vec.GraphIndex$Params");
        final Object params = makeParams(pc, p);
        final VecIndex idx = (VecIndex) c.getConstructor(int.class, Metric.class, pc).newInstance(dim, m, params);
        final Wrap w = new Wrap(idx, Boolean.parseBoolean(p.getOrDefault("sealed", "false")));
        w.ef = Integer.parseInt(p.getOrDefault("efSearch", p.getOrDefault("ef", "0")));
        return w;
    }

    static VecIndex ivf(int dim, Metric m, Map<String, String> p) throws Exception {
        final Class<?> c = cls("com.humemai.vec.IvfIndex", "com.humemai.vec.ivf.IvfIndex");
        return new Wrap(Registry.reflect(c.getName(), dim, m, p), false);
    }

    /** fix5: tailKernel=fp32|sq8 becomes tailQuant=NONE|SQ8 (the tail is a FlatIndex whose SQ8 kernel is the default F8X4); every other key passes through */
    static Map<String, String> tierParams(Map<String, String> p0) {
        if (!p0.containsKey("tailKernel")) return p0;
        final String tk = p0.get("tailKernel");
        final String q = tk.equalsIgnoreCase("fp32") ? "NONE" : tk.equalsIgnoreCase("sq8") ? "SQ8" : null;
        if (q == null) throw new IllegalStateException("tailKernel must be fp32 or sq8, got " + tk);
        if (p0.containsKey("tailQuant") && !p0.get("tailQuant").equals(q)) throw new IllegalStateException("tailKernel=" + tk + " conflicts with tailQuant=" + p0.get("tailQuant"));
        final Map<String, String> p = new java.util.HashMap<>(p0);
        p.put("tailQuant", q);
        return p;
    }

    static VecIndex tier(int dim, Metric m, Map<String, String> p0) throws Exception {
        final Map<String, String> p = tierParams(p0);
        final Class<?> c = cls("com.humemai.vec.TieredIndex", "com.humemai.vec.tier.TieredIndex");
        final Class<?> cc = cls(c.getName() + "$Config");
        final Class<?> pc = cls("com.humemai.vec.GraphIndex$Params", "com.humemai.vec.graph.GraphIndex$Params");
        final Object d = cc.getMethod("defaults").invoke(null);
        final RecordComponent[] rcs = cc.getRecordComponents();
        final Class<?>[] types = new Class<?>[rcs.length];
        final Object[] args = new Object[rcs.length];
        for (int i = 0; i < rcs.length; i++) {
            final String n = rcs[i].getName(); final Class<?> t = rcs[i].getType(); types[i] = t;
            if (n.equals("graph")) args[i] = makeParams(pc, p);
            else if (!p.containsKey(n)) args[i] = rcs[i].getAccessor().invoke(d);
            else if (t == int.class) args[i] = Integer.parseInt(p.get(n));
            else if (t == long.class) args[i] = Long.parseLong(p.get(n));
            else if (t == double.class) args[i] = Double.parseDouble(p.get(n));
            else if (t == boolean.class) args[i] = Boolean.parseBoolean(p.get(n));
            else if (t.isEnum()) { @SuppressWarnings({"unchecked", "rawtypes"}) final Object e = Enum.valueOf((Class) t, p.get(n)); args[i] = e; }
            else throw new IllegalStateException("tier Config component " + n + " of type " + t + " is not settable from --ctor");
        }
        final Object cfg = cc.getDeclaredConstructor(types).newInstance(args);
        final Wrap w = new Wrap((VecIndex) c.getConstructor(int.class, Metric.class, cc).newInstance(dim, m, cfg), false);
        w.sealEvery = Integer.parseInt(p.getOrDefault("sealEvery", "0"));
        w.noFinalSeal = Boolean.parseBoolean(p.getOrDefault("noFinalSeal", "false"));
        w.mergeAll = Boolean.parseBoolean(p.getOrDefault("mergeAll", "false"));
        if (p.containsKey("sealRate")) { final Object inner = w.inner(); inner.getClass().getMethod("setSealRatePerSec", int.class).invoke(inner, Integer.parseInt(p.get("sealRate"))); } // fix6
        return w;
    }

    /** the stats() record of a TieredIndex (the index itself or the one inside a Wrap) as row columns tier_<component>, arrays as ";" joined text; no columns for any other index */
    static Object[] statsFields(Object idx) {
        try {
            final Object inner = idx instanceof Wrap ? ((Wrap) idx).inner() : idx;
            if (inner == null || !inner.getClass().getSimpleName().equals("TieredIndex")) return new Object[0];
            final Object st = inner.getClass().getMethod("stats").invoke(inner);
            final RecordComponent[] rcs = st.getClass().getRecordComponents();
            final Object[] out = new Object[rcs.length * 2];
            for (int i = 0; i < rcs.length; i++) {
                final Object v = rcs[i].getAccessor().invoke(st);
                out[2 * i] = "tier_" + rcs[i].getName();
                if (v instanceof int[]) {
                    final StringBuilder sb = new StringBuilder();
                    for (final int x : (int[]) v) { if (sb.length() > 0) sb.append(';'); sb.append(x); }
                    out[2 * i + 1] = sb.toString();
                } else if (v instanceof long[]) {
                    final StringBuilder sb = new StringBuilder();
                    for (final long x : (long[]) v) { if (sb.length() > 0) sb.append(';'); sb.append(x); }
                    out[2 * i + 1] = sb.toString();
                } else out[2 * i + 1] = v;
            }
            return out;
        } catch (ReflectiveOperationException | RuntimeException e) {
            System.err.println("WARN tier stats not available: " + e);
            return new Object[0];
        }
    }

    /** fix6: the Config of a tiered index as cfg_<component> columns (int, long, double, boolean and enum components; the graph parameters are not listed) plus cfg_sealRatePerSec, so a row proves a knob is in force; none for any other index */
    static Object[] configFields(Object idx) {
        try {
            final Object inner = idx instanceof Wrap ? ((Wrap) idx).inner() : idx;
            if (inner == null || !inner.getClass().getSimpleName().equals("TieredIndex")) return new Object[0];
            final Object cfg = inner.getClass().getMethod("config").invoke(inner);
            final java.util.List<Object> out = new java.util.ArrayList<>();
            for (final RecordComponent rc : cfg.getClass().getRecordComponents()) {
                final Object v = rc.getAccessor().invoke(cfg);
                if (v instanceof Number || v instanceof Boolean || v instanceof Enum) { out.add("cfg_" + rc.getName()); out.add(v instanceof Enum ? v.toString() : v); }
            }
            out.add("cfg_sealRatePerSec");
            out.add(inner.getClass().getMethod("sealRatePerSec").invoke(inner));
            return out.toArray();
        } catch (ReflectiveOperationException | RuntimeException e) {
            System.err.println("WARN tier config not available: " + e);
            return new Object[0];
        }
    }

    /** fix5: the activity flag of a tiered index (0 idle, 1 a seal is running, 2 a merge is running) as a supplier, or null for any other index */
    static java.util.function.IntSupplier activityProbe(Object idx) {
        final Object inner = idx instanceof Wrap ? ((Wrap) idx).inner() : idx;
        if (inner == null || !inner.getClass().getSimpleName().equals("TieredIndex")) return null;
        try {
            final Method am = inner.getClass().getMethod("activity");
            return () -> { try { return (Integer) am.invoke(inner); } catch (ReflectiveOperationException e) { throw new IllegalStateException(e); } };
        } catch (NoSuchMethodException e) { return null; }
    }

    private static final String[] LOOP_SUM = {"adds", "seals", "merges", "sealMillis", "mergeMillis", "backpressureWaits", "sealedVectors", "mergedVectors"};
    /** fix7: counters that only the new TieredIndex has (merges that rewrote the largest segment); a column is added when both readings have it, and nothing breaks when they do not */
    private static final String[] LOOP_OPT = {"bigMerges", "bigMergedVectors"};

    /** fix5: columns of a mixed row from two statsFields() readings (before and after the loop): loop_<counter> deltas, loop_mergeWriteAmp = merged vectors per add, loop_totalWriteAmp = (sealed + merged) per add, tier_start_* of the first reading; none when either reading lacks a counter */
    static Object[] loopFields(Object[] before, Object[] after) {
        if (before.length == 0 || after.length == 0) return new Object[0];
        final java.util.Map<String, Object> b = new java.util.LinkedHashMap<>(), a = new java.util.LinkedHashMap<>();
        for (int i = 0; i + 1 < before.length; i += 2) b.put((String) before[i], before[i + 1]);
        for (int i = 0; i + 1 < after.length; i += 2) a.put((String) after[i], after[i + 1]);
        final java.util.List<Object> out = new java.util.ArrayList<>();
        final java.util.Map<String, Long> d = new java.util.HashMap<>();
        for (final String n : LOOP_SUM) {
            final Object x = a.get("tier_" + n), y = b.get("tier_" + n);
            if (!(x instanceof Number) || !(y instanceof Number)) return new Object[0];
            final long dv = ((Number) x).longValue() - ((Number) y).longValue();
            d.put(n, dv);
            out.add("loop_" + n);
            out.add(dv);
        }
        for (final String n : LOOP_OPT) {
            final Object x = a.get("tier_" + n), y = b.get("tier_" + n);
            if (x instanceof Number && y instanceof Number) { out.add("loop_" + n); out.add(((Number) x).longValue() - ((Number) y).longValue()); }
        }
        final double adds = d.get("adds").doubleValue();
        out.add("loop_mergeWriteAmp");
        out.add(adds > 0 ? d.get("mergedVectors").doubleValue() / adds : 0.0);
        out.add("loop_totalWriteAmp");
        out.add(adds > 0 ? (d.get("sealedVectors").doubleValue() + d.get("mergedVectors").doubleValue()) / adds : 0.0);
        out.add("tier_start_segments");
        out.add(b.get("tier_segments"));
        out.add("tier_start_segmentSizes");
        out.add(b.get("tier_segmentSizes"));
        out.add("tier_start_tailSize");
        out.add(b.get("tier_tailSize"));
        return out.toArray();
    }

    /** fix4: the sweep_meaning column of a recall row, only when the sweep key is nprobe or efSearch and the index sits in a Wrap that routes it; no column for any other sweep, so those rows keep their columns */
    static Object[] sweepFields(VecIndex idx, String skey) {
        if (!(idx instanceof Wrap) || !(skey.equals("nprobe") || skey.equals("efSearch"))) return new Object[0];
        final String m = ((Wrap) idx).sweepMeaning();
        return m.isEmpty() ? new Object[0] : new Object[] {"sweep_meaning", m};
    }

    /** delegating wrapper: optional ef or nprobe routing, seal-at-build, sealNow and awaitIdle after build when the tier has them */
    public static final class Wrap implements VecIndex {
        private VecIndex d;
        private final boolean seal;
        private Method search4;
        volatile int ef;
        /** fix4: true after setNprobe (the int of search(q, k, allow, int) is an nprobe, passed unchanged), false after setEfSearch (an ef, clamped up to k) */
        volatile boolean raw;
        // tier diagnostics (see the class comment): set by tier() before the first add, used only while the base is being built
        int sealEvery; boolean noFinalSeal, mergeAll; private int added; private boolean built;

        Wrap(VecIndex d, boolean seal) { this.d = d; this.seal = seal; bind(); }

        private void bind() { try { search4 = d.getClass().getMethod("search", float[].class, int.class, LongPredicate.class, int.class); } catch (NoSuchMethodException e) { search4 = null; } }

        public void setEfSearch(int e) { if (search4 == null) throw new IllegalStateException("index has no search(q, k, allow, int) overload"); ef = e; raw = false; }
        public void setNprobe(int e) { if (search4 == null) throw new IllegalStateException("index has no search(q, k, allow, int) overload"); ef = e; raw = true; }

        /** fix4: what the int of search(q, k, allow, int) means now: "nprobe-raw", "ef-clamped-to-k", or "" while no sweep value routes through it (ef is 0) */
        public String sweepMeaning() { return search4 == null || ef <= 0 ? "" : raw ? "nprobe-raw" : "ef-clamped-to-k"; }

        /** the wrapped index: the class that may have serialize and load (see Resource) */
        public Object inner() { return d; }

        private void callNoArg(String name) throws Exception {
            try { d.getClass().getMethod(name).invoke(d); } catch (NoSuchMethodException e) { throw new IllegalStateException("the index has no " + name + "()", e); }
        }

        private void awaitIdleAfterBuild() throws Exception {
            try { d.getClass().getMethod("awaitIdle", long.class).invoke(d, 3_600_000L); } catch (NoSuchMethodException ignored) { }
        }

        /** fix6: waits at most ms for the tier's worker to go idle (no seal or merge due or running); true when idle, or when the index has no awaitIdle */
        public boolean settle(long ms) throws Exception {
            try { return (Boolean) d.getClass().getMethod("awaitIdle", long.class).invoke(d, ms); } catch (NoSuchMethodException e) { return true; }
        }

        public void build() throws Exception {
            Registry.build(d);
            if (!noFinalSeal) { try { d.getClass().getMethod("sealNow").invoke(d); } catch (NoSuchMethodException ignored) { } }
            awaitIdleAfterBuild();
            if (mergeAll) { callNoArg("mergeNow"); awaitIdleAfterBuild(); }
            built = true;
            if (seal) { final Object s = d.getClass().getMethod("seal").invoke(d); d = (VecIndex) s; bind(); }
        }

        @Override public int dim() { return d.dim(); }
        @Override public Metric metric() { return d.metric(); }
        @Override public void add(long id, float[] v) {
            d.add(id, v);
            if (sealEvery > 0 && !built && ++added % sealEvery == 0) {
                try { callNoArg("sealNow"); } catch (Exception e) { throw new IllegalStateException("periodic sealNow failed after add " + added, e); }
            }
        }
        @Override public boolean delete(long id) { return d.delete(id); }
        @Override public int size() { return d.size(); }
        @Override public long bytesHeld() { return d.bytesHeld(); }
        @Override public void close() { try { d.close(); } catch (Exception ignored) { } }

        @Override public Hit[] search(float[] q, int k, LongPredicate allow) {
            if (search4 != null && ef > 0) { try { return (Hit[]) search4.invoke(d, q, k, allow, raw ? ef : Math.max(k, ef)); } catch (ReflectiveOperationException e) { throw new RuntimeException(e); } }
            return d.search(q, k, allow);
        }
    }
}
