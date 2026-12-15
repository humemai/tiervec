package ai.humem.tiervec;

import java.io.IOException;
import java.io.PrintWriter;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.LinkedHashSet;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.Random;
import java.util.Set;
import java.util.StringJoiner;
import java.util.function.LongPredicate;

/**
 * The Java half of the cross-implementation test of the Rust pilot (issue #71). It writes index directories and segment files with the
 * library, reads them back with the library, and records in {@code expected.tsv} what each search returned, score bits included. The Rust
 * test {@code rust/tests/interop.rs} reads the same files and must return the same. It is not part of the library and Maven does not
 * compile it; {@code rust/README.md} says how to run both halves. It sits in the package of the library to ask {@link Kern#lanes()}.
 *
 * <p>Lines of {@code expected.tsv}, tab separated: {@code lanes <n>}; {@code case <kind> <path>} with kind tier, graph, empty, or tail;
 * {@code q <k> <ef> <scanBelow> <filter> <query> <hits>} for the case above it. Floats are the hex of their bits.
 */
public final class RustInterop {
    private static final int ROWS_PER_SEGMENT = 600;
    private static final int QUERIES = 60;
    private static final int CLUSTERS = 12;

    private final Path root;
    private final PrintWriter out;
    private int queries;
    /** the segments that follow keep the fp16 copy of their vectors (#568) */
    private boolean fp16;
    /** the segments that follow keep only the SQ8 codes of their vectors (#562) */
    private boolean sq8Only;

    private RustInterop(Path root, PrintWriter out) {
        this.root = root;
        this.out = out;
    }

    private interface Search {
        Hit[] run(float[] q, int k, LongPredicate allow, int ef, double scanBelow);
    }

    /** a filter that says how many ids it allows */
    private record Allowed(Set<Long> ids) implements SizedIdFilter {
        @Override public boolean test(long id) { return ids.contains(id); }

        @Override public long allowedCount() { return ids.size(); }
    }

    public static void main(String[] args) throws Exception {
        Path root = Path.of(args[0]);
        Files.createDirectories(root);
        try (PrintWriter out = new PrintWriter(Files.newBufferedWriter(root.resolve("expected.tsv")))) {
            out.print("lanes\t" + Kern.lanes() + "\n");
            RustInterop run = new RustInterop(root, out);
            long seed = 1;
            for (Metric metric : Metric.values()) {
                for (boolean sq8 : new boolean[] {false, true}) {
                    String kind = metric.name().toLowerCase(Locale.ROOT) + (sq8 ? "-sq8-" : "-fp32-");
                    // 3: shorter than any register; 37 and 107: a rest after every step width; 128: no rest
                    for (int dim : new int[] {3, 37, 107, 128}) run.tier("tier-" + kind + dim, metric, sq8, dim, 3, seed++);
                    run.graph("graph-" + kind + 37 + ".tvs", metric, sq8, 37, seed++);
                }
            }
            run.tier("tier-one-segment", Metric.COSINE, false, 37, 1, seed++);
            run.fp16 = true; // the fp16 copy: files with section VEC16, read by the Rust build
            for (Metric metric : Metric.values()) {
                String kind = metric.name().toLowerCase(Locale.ROOT) + "-sq8-fp16-";
                run.tier("tier-" + kind + 37, metric, true, 37, 3, seed++);
                run.graph("graph-" + kind + 37 + ".tvs", metric, true, 37, seed++);
            }
            run.tier("tier-fp16-nosq8", Metric.COSINE, false, 37, 2, seed++);
            run.fp16 = false;
            run.sq8Only = true; // codes only: files without a vector section, read by the Rust build
            for (Metric metric : Metric.values()) {
                String kind = metric.name().toLowerCase(Locale.ROOT) + "-sq8only-";
                run.tier("tier-" + kind + 37, metric, true, 37, 3, seed++);
                run.graph("graph-" + kind + 37 + ".tvs", metric, true, 37, seed++);
            }
            run.sq8Only = false;
            run.emptyAndTail();
            if (out.checkError()) throw new IOException("could not write expected.tsv");
            System.out.println("RustInterop: " + run.queries + " searches recorded, " + Kern.lanes() + " float lanes (0: scalar twins)");
        }
    }

