package ai.humem.tiervec;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertTrue;

import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.HashSet;
import java.util.List;
import java.util.Set;
import java.util.stream.Stream;
import org.junit.jupiter.api.Tag;
import org.junit.jupiter.api.Test;

/**
 * Reads back the conformance set that {@link Conformance} wrote (issue #418, phase 1): every case in {@code conformance/cases} must be a case of
 * the generator, its operation list must be the generator's, its files must have the recorded hashes, the answers of a search of the files
 * (with the operations that come after the open) must be the recorded ones bit for bit, and a case that Rust replays must give the same
 * answers (or the recall bound) when Java replays it from scratch. Runs only in the surefire execution "scalar-twin": the scores in the files
 * are those of the scalar twin kernels.
 */
@Tag("scalar")
class ConformanceTest {

    private static final Path ROOT = Path.of(System.getProperty("tiervec.conformance", "../conformance/cases"));

    /** the lines of a case.tsv, split by tab */
    private record Lines(List<String[]> all) {
        List<String[]> of(String key) {
            return all
                .stream()
                .filter(f -> f[0].equals(key))
                .toList();
        }

        String one(String key) {
            List<String[]> l = of(key);
            assertEquals(1, l.size(), key);
            return l.get(0)[1];
        }
    }

    private static Lines read(Path dir) throws IOException {
        List<String[]> all = new ArrayList<>();
        for (String line : Files.readAllLines(dir.resolve("case.tsv"))) all.add(line.split("\t", -1));
        return new Lines(all);
    }

    @Test
    void everyCaseReadsBackAndReplays() throws Exception {
        assertEquals(0, Kern.lanes(), "this class needs -Dai.humem.tiervec.scalar=true, which the scalar-twin surefire execution sets");
        Set<String> found = new HashSet<>();
        try (Stream<Path> s = Files.list(ROOT)) {
            s.filter(Files::isDirectory).forEach(p -> found.add(p.getFileName().toString()));
        }
        Set<String> expected = new HashSet<>();
        int searches = 0;
        for (Conformance.Case c : Conformance.cases()) {
            expected.add(c.name);
            searches += check(c, ROOT.resolve(c.name));
        }
        assertEquals(expected, found, "the directories of conformance/cases and the cases of Conformance");
        assertTrue(searches > 300, "too few searches: " + searches);
    }

    private static int check(Conformance.Case c, Path dir) throws Exception {
        Lines t = read(dir);
        assertEquals(Integer.toString(Conformance.FORMAT), t.one("conformance"), c.name);
        assertEquals(c.name, t.one("case"));
        assertEquals(c.row, t.one("row"), c.name);
        assertEquals("0", t.one("lanes"), c.name);
        assertTrue(t.one(Conformance.COMMIT_KEY).length() > 0, c.name);
        assertEquals(
            c.ops,
            t
                .of("op")
                .stream()
                .map(f -> f[1])
                .toList(),
            c.name + ": operation list"
        );
        assertEquals(
            c.after,
            t
                .of("after")
                .stream()
                .map(f -> f[1])
                .toList(),
            c.name + ": operations after the open"
        );

        // the files are the recorded ones, and no other
        Path index = dir.resolve("index");
        List<String> recorded = new ArrayList<>();
        for (String[] f : t.of("file")) {
            recorded.add(f[1]);
            Path p = index.resolve(f[1]);
            assertEquals(Long.parseLong(f[2]), Files.size(p), c.name + " " + f[1]);
            assertEquals(f[3], Conformance.sha256(p), c.name + " " + f[1]);
        }
        assertEquals(
            recorded,
            Conformance.files(index)
                .stream()
                .map(p -> p.getFileName().toString())
                .toList(),
            c.name + ": files"
        );

        List<String[]> exact = t.of("exact");
        Path work = Files.createTempDirectory("conformance-test-" + c.name);
        try {
            // 1. the golden files, opened, and the operations that come after the open
            Conformance.Run run;
            if (c.kind.equals("flat")) {
                run = new Conformance.Run(c, null);
                run.play(c.ops);
            } else {
                Conformance.copy(index, work);
                run = new Conformance.Run(c, work);
                run.tier.close();
                run.tier = TieredIndex.open(work, Conformance.config(c, false));
                run.settle();
                assertEquals(Integer.parseInt(t.one("segments")), run.tier.segmentCount(), c.name + ": segments");
                // the rows that are live at the golden state: replay the operation list on a model that holds ids only
                run.live.putAll(liveRows(c));
                run.play(c.after);
                assertEquals(run.live.size(), run.tier.size(), c.name + ": size");
            }
            try (run) {
                assertEquals(Integer.parseInt(t.one("rows")), run.live.size(), c.name + ": rows");
                for (Conformance.Query q : Conformance.queries(c, run.live)) {
                    String[] e = exact.get(0);
                    exact = exact.subList(1, exact.size());
                    assertEquals(
                        q.k() + "\t" + q.ef() + "\t" + q.scanBelow() + "\t" + q.filter() + "\t" + q.index(),
                        String.join("\t", e[1], e[2], e[3], e[4], e[5]),
                        c.name + ": query"
                    );
                    assertEquals(e[6], Conformance.shown(run.search(q)), c.name + " " + String.join(" ", e[1], e[2], e[3], e[4], e[5]));
                }
            }
            // 2. replayed from scratch
            if (c.replay != Conformance.Replay.NONE) replay(c, t, work);
        } finally {
            Conformance.deleteTree(work);
        }
        return t.of("exact").size();
    }

