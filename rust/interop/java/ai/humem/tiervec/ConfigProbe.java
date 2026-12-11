package ai.humem.tiervec;

import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.function.Supplier;

/**
 * The text form of {@link TieredIndex.Config}, its refusals, its fingerprint and {@code reconfigure}, as lines for the Rust test
 * {@code java_config_is_equal} (issue #418, row config-defaults). A line is {@code name TAB value}. The script is the same in
 * {@code rust/tests/config_probe.rs}: change one and the other changes with it. The default {@code buildThreads} depends on the number of cores,
 * which both builds read from the same machine.
 */
public final class ConfigProbe {
    static final StringBuilder OUT = new StringBuilder();

    static void line(String name, String value) {
        OUT.append(name).append('\t').append(value).append('\n');
    }

    static String msg(Supplier<?> run) {
        try {
            Object r = run.get();
            return r == null ? "ok" : "ok " + r;
        } catch (IllegalArgumentException e) {
            return "IAE: " + e.getMessage();
        } catch (RuntimeException e) {
            return e.getClass().getSimpleName() + ": " + e.getMessage();
        }
    }

    static Map<String, String> map(String... kv) {
        Map<String, String> m = new LinkedHashMap<>();
        for (int i = 0; i < kv.length; i += 2) m.put(kv[i], kv[i + 1]);
        return m;
    }

    static void dump(String tag, TieredIndex.Config c) {
        for (Map.Entry<String, String> e : c.toMap().entrySet()) line(tag + "." + e.getKey(), e.getValue());
    }

