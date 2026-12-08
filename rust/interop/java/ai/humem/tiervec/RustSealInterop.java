package ai.humem.tiervec;

import java.io.IOException;
import java.io.PrintWriter;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.List;
import java.util.function.LongPredicate;

/**
 * The Java half of the test in which Rust writes and Java reads (phase 3 of {@code docs/RUST-PARITY.md}, issue #71). The Rust test
 * {@code rust/tests/seal_interop.rs} builds tiers, seals them, and writes the segment files with {@code Segment::write}, with the searches
 * to run in {@code cases.tsv}. This opens each file with {@code SealedGraph.load}, which checks every section's CRC32C, runs the searches,
 * and writes what they returned, score bits included, to {@code answers.tsv}; the Rust test reads the same file with its own reader, searches,
 * and compares. It is not part of the library; {@code rust/README.md} says how to run both halves.
 *
 * <p>Lines of {@code cases.tsv}, tab separated: {@code case <file>}; {@code q <k> <ef> <scanBelow> <filter> <query>} for the case above it, the
 * query as the hex of the bits of its floats separated by commas, the filter {@code none} or {@code eq:<m>:<r>}.
 */
public final class RustSealInterop {
    private RustSealInterop() {}

    private static LongPredicate filter(String spec) {
        if (spec.equals("none")) return null;
        String[] p = spec.split(":");
        if (!p[0].equals("eq")) throw new IllegalArgumentException("filter " + spec);
        long m = Long.parseLong(p[1]), r = Long.parseLong(p[2]);
        return id -> Math.floorMod(id, m) == r;
    }

    public static void main(String[] args) throws IOException {
        Path root = Path.of(args[0]);
        List<String> lines = Files.readAllLines(root.resolve("cases.tsv"));
        SealedGraph graph = null;
        int cases = 0, queries = 0, hits = 0;
        try (PrintWriter out = new PrintWriter(Files.newBufferedWriter(root.resolve("answers.tsv")))) {
            out.print("lanes\t" + Kern.lanes() + "\n");
            for (String line : lines) {
                String[] f = line.split("\t");
                if (f[0].equals("case")) {
                    graph = SealedGraph.load(root.resolve(f[1]));
                    cases++;
                    out.print("case\t" + f[1] + "\t" + graph.size() + "\n");
                } else if (f[0].equals("q")) {
                    String[] hex = f[5].split(",");
                    float[] q = new float[hex.length];
                    for (int i = 0; i < q.length; i++) q[i] = Float.intBitsToFloat((int) Long.parseLong(hex[i], 16));
                    Hit[] found = graph.search(q, Integer.parseInt(f[1]), filter(f[4]), Integer.parseInt(f[2]), Double.parseDouble(f[3]));
                    List<String> shown = new ArrayList<>();
                    for (Hit h : found) shown.add(h.id() + ":" + Integer.toHexString(Float.floatToRawIntBits(h.score())));
                    out.print("a\t" + String.join(",", shown) + "\n");
                    queries++;
                    hits += found.length;
                } else {
                    throw new IllegalArgumentException("line " + line);
                }
            }
            if (out.checkError()) throw new IOException("could not write answers.tsv");
        }
        System.out.println("RustSealInterop: " + cases + " segment files opened, " + queries + " searches, " + hits + " hits, " + Kern.lanes() + " float lanes (0: scalar twins)");
    }
}
