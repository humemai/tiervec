package ai.humem.tiervec;

import java.io.IOException;
import java.io.PrintWriter;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.List;
import java.util.function.LongPredicate;

/**
 * The Java half of the cross test of the IVF index of the Rust build (phase 7 of docs/RUST-PARITY.md). Java has no file for an IVF index, so
 * the test is a reproduction: Java builds indexes from fixed operation lists (a bulk build with {@link IvfIndex#fromVectors}, and adds and
 * deletes with the training that the index starts itself), and records in {@code <root>/expected.tsv} the number of lists, the size of every
 * list, and what its searches returned, score bits included. The Rust test {@code rust/tests/ivf_interop.rs} runs the same operations and must
 * give the same lists (so the same centroids and the same assignment: {@code java.util.Random}, the k-means++ draw and the Lloyd sums are
 * the same) and the same answers. Not part of the library; Maven does not compile it.
 */
public final class RustIvfInterop {
    private static final long QSEED = 11;
    private static final int QUERIES = 10;

    private RustIvfInterop() {}

    private static long mix(long z) {
        z += 0x9E3779B97F4A7C15L;
        z = (z ^ (z >>> 30)) * 0xBF58476D1CE4E5B9L;
        z = (z ^ (z >>> 27)) * 0x94D049BB133111EBL;
        return z ^ (z >>> 31);
    }

    static float[] vec(long seed, long id, int dim) {
        float[] v = new float[dim];
        long x = (seed << 32) + id;
        for (int i = 0; i < dim; i++) {
            x = mix(x);
            v[i] = ((x >>> 40) - (1 << 23)) / (float) (1 << 23);
        }
        return v;
    }

    private static IvfIndex.Params params(String quant, int overlap, int nlist, int trainAt, long seed) {
        IvfIndex.Params p = new IvfIndex.Params();
        p.quant = Quant.valueOf(quant);
        p.overlap = overlap;
        p.nlist = nlist;
        p.trainAt = trainAt;
        p.seed = seed;
        p.threads = 2;
        return p;
    }

    private record Spec(String name, int dim, Metric metric, String quant, int overlap, int nlist, int trainAt, long seed, String kind) {}

    static List<Spec> specs() {
        List<Spec> out = new ArrayList<>();
        for (Metric m : Metric.values()) {
            for (String q : new String[] {"NONE", "SQ8"}) {
                out.add(new Spec("bulk-" + q + "-" + m, 24, m, q, 1, 0, 1000, 42, "bulk"));
                out.add(new Spec("overlap-" + q + "-" + m, 24, m, q, 2, 30, 1000, 7, "bulk"));
                out.add(new Spec("grown-" + q + "-" + m, 17, m, q, 1, 0, 700, 3, "grown"));
                out.add(new Spec("churn-" + q + "-" + m, 17, m, q, 2, 0, 500, 5, "churn"));
            }
        }
        return out;
    }

    static IvfIndex build(Spec s) {
        IvfIndex.Params p = params(s.quant(), s.overlap(), s.nlist(), s.trainAt(), s.seed());
        switch (s.kind()) {
            case "bulk": {
                int n = 2500;
                long[] ids = new long[n];
                float[] flat = new float[n * s.dim()];
                for (int i = 0; i < n; i++) {
                    ids[i] = i;
                    System.arraycopy(vec(1, i, s.dim()), 0, flat, i * s.dim(), s.dim());
                }
                return IvfIndex.fromVectors(ids, flat, s.dim(), s.metric(), p);
            }
            case "grown": {
                IvfIndex x = new IvfIndex(s.dim(), s.metric(), p);
                for (long id = 0; id < 1500; id++) x.add(id, vec(1, id, s.dim())); // trains at 700, then adds into the lists
                for (long id = 0; id < 1500; id += 9) x.delete(id);
                return x;
            }
            default: {
                IvfIndex x = new IvfIndex(s.dim(), s.metric(), p);
                for (long id = 0; id < 1200; id++) x.add(id, vec(1, id, s.dim()));
                for (long id = 0; id < 1200; id += 5) x.delete(id);
                for (long id = 1; id < 1200; id += 13) x.add(id, vec(2, id, s.dim())); // replaces
                x.compact();
                x.retrain();
                for (long id = 1200; id < 1500; id++) x.add(id, vec(1, id, s.dim()));
                return x;
            }
        }
    }

    private static String shown(Hit[] hits) {
        StringBuilder b = new StringBuilder();
        for (Hit h : hits) {
            if (b.length() > 0) b.append(',');
            b.append(h.id()).append(':').append(Integer.toHexString(Float.floatToRawIntBits(h.score())));
        }
        return b.toString();
    }

    private static LongPredicate filter(String spec) {
        if (spec.equals("none")) return null;
        String[] p = spec.split(":");
        long m = Long.parseLong(p[1]), r = Long.parseLong(p[2]);
        return id -> Math.floorMod(id, m) == r;
    }

    public static void main(String[] args) throws IOException {
        Path root = Path.of(args[0]);
        Files.createDirectories(root);
        try (PrintWriter out = new PrintWriter(Files.newBufferedWriter(root.resolve("expected.tsv")))) {
            out.print("lanes\t" + Kern.lanes() + "\n");
            for (Spec s : specs()) {
                IvfIndex x = build(s);
                StringBuilder sizes = new StringBuilder();
                for (int n : x.listSizes()) sizes.append(sizes.length() > 0 ? "," : "").append(n);
                out.print("case\t" + s.name() + "\t" + x.nlist() + "\t" + x.size() + "\t" + sizes + "\n");
                for (int q = 0; q < QUERIES; q++) {
                    for (int k : new int[] {1, 10, 40}) {
                        for (String flt : new String[] {"none", "eq:3:1"}) {
                            for (int np : new int[] {0, 3}) {
                                Hit[] hits = x.search(vec(QSEED, q, s.dim()), k, filter(flt), np);
                                out.print("q\t" + k + "\t" + flt + "\t" + np + "\t" + q + "\t" + shown(hits) + "\n");
                            }
                        }
                    }
                }
            }
        }
    }
}