    public static void main(String[] args) {
        TieredIndex.Config d = TieredIndex.Config.defaults();
        dump("defaults", d);

        Map<String, String> custom = map("tailLimit", "7", "tailAgeMs", "-1", "smallLimit", "0", "maxSegments", "9", "mergeFan", "3",
                "deadFraction", "0.0001", "mergeRatePerSec", "-3", "hardTailFactor", "2", "tailQuant", "SQ8", "graph.M", "4",
                "graph.efConstruction", "5", "graph.efSearch", "0", "graph.alpha", "1.5E-5", "graph.sq8", "true", "graph.seed", "-9",
                "graph.outsideDraws", "64", "buildThreads", "2", "splitBeam", "false", "mergeTriggerRatio", "12345678.5", "mergeMode", "INSERT",
                "vectorStorage", "MAPPED", "maxSegmentRows", "100", "compactEfSearch", "0");
        TieredIndex.Config c = TieredIndex.Config.fromMap(custom);
        dump("custom", c);
        line("custom.same", Boolean.toString(TieredIndex.Config.fromMap(c.toMap()).equals(c)));

        // numbers: how a value is read and how it is written back
        String[] doubles = {" 0.5 ", "1d", "+7", "-0", "1e3", "1E-3", ".5", "5.", "12345678", "1.0e7", "0.001", "0.00099", "1e400", "123456.789e3"};
        for (String v : doubles) {
            line("double deadFraction=" + v, valueOf("deadFraction", v));
            line("double mergeTriggerRatio=" + v, valueOf("mergeTriggerRatio", v));
        }
        String[] floats = {"1f", "3.4028235E38", "1e-45", "0.1", "16777217", "1e39", "0.3", "100000.5", "1234567.9", "10000000"};
        for (String v : floats) line("float graph.alpha=" + v, valueOf("graph.alpha", v));

        // one bad value for every key
        String[] values = {"", "abc", "0", "1", "-1", "2147483648", "9223372036854775808", "1.5", "+5", "NaN", "Infinity", "-Infinity", "inf",
                "true", "TRUE", "NONE", "SQ8", "BINARY", "REBUILD", "HEAP", " 7 "};
        for (String key : d.toMap().keySet()) {
            for (String v : values) line("value " + key + "=" + v, valueOf(key, v));
        }

        line("unknown key", msg(() -> TieredIndex.Config.fromMap(map("nope", "1"))));
        List<String> said = new ArrayList<>();
        TieredIndex.Config stored = TieredIndex.Config.fromStoredMap(map("future", "x", "aaa", "y", "tailLimit", "7"), said::add);
        line("stored warnings", String.join(" | ", said));
        line("stored tailLimit", Integer.toString(stored.tailLimit()));
        line("stored bad value", msg(() -> TieredIndex.Config.fromStoredMap(map("tailLimit", "0"), w -> {})));

        // fingerprints
        TieredIndex.Config odd = d.withGraph(new GraphIndex.Params(4, 5, 6, 0.5f, true, 9L, 3)).withTail(5, 1000);
        TieredIndex.Config tiny = d.withGraph(GraphIndex.Params.defaults().withAlpha(1.5E-5f));
        String[] names = {"defaults", "odd", "tiny"};
        TieredIndex.Config[] configs = {d, odd, tiny};
        for (int i = 0; i < configs.length; i++) {
            for (int dim : new int[] {1, 8, 768}) {
                for (Metric m : Metric.values()) {
                    TieredIndex.Fingerprint fp = configs[i].fingerprint(dim, m);
                    line("fingerprint " + names[i] + " " + dim + " " + m + " text", fp.text());
                    line("fingerprint " + names[i] + " " + dim + " " + m + " sha256", fp.sha256());
                }
            }
        }
        line("fingerprint same", Boolean.toString(d.fingerprint(8, Metric.L2).equals(d.withTail(1, 1).withMaxSegments(5).withGraph(
                GraphIndex.Params.defaults().withEfConstruction(200)).withTailQuant(Quant.SQ8).fingerprint(8, Metric.L2))));
        line("fingerprint dim 0", msg(() -> d.fingerprint(0, Metric.L2)));

        // what a tier refuses at its creation
        line("create tailLimit 0", msg(() -> new TieredIndex(8, Metric.L2, make(0, 2, 2, 4, 1, 0.1, Quant.NONE, 0))));
        line("create maxSegments 0", msg(() -> new TieredIndex(8, Metric.L2, make(2000, 0, 2, 4, 1, 0.1, Quant.NONE, 0))));
        line("create mergeFan 1", msg(() -> new TieredIndex(8, Metric.L2, make(2000, 2, 1, 4, 1, 0.1, Quant.NONE, 0))));
        line("create hardTailFactor 1", msg(() -> new TieredIndex(8, Metric.L2, make(2000, 2, 2, 1, 1, 0.1, Quant.NONE, 0))));
        line("create buildThreads 0", msg(() -> new TieredIndex(8, Metric.L2, make(2000, 2, 2, 4, 0, 0.1, Quant.NONE, 0))));
        line("create ratio NaN", msg(() -> new TieredIndex(8, Metric.L2, make(2000, 2, 2, 4, 1, Double.NaN, Quant.NONE, 0))));
        line("create ratio Infinity", msg(() -> new TieredIndex(8, Metric.L2, make(2000, 2, 2, 4, 1, Double.POSITIVE_INFINITY, Quant.NONE, 0))));
        line("create ratio -1", msg(() -> new TieredIndex(8, Metric.L2, make(2000, 2, 2, 4, 1, -1.0, Quant.NONE, 0))));
        line("create tailQuant BINARY", msg(() -> new TieredIndex(8, Metric.L2, make(2000, 2, 2, 4, 1, 0.1, Quant.BINARY, 0))));
        line("create outsideDraws 65", msg(() -> new TieredIndex(8, Metric.L2, make(2000, 2, 2, 4, 1, 0.1, Quant.NONE, 65))));
        line("create outsideDraws -1", msg(() -> new TieredIndex(8, Metric.L2, make(2000, 2, 2, 4, 1, 0.1, Quant.NONE, -1))));
        // the text differs on purpose: Java says "dim", the Rust build says what is wrong; the class is compared
        line("create dim 0", msg(() -> new TieredIndex(0, Metric.L2, d)).split(":")[0]);

        // reconfigure
        TieredIndex t = new TieredIndex(8, Metric.L2, d);
        List<Map<String, String>> changes = List.of(
                map("graph.efSearch", "50", "splitBeam", "false", "compactEfSearch", "9"),
                map("tailLimit", "5"),
                map("tailLimit", "2000"),
                map("splitBeam", "true", "tailLimit", "5"),
                map("nope", "1"),
                map("graph.efSearch", "-1"),
                map("graph.efSearch", "x"),
                map("graph.alpha", "1.0"),
                map("graph.alpha", "2.0"),
                map("splitBeam", "yes"),
                map("compactEfSearch", "2147483648"),
                map("zzz", "1", "aaa", "2"),
                map());
        for (int i = 0; i < changes.size(); i++) {
            final Map<String, String> ch = changes.get(i);
            line("reconfigure " + i, msg(() -> {
                t.reconfigure(ch);
                return null;
            }));
            Map<String, String> now = t.config().toMap();
            line("reconfigure " + i + " state", now.get("graph.efSearch") + " " + now.get("splitBeam") + " " + now.get("compactEfSearch"));
        }
        t.close();
        line("reconfigure closed", msg(() -> {
            t.reconfigure(map("splitBeam", "true"));
            return null;
        }));
        System.out.print(OUT);
    }

    /** the value of {@code key} after {@code fromMap} of {@code value}, or the refusal */
    static String valueOf(String key, String value) {
        return msg(() -> TieredIndex.Config.fromMap(map(key, value)).toMap().get(key));
    }

    static TieredIndex.Config make(int tailLimit, int maxSegments, int mergeFan, int hardTailFactor, int buildThreads, double ratio, Quant q,
                                   int draws) {
        TieredIndex.Config d = TieredIndex.Config.defaults();
        GraphIndex.Params g = new GraphIndex.Params(16, 200, 200, 1.0f, false, 42L, draws);
        return new TieredIndex.Config(tailLimit, d.tailAgeMs(), d.smallLimit(), maxSegments, mergeFan, d.deadFraction(), d.mergeRatePerSec(),
                hardTailFactor, q, g, buildThreads, d.splitBeam(), ratio, d.mergeMode(), d.vectorStorage(), d.maxSegmentRows(), d.compactEfSearch());
    }
}
