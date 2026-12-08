package ai.humem.tiervec;

import java.io.IOException;
import java.io.PrintWriter;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.List;
import java.util.stream.Stream;

/**
 * The Java half of the cross test on whole directories (phase 4 of {@code docs/RUST-PARITY.md}, issue #434); the Rust half is
 * {@code rust/tests/dir_interop.rs}, and {@code rust/README.md} says how CI runs them. Each folder {@code root/<case>} holds
 * {@code spec.tsv} (dimension and metric), {@code queries.tsv}, {@code ops-a.tsv} and {@code ops-b.tsv}.
 *
 * <p>Mode {@code first}: Java writes the directory {@code java-first} by the operations of {@code ops-a} and a checkpoint, and records its
 * answers in {@code ans-java-a.tsv}; Java opens the directory {@code rust-first} that Rust wrote, records its answers in
 * {@code ans-java-open.tsv}, goes on with the operations of {@code ops-b} (a checkpoint ends them) and records its answers in
 * {@code ans-java-b.tsv}. Mode {@code final}: Java opens {@code java-first}, which Rust has gone on with and checkpointed, and records its answers
 * in {@code ans-java-after-rust.tsv}. Rust compares ids and score bits. {@code lanes.tsv} says which summation order the JVM has.
 *
 * <p>Operations, tab separated: {@code add <id> <hex bits of the floats, comma separated>}, {@code delete <id>}, {@code seal},
 * {@code checkpoint}. A query: {@code q <k> <ef> <hex bits>}.
 */
public final class RustDirInterop {
    private RustDirInterop() {}

    private static float[] floats(String hex) {
        String[] h = hex.split(",");
        float[] v = new float[h.length];
        for (int i = 0; i < v.length; i++) v[i] = Float.intBitsToFloat((int) Long.parseLong(h[i], 16));
        return v;
    }

    private static void ops(TieredIndex t, Path dir, Path file) throws IOException {
        for (String line : Files.readAllLines(file)) {
            String[] f = line.split("\t");
            switch (f[0]) {
                case "add" -> t.add(Long.parseLong(f[1]), floats(f[2]));
                case "delete" -> t.delete(Long.parseLong(f[1]));
                case "seal" -> t.sealNow();
                case "merge" -> t.mergeNow();
                case "checkpoint" -> t.checkpoint(dir);
                default -> throw new IllegalArgumentException("operation " + line);
            }
        }
    }

    private static void answers(TieredIndex t, Path queries, Path out) throws IOException {
        List<String> lines = new ArrayList<>();
        for (String line : Files.readAllLines(queries)) {
            String[] f = line.split("\t");
            Hit[] found = t.search(floats(f[3]), Integer.parseInt(f[1]), null, Integer.parseInt(f[2]));
            List<String> shown = new ArrayList<>();
            for (Hit h : found) shown.add(h.id() + ":" + Integer.toHexString(Float.floatToRawIntBits(h.score())));
            lines.add(String.join(",", shown));
        }
        lines.add(""); // the file ends with a newline
        Files.writeString(out, String.join("\n", lines));
    }

    public static void main(String[] args) throws IOException {
        Path root = Path.of(args[0]);
        boolean last = args.length > 1 && args[1].equals("final");
        try (PrintWriter w = new PrintWriter(Files.newBufferedWriter(root.resolve("lanes.tsv")))) {
            w.print("lanes\t" + Kern.lanes() + "\n");
        }
        List<Path> cases;
        try (Stream<Path> s = Files.list(root)) {
            cases = s.filter(Files::isDirectory).sorted().toList();
        }
        for (Path c : cases) {
            Path q = c.resolve("queries.tsv");
            TieredIndex.Config cfg = TieredIndex.Config.defaults();
            // a case whose name ends in -mapped runs with vectorStorage MAPPED (phase 5b, #440): see CASES in the Rust half
            if (c.getFileName().toString().endsWith("-mapped")) cfg = cfg.withVectorStorage(TieredIndex.VectorStorage.MAPPED);
            // -compact is the compact layout (#449): MAPPED and graph.sq8, SQ8 codes on the heap and fp32 mapped
            if (c.getFileName().toString().contains("-compact"))
                cfg = cfg.withVectorStorage(TieredIndex.VectorStorage.MAPPED).withGraph(cfg.graph().withSq8(true));
            // -insert is mergeMode INSERT (#446)
            if (c.getFileName().toString().contains("-insert")) cfg = cfg.withMergeMode(TieredIndex.MergeMode.INSERT);
            if (last) {
                try (TieredIndex t = TieredIndex.open(c.resolve("java-first"), cfg)) {
                    answers(t, q, c.resolve("ans-java-after-rust.tsv"));
                }
                continue;
            }
            List<String> spec = Files.readAllLines(c.resolve("spec.tsv"));
            int dim = Integer.parseInt(spec.get(0).split("\t")[1]);
            Metric metric = Metric.valueOf(spec.get(1).split("\t")[1]);
            Path first = c.resolve("java-first");
            try (TieredIndex t = new TieredIndex(dim, metric, cfg)) {
                ops(t, first, c.resolve("ops-a.tsv"));
                answers(t, q, c.resolve("ans-java-a.tsv"));
            }
            Path theirs = c.resolve("rust-first");
            try (TieredIndex t = TieredIndex.open(theirs, cfg)) {
                answers(t, q, c.resolve("ans-java-open.tsv"));
                ops(t, theirs, c.resolve("ops-b.tsv"));
                answers(t, q, c.resolve("ans-java-b.tsv"));
            }
        }
        System.out.println("RustDirInterop: " + cases.size() + " cases, " + Kern.lanes() + " float lanes (0: scalar twins)");
    }
}