    /** the live rows after the operations before the golden checkpoint, by a model: id to seed */
    private static java.util.Map<Long, Long> liveRows(Conformance.Case c) {
        java.util.Map<Long, Long> live = new java.util.LinkedHashMap<>();
        for (String op : c.ops) model(live, op);
        return live;
    }

    static void model(java.util.Map<Long, Long> live, String op) {
        String[] w = op.split(" ");
        switch (w[0]) {
            case "add" -> {
                for (int i = 0; i < Integer.parseInt(w[2]); i++) live.put(Long.parseLong(w[1]) + i * Long.parseLong(w[3]), Long.parseLong(w[4]));
            }
            case "delete" -> {
                for (int i = 0; i < Integer.parseInt(w[2]); i++) live.remove(Long.parseLong(w[1]) + i * Long.parseLong(w[3]));
            }
            case "apply" -> {
                for (int i = 0; i < Integer.parseInt(w[2]); i++) live.put(Long.parseLong(w[1]) + i * Long.parseLong(w[3]), Long.parseLong(w[4]));
                for (int i = 0; i < Integer.parseInt(w[7]); i++) live.remove(Long.parseLong(w[6]) + i * Long.parseLong(w[8]));
            }
            default -> {
            }
        }
    }

    private static void replay(Conformance.Case c, Lines t, Path work) throws Exception {
        Path dir = work.resolve("replay");
        try (Conformance.Run run = new Conformance.Run(c, dir)) {
            run.play(c.ops);
            List<String[]> exact = t.of("exact");
            List<String[]> bound = t.of("bound");
            List<Conformance.Query> queries = Conformance.queries(c, run.live);
            for (int i = 0; i < queries.size(); i++) {
                Conformance.Query q = queries.get(i);
                Hit[] hits = run.search(q);
                if (c.replay == Conformance.Replay.EXACT) {
                    assertEquals(exact.get(i)[6], Conformance.shown(hits), c.name + ": replay, query " + i);
                } else {
                    String[] b = bound.get(i);
                    Set<String> truth = new HashSet<>(List.of(b[7].isEmpty() ? new String[0] : b[7].split(",")));
                    long hit = java.util.Arrays.stream(hits)
                        .filter(h -> truth.contains(Long.toString(h.id())))
                        .count();
                    double recall = truth.isEmpty() ? 1.0 : (double) hit / truth.size();
                    assertTrue(recall >= Double.parseDouble(b[6]), c.name + ": replay, query " + i + " recall " + recall);
                }
            }
        }
    }
}
