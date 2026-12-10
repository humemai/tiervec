package ai.humem.tiervec;

import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.TreeSet;
import java.util.concurrent.Executor;
import java.util.function.LongConsumer;
import java.util.function.LongPredicate;
import java.util.function.LongSupplier;

/**
 * What a tier reports about itself, as lines for the Rust test {@code java_metrics_are_equal} (issue #418, phase 6, row metrics): {@code metrics()}
 * (names, order, values), the {@code Stats} record (26 fields), {@code segmentLayouts()}, and what a bound {@link MetricSink} receives (the names it
 * is asked for, each increment in order, and every gauge it was given, read at the end of each step). The script is a fixed run of writes, deletes,
 * replaces, seals, searches, merges, a checkpoint and a reopen, on two tiers (plain heap fp32; SQ8 codes with mapped vectors). A line is
 * {@code step key value}, tab separated. The same script is in {@code rust/tests/metrics.rs}: change one and the other changes with it.
 *
 * <p>Not comparable, so that only their presence (and a unit) is written: the times (sealMillis, mergeMillis, maxSealMillis, maxMergeMillis, and the
 * start and end stamps of the task log, which are {@code System.nanoTime()} values), bytesHeld (an estimate of the JVM heap: written as bytes) and
 * segmentRowLimit (a function of the heap of the process: written as positive). Run it in the scalar JVM, as the search probe.
 */
public final class MetricsProbe {
    static final int DIM = 16;
    static final StringBuilder OUT = new StringBuilder();
    static final Set<String> TIMES = Set.of("tiervec.sealMillis", "tiervec.mergeMillis", "tiervec.maxSealMillis", "tiervec.maxMergeMillis");
    static final Set<String> HEAP = Set.of("tiervec.bytesHeld", "tiervec.segmentRowLimit");

    static long mix(long z) {
        z += 0x9E3779B97F4A7C15L;
        z = (z ^ (z >>> 30)) * 0xBF58476D1CE4E5B9L;
        z = (z ^ (z >>> 27)) * 0x94D049BB133111EBL;
        return z ^ (z >>> 31);
    }

    static float[] vec(long seed, long id) {
        long state = (seed << 32) + id;
        float[] v = new float[DIM];
        for (int j = 0; j < DIM; j++) {
            state = mix(state);
            v[j] = (float) ((int) (state >>> 40) - (1 << 23)) / (float) (1 << 23);
        }
        return v;
    }

    static TieredIndex.Config config(boolean sq8) {
        GraphIndex.Params p = GraphIndex.Params.defaults().withM(8).withEfConstruction(48).withSq8(sq8);
        TieredIndex.Config c = new TieredIndex.Config(40, 0, 0, 64, 64, 0.3, 0, 4, Quant.NONE, p, 1, false, 0, TieredIndex.MergeMode.REBUILD,
                TieredIndex.VectorStorage.HEAP);
        return sq8 ? c.withVectorStorage(TieredIndex.VectorStorage.MAPPED) : c;
    }

    /** a host whose tasks run on the calling thread, with a sink that writes down what it is given */
    static final class Host implements HostEnv {
        final List<String> counterNames = new ArrayList<>(), increments = new ArrayList<>();
        final Map<String, LongSupplier> gauges = new LinkedHashMap<>();

        public Executor executor() {
            return Runnable::run;
        }

        public Permit acquireBuild(BuildKind kind, long bytes) {
            return () -> {};
        }

        public MetricSink metrics() {
            return new MetricSink() {
                public LongConsumer counter(String name) {
                    counterNames.add(name);
                    return n -> increments.add(name + "+" + n);
                }

                public void gauge(String name, LongSupplier value) {
                    gauges.put(name, value);
                }
            };
        }
    }

    static void obs(String step, String key, Object value) {
        OUT.append(step).append('\t').append(key).append('\t').append(value).append('\n');
    }

    /** a figure that depends on timing or on the JVM: only whether it is there and non-negative */
    static String unit(String name, long v) {
        return v >= 0 ? "present" : "negative";
    }

    static String shown(String name, long v) {
        if (TIMES.contains(name)) return "ms:" + unit(name, v);
        if (name.equals("tiervec.bytesHeld")) return v >= 0 ? "bytes" : "negative";
        if (HEAP.contains(name)) return v > 0 ? "positive" : "zero";
        return Long.toString(v);
    }

    static String list(long[] a) {
        StringBuilder sb = new StringBuilder();
        for (long x : a) sb.append(sb.length() == 0 ? "" : ",").append(x);
        return sb.toString();
    }

    static String list(int[] a) {
        StringBuilder sb = new StringBuilder();
        for (int x : a) sb.append(sb.length() == 0 ? "" : ",").append(x);
        return sb.toString();
    }

