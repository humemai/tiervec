package ai.humem.tiervec;

import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.io.PrintWriter;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.List;
import java.util.function.LongPredicate;

/**
 * The Java half of the cross test of the flat index of the Rust build (phase 7 of docs/RUST-PARITY.md). Two modes:
 * <ul>
 * <li>{@code write <root>}: builds flat indexes (every metric; no codes, SQ8 with each of the four kernels, binary codes), writes them with
 * {@link FlatIndex#serialize} to {@code <root>/java/*.flat}, and records in {@code <root>/java/expected.tsv} what their searches returned,
 * score bits included. The Rust test reads the files and must give the same answers, and write the same bytes when it saves them again.</li>
 * <li>{@code check <root>}: reads the files that Rust wrote in {@code <root>/rust} with {@link FlatIndex#load}, searches them, and compares
 * with the answers that Rust recorded in {@code <root>/rust/expected.tsv}; saving what it loaded must give the same bytes.</li>
 * </ul>
 * Not part of the library: Maven does not compile it ({@code rust/README.md}, the job {@code rust} of the workflow).
 */
public final class RustFlatInterop {
    private static final int ROWS = 700;
    private static final int QUERIES = 12;
    private static final long QSEED = 7;

    private RustFlatInterop() {}

    private record Spec(String name, int dim, Metric metric, Quant quant, Sq8Kernel sq8) {}

    static List<Spec> specs() {
        List<Spec> out = new ArrayList<>();
        for (Metric m : Metric.values()) {
            out.add(new Spec("none-" + m, 37, m, Quant.NONE, Sq8Kernel.DEFAULT));
            for (Sq8Kernel k : Sq8Kernel.values()) out.add(new Spec("sq8-" + k + "-" + m, 37, m, Quant.SQ8, k));
            out.add(new Spec("binary-" + m, 130, m, Quant.BINARY, Sq8Kernel.DEFAULT));
        }
        return out;
    }

    private static long mix(long z) {
        z += 0x9E3779B97F4A7C15L;
        z = (z ^ (z >>> 30)) * 0xBF58476D1CE4E5B9L;
        z = (z ^ (z >>> 27)) * 0x94D049BB133111EBL;
        return z ^ (z >>> 31);
    }

    /** the vector of the conformance set: a pure function of a seed and an id */
    static float[] vec(long seed, long id, int dim) {
        float[] v = new float[dim];
        long x = (seed << 32) + id;
        for (int i = 0; i < dim; i++) {
            x = mix(x);
            v[i] = ((x >>> 40) - (1 << 23)) / (float) (1 << 23);
        }
        return v;
    }

    private static FlatIndex build(Spec s) {
        FlatIndex f = new FlatIndex(s.dim(), s.metric(), s.quant(), 0, s.sq8());
        for (long id = 0; id < ROWS; id++) f.add(id, vec(1, id, s.dim()));
        for (long id = 0; id < ROWS; id++) if (id % 11 == 7) f.delete(id);
        for (long id = 3; id < 13; id++) f.add(id, vec(2, id, s.dim())); // replaces, and re-adds of a deleted id
        return f;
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

    private static final int[] KS = {1, 10, 60};
    private static final String[] FILTERS = {"none", "eq:3:1"};

    public static void main(String[] args) throws Exception {
        Path root = Path.of(args[1]);
        if (args[0].equals("write")) write(root.resolve("java"));
        else if (args[0].equals("check")) check(root.resolve("rust"));
        else throw new IllegalArgumentException(args[0]);
    }

    private static void write(Path dir) throws IOException {
        Files.createDirectories(dir);
        try (PrintWriter out = new PrintWriter(Files.newBufferedWriter(dir.resolve("expected.tsv")))) {
            out.print("lanes\t" + Kern.lanes() + "\n");
            for (Spec s : specs()) {
                FlatIndex f = build(s);
                String file = s.name() + ".flat";
                try (OutputStream os = Files.newOutputStream(dir.resolve(file))) {
                    f.serialize(os);
                }
                out.print("case\t" + s.name() + "\t" + file + "\n");
                for (int q = 0; q < QUERIES; q++) {
                    for (int k : KS) {
                        for (String flt : FILTERS) {
                            Hit[] hits = f.search(vec(QSEED, q, s.dim()), k, filter(flt));
                            out.print("q\t" + k + "\t" + flt + "\t" + q + "\t" + shown(hits) + "\n");
                        }
                    }
                }
            }
        }
    }

    private static long[] parse(String answer) {
        if (answer.isEmpty()) return new long[0];
        String[] hits = answer.split(",");
        long[] out = new long[hits.length * 2];
        for (int i = 0; i < hits.length; i++) {
            String[] h = hits[i].split(":");
            out[2 * i] = Long.parseLong(h[0]);
            out[2 * i + 1] = Long.parseLong(h[1], 16);
        }
        return out;
    }

    private static boolean close(long a, long b) {
        double x = Float.intBitsToFloat((int) a), y = Float.intBitsToFloat((int) b);
        return Math.abs(x - y) <= 1e-6 * Math.max(Math.max(Math.abs(x), Math.abs(y)), 1e-30);
    }

    /** the answers are equal to the bit; in a vector JVM a cosine score may differ in the last bit (1e-6 relative) */
    private static boolean same(String got, String want, boolean vectorJvm, Metric metric, boolean unused) {
        if (got.equals(want)) return true;
        if (!vectorJvm || metric != Metric.COSINE) return false;
        long[] g = parse(got), w = parse(want);
        if (g.length != w.length) return false;
        for (int i = 0; i < g.length; i += 2) if (g[i] != w[i] || !close(g[i + 1], w[i + 1])) return false;
        return true;
    }

    private static void check(Path dir) throws IOException {
        List<String> lines = Files.readAllLines(dir.resolve("expected.tsv"));
        FlatIndex f = null;
        int dim = 0, cases = 0, searches = 0, lanes = 0;
        for (String line : lines) {
            String[] p = line.split("\t", -1);
            if (p[0].equals("lanes")) {
                lanes = Integer.parseInt(p[1]);
            } else if (p[0].equals("case")) {
                Path file = dir.resolve(p[2]);
                byte[] bytes = Files.readAllBytes(file);
                try (InputStream is = Files.newInputStream(file)) {
                    f = FlatIndex.load(is);
                }
                java.io.ByteArrayOutputStream again = new java.io.ByteArrayOutputStream();
                f.serialize(again);
                if (!Arrays.equals(again.toByteArray(), bytes)) throw new IllegalStateException(p[1] + ": saving what Java loaded gives other bytes");
                dim = f.dim();
                cases++;
            } else if (p[0].equals("q")) {
                int k = Integer.parseInt(p[1]);
                Hit[] hits = f.search(vec(QSEED, Integer.parseInt(p[3]), dim), k, filter(p[2]));
                String got = shown(hits);
                if (!same(got, p[4], lanes != 0, f.metric(), p[1].isEmpty())) throw new IllegalStateException("query " + line + "\nJava: " + got);
                searches++;
            }
        }
        System.out.println("Java read " + cases + " files of Rust and gave the answers of Rust on " + searches + " searches");
    }
}