    private GraphIndex.Params params(boolean sq8) {
        GraphIndex.Params p = GraphIndex.Params.defaults().withM(8).withEfConstruction(48).withSq8(sq8).withFp16(fp16);
        return sq8Only ? p.withSq8Only(true) : p;
    }

    private static float[][] centers(Random r, int dim) {
        float[][] c = new float[CLUSTERS][dim];
        for (float[] v : c) for (int i = 0; i < dim; i++) v[i] = (float) r.nextGaussian();
        return c;
    }

    private static float[] near(Random r, float[][] centers) {
        float[] c = centers[r.nextInt(centers.length)];
        float[] v = new float[c.length];
        for (int i = 0; i < v.length; i++) v[i] = c[i] + 0.4f * (float) r.nextGaussian();
        return v;
    }

    /** distinct ids of both signs whose order differs from the order of insertion */
    private static long id(int i) {
        return (i * 7919L) % 100_003L - 50_000L;
    }

    /**
     * A tier of {@code segments} sealed batches with deletes, and with more than one batch also replaced and re-added ids (which make one
     * more segment) and, in some cases, a segment whose rows are all hidden. Two checkpoints: the second one writes new hidden rows only.
     */
    private void tier(String name, Metric metric, boolean sq8, int dim, int segments, long seed) throws Exception {
        Random r = new Random(seed);
        float[][] centers = centers(r, dim);
        // no seal and no merge but the ones asked for: the age rule is off, the limits are far away, and no share of hidden rows compacts
        TieredIndex.Config cfg = new TieredIndex.Config(1_000_000, 0L, 0, 100, 4, 2.0, 0, 4, Quant.NONE, params(sq8), 1);
        Path dir = root.resolve(name);
        Map<Long, float[]> live = new LinkedHashMap<>();
        int built;
        try (TieredIndex t = new TieredIndex(dim, metric, cfg)) {
            float[] last = near(r, centers);
            for (int s = 0; s < segments; s++) {
                for (int i = 0; i < ROWS_PER_SEGMENT; i++) {
                    long id = id(s * ROWS_PER_SEGMENT + i);
                    if (i % 25 != 24) last = near(r, centers); // else the same vector under another id: equal scores
                    t.add(id, last);
                    live.put(id, last);
                }
                t.sealNow();
            }
            delete(t, live, 11);
            if (segments > 1) {
                int i = 0;
                for (long id : new ArrayList<>(live.keySet())) {
                    if (i++ % 13 == 0) {
                        float[] v = near(r, centers);
                        t.add(id, v);
                        live.put(id, v);
                    }
                }
                for (int j = 0; j < segments * ROWS_PER_SEGMENT; j += 44) { // ids that the deletes above took, added again
                    float[] v = near(r, centers);
                    t.add(id(j), v);
                    live.put(id(j), v);
                }
                t.sealNow();
                if (seed % 3 == 0) {
                    for (int j = ROWS_PER_SEGMENT; j < 2 * ROWS_PER_SEGMENT; j++) {
                        t.delete(id(j));
                        live.remove(id(j));
                    }
                }
            }
            t.checkpoint(dir);
            delete(t, live, 29);
            t.checkpoint(dir);
            if (!t.awaitIdle(60_000) || t.pendingTail() != 0) throw new IllegalStateException(name + ": the tier did not settle");
            built = t.segmentCount();
        }
        try (TieredIndex t = TieredIndex.open(dir, cfg)) {
            if (!t.awaitIdle(60_000) || t.segmentCount() != built || t.size() != live.size()) {
                throw new IllegalStateException(name + ": reopened with " + t.segmentCount() + " segments and " + t.size() + " rows");
            }
            out.print("case\ttier\t" + name + "\n");
            queries(r, centers, live, (q, k, allow, ef, scanBelow) -> {
                t.filterScanBelow(scanBelow);
                return t.search(q, k, allow, ef);
            });
            if (t.segmentCount() != built) throw new IllegalStateException(name + ": the segments changed during the searches");
        }
    }

    private static void delete(TieredIndex t, Map<Long, float[]> live, int every) {
        int i = 0;
        for (long id : new ArrayList<>(live.keySet())) {
            if (i++ % every == 3) {
                t.delete(id);
                live.remove(id);
            }
        }
    }