    static void dump(String step, TieredIndex t, Host host) {
        Map<String, Long> m = t.metrics();
        obs(step, "metrics.names", String.join(",", m.keySet()));
        for (Map.Entry<String, Long> e : m.entrySet()) obs(step, "metric." + e.getKey(), shown(e.getKey(), e.getValue()));
        TieredIndex.Stats s = t.stats();
        obs(step, "stats.seals", s.seals());
        obs(step, "stats.merges", s.merges());
        obs(step, "stats.tailSize", s.tailSize());
        obs(step, "stats.segments", s.segments());
        obs(step, "stats.bytesHeld", s.bytesHeld() >= 0 ? "bytes" : "negative");
        obs(step, "stats.sealMillis", "ms:" + unit("", s.sealMillis()));
        obs(step, "stats.mergeMillis", "ms:" + unit("", s.mergeMillis()));
        obs(step, "stats.floorEntries", s.floorEntries());
        obs(step, "stats.failures", s.failures());
        obs(step, "stats.live", s.live());
        obs(step, "stats.backpressureWaits", s.backpressureWaits());
        obs(step, "stats.sealedVectors", s.sealedVectors());
        obs(step, "stats.mergedVectors", s.mergedVectors());
        obs(step, "stats.segmentSizes", list(s.segmentSizes()));
        obs(step, "stats.adds", s.adds());
        obs(step, "stats.mergeWriteAmp", Long.toHexString(Double.doubleToLongBits(s.mergeWriteAmp())));
        obs(step, "stats.totalWriteAmp", Long.toHexString(Double.doubleToLongBits(s.totalWriteAmp())));
        obs(step, "stats.maxSealMillis", "ms:" + unit("", s.maxSealMillis()));
        obs(step, "stats.maxMergeMillis", "ms:" + unit("", s.maxMergeMillis()));
        obs(step, "stats.taskKinds", list(s.taskKinds()));
        boolean stamps = s.taskStartNs().length == s.taskKinds().length && s.taskEndNs().length == s.taskKinds().length;
        for (int i = 0; i < s.taskKinds().length; i++) stamps &= s.taskEndNs()[i] >= s.taskStartNs()[i];
        obs(step, "stats.taskStamps", stamps ? "ordered:" + s.taskKinds().length : "broken");
        obs(step, "stats.taskRows", list(s.taskRows()));
        obs(step, "stats.taskDropped", s.taskDropped());
        obs(step, "stats.bigMerges", s.bigMerges());
        obs(step, "stats.bigMergedVectors", s.bigMergedVectors());
        StringBuilder lay = new StringBuilder();
        for (TieredIndex.SegmentLayout l : t.segmentLayouts()) {
            lay.append(lay.length() == 0 ? "" : ";").append(l.rows()).append('/').append(l.hidden()).append('/').append(l.mapped()).append('/').append(l.sq8());
        }
        obs(step, "layouts", lay);
        obs(step, "sink.counters", String.join(",", host.counterNames));
        obs(step, "sink.gaugeNames", String.join(",", host.gauges.keySet()));
        obs(step, "sink.increments", String.join(",", host.increments));
        StringBuilder g = new StringBuilder();
        for (Map.Entry<String, LongSupplier> e : host.gauges.entrySet()) {
            g.append(g.length() == 0 ? "" : ",").append(e.getKey()).append('=').append(shown(e.getKey(), e.getValue().getAsLong()));
        }
        obs(step, "sink.gauges", g);
    }

    static final class Sized implements SizedIdFilter {
        final Set<Long> ids;

        Sized(Set<Long> ids) {
            this.ids = ids;
        }

        public boolean test(long id) {
            return ids.contains(id);
        }

        public long allowedCount() {
            return ids.size();
        }
    }

    static void searches(String step, TieredIndex t, Host host) {
        Set<Long> few = new TreeSet<>();
        for (long id = 0; id < 140; id += 14) few.add(id);
        LongPredicate third = id -> id % 3 == 0;
        LongPredicate rare = id -> id % 97 == 0; // about 1 row in 97: the plan scans (a share below 0.02 of the sample)
        Object[][] filters = {{"none", null}, {"third", third}, {"rare", rare}, {"sized", new Sized(few)}};
        for (Object[] f : filters) {
            for (int qi = 0; qi < 3; qi++) {
                float[] q = vec(9, 100 + qi);
                for (TieredIndex.Freshness fr : TieredIndex.Freshness.values()) {
                    t.search(q, 10, (LongPredicate) f[1], fr);
                }
            }
            dump(step + "." + f[0], t, host);
        }
    }

    static void tier(String name, boolean sq8, Path dir) throws Exception {
        Host host = new Host();
        TieredIndex t = new TieredIndex(DIM, Metric.L2, config(sq8), host);
        dump(name + ".empty", t, host);
        for (long id = 0; id < 100; id++) t.add(id, vec(1, id));
        dump(name + ".filled", t, host);
        t.delete(5);
        t.delete(45);
        t.add(7, vec(2, 7)); // a replace: the copy in the first segment is hidden
        t.delete(95); // a row of the tail
        dump(name + ".deleted", t, host);
        searches(name + ".searched", t, host);
        t.mergeNow();
        dump(name + ".merged", t, host);
        for (long id = 100; id < 140; id++) t.add(id, vec(1, id));
        t.delete(60);
        dump(name + ".sealedAgain", t, host);
        t.mergeNow();
        searches(name + ".searchedAgain", t, host);
        t.checkpoint(dir);
        t.close();
        dump(name + ".closed", t, host);
        Host again = new Host();
        t = TieredIndex.open(dir, config(sq8), again);
        dump(name + ".reopened", t, again);
        t.add(500, vec(1, 500));
        t.delete(3);
        searches(name + ".reopenSearched", t, again);
        t.close();
    }

    public static void main(String[] a) throws Exception {
        Path base = Path.of(a[0]);
        Files.createDirectories(base);
        tier("S", false, Files.createDirectories(base.resolve("plain")));
        tier("Q", true, Files.createDirectories(base.resolve("sq8")));
        System.out.print(OUT);
    }
}