    /** one sealed graph written alone: a segment file without versions */
    private void graph(String name, Metric metric, boolean sq8, int dim, long seed) throws IOException {
        Random r = new Random(seed);
        float[][] centers = centers(r, dim);
        GraphIndex g = new GraphIndex(dim, metric, params(sq8));
        Map<Long, float[]> live = new LinkedHashMap<>();
        for (int i = 0; i < ROWS_PER_SEGMENT; i++) {
            float[] v = near(r, centers);
            g.add(id(i), v);
            live.put(id(i), v);
        }
        Path file = root.resolve(name);
        g.seal().serialize(file);
        SealedGraph loaded = SealedGraph.load(file);
        out.print("case\tgraph\t" + name + "\n");
        queries(r, centers, live, loaded::search);
    }

    private void emptyAndTail() throws IOException {
        TieredIndex.Config cfg = new TieredIndex.Config(1_000_000, 0L, 0, 100, 4, 2.0, 0, 4, Quant.NONE, params(false), 1);
        try (TieredIndex t = new TieredIndex(4, Metric.L2, cfg)) {
            t.checkpoint(root.resolve("empty"));
            out.print("case\tempty\tempty\n");
            record(new float[4], 10, 10, 0, "none", t.search(new float[4], 10, null, 10));
        }
        try (TieredIndex t = new TieredIndex(4, Metric.L2, cfg)) {
            t.add(1, new float[] {1, 2, 3, 4});
            t.checkpoint(root.resolve("tail"));
            out.print("case\ttail\ttail\n");
        }
    }

    private void queries(Random r, float[][] centers, Map<Long, float[]> live, Search search) {
        List<float[]> stored = new ArrayList<>(live.values());
        List<Long> ids = new ArrayList<>(live.keySet());
        for (int i = 0; i < QUERIES; i++) {
            float[] q = i == 0 ? new float[centers[0].length] : i % 4 == 1 ? stored.get(r.nextInt(stored.size())) : near(r, centers);
            int k = new int[] {1, 10, 40}[i % 3];
            int ef = new int[] {1, 20, 80, 200}[i % 4];
            String spec = "none";
            LongPredicate allow = null;
            double scanBelow = 0;
            switch (i % 8) {
                case 2, 5 -> { // two ids in three; the second with the scan-first plan, which then scans
                    spec = "ne:3:0";
                    allow = id -> Math.floorMod(id, 3L) != 0;
                    scanBelow = i % 8 == 5 ? 0.8 : 0;
                }
                case 3, 6 -> { // one id in 53: a walk passes its budget or ends short; the second one scans first
                    spec = "eq:53:0";
                    allow = id -> Math.floorMod(id, 53L) == 0;
                    scanBelow = i % 8 == 6 ? 0.2 : 0;
                }
                case 4 -> { // a few named ids, at most ef of them in some searches and more in others
                    Set<Long> some = new LinkedHashSet<>();
                    for (int j = 0; j < 12; j++) some.add(ids.get(r.nextInt(ids.size())));
                    StringJoiner joined = new StringJoiner(";", "set:", "");
                    some.forEach(id -> joined.add(Long.toString(id)));
                    spec = joined.toString();
                    allow = new Allowed(some);
                }
                case 7 -> scanBelow = 0.5; // a threshold without a filter: only the hidden rows can make the plan scan
                default -> { }
            }
            record(q, k, ef, scanBelow, spec, search.run(q, k, allow, ef, scanBelow));
        }
        float[] q = near(r, centers); // more hits asked for than there are rows
        record(q, 5_000, 10, 0, "none", search.run(q, 5_000, null, 10, 0));
    }

    private void record(float[] q, int k, int ef, double scanBelow, String filter, Hit[] hits) {
        StringJoiner query = new StringJoiner(",");
        for (float x : q) query.add(Integer.toHexString(Float.floatToRawIntBits(x)));
        StringJoiner found = new StringJoiner(",");
        for (Hit h : hits) found.add(h.id() + ":" + Integer.toHexString(Float.floatToRawIntBits(h.score())));
        out.print("q\t" + k + "\t" + ef + "\t" + scanBelow + "\t" + filter + "\t" + query + "\t" + found + "\n");
        queries++;
    }
}
