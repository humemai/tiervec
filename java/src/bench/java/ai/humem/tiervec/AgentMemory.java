package ai.humem.tiervec;

import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.time.Instant;
import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;

/**
 * The agent-memory benchmark (docs/AGENT-MEMORY-BENCHMARK.md, issue #159). For every shape it generates a runbook from the seed, writes it
 * to a file, reads the file back, and replays it into every variant. It counts violations, scores recall at every checkpoint, and writes the
 * result files into {@code --out}: {@code result.txt} (one line per fact), {@code results.tsv} (one row per shape and variant),
 * {@code curve.tsv} (recall per checkpoint), and {@code summary.md}; with filtered searches also {@code filtered.tsv} (one row per filter
 * cell), and with restarts {@code restart.tsv} (one row per restart). Nothing is timed. Exit code 0: no failure; 1: a violation that fails
 * the run, a failed arm, or recall below the floor; 2: wrong options.
 *
 * <p>{@code --preset screen} is the quick round for an idea: the small shapes, many variants, and measures that do not depend on timing. It
 * needs the copy of the library that counts distance computations (scripts/instrument_distances.py).
 */
public final class AgentMemory {

    /** the size of a shape. One probe visits every row of a collection, so the large shapes probe only every {@code probeEvery}-th write. */
    private record Shape(String name, int rows, int collections, int queries, int probeEvery) {}

    private static final List<Shape> SHAPES = List.of(
        new Shape("smoke", 3000, 1, 50, 1),
        new Shape("p20", 20, 50, 20, 1),
        new Shape("p200", 200, 20, 20, 1),
        new Shape("p2000", 2000, 5, 40, 1),
        new Shape("a10k", 10_000, 1, 100, 10),
        new Shape("a100k", 100_000, 1, 100, 100),
        new Shape("a30k", 30_000, 1, 100, 100)
    ); // a30k: research only (S24)

    /** the arms of the smoke: the exact scan, the tier (defaults, and small limits that make it seal and merge), and the live graph */
    private static final String SMOKE_VARIANTS =
        "exact exact; tier tier; tier-small tier tailLimit=300 smallLimit=100 maxSegments=3;" +
        " tier-insert tier tailLimit=300 smallLimit=100 maxSegments=3 mergeMode=INSERT; graph-a10 graph graph.alpha=1.0; graph-a12 graph graph.alpha=1.2";

    private static final String SCREEN_VARIANTS = "@java/src/bench/agent-memory-screen.variants";

    private static Map<String, String> defaults(String preset) {
        boolean screen = switch (preset) {
            case "smoke" -> false;
            case "screen" -> true;
            default -> throw new IllegalArgumentException("--preset is smoke or screen");
        };
        Map<String, String> d = new LinkedHashMap<>();
        d.put("preset", preset);
        d.put("shapes", screen ? "p20,p200,p2000,a10k" : "smoke,p20"); // names of SHAPES, separated by ','
        d.put("variants", screen ? SCREEN_VARIANTS : SMOKE_VARIANTS); // 'name arm key=value ...' separated by ';', or @file with one per line
        d.put("seed", "1");
        d.put("dim", screen ? "768" : "64"); // the data of the screen was chosen by the rule of docs/SCREEN-IDEAS.md
        d.put("latent", screen ? "768" : "0"); // the kind of data, see Runbook: 0, or the dimensions that the noise of the rows spans
        d.put("clusters", screen ? "8" : "0"); // the clusters of a collection; 0: one per 20 rows, at least 4 and at most 16
        d.put("mix", screen ? "write" : "read"); // read: 4 searches per written row; write: 1 search per 8 written rows
        d.put("turnover", "3"); // retired row versions per live row
        d.put("checkpoints", "10");
        d.put("filtered", "0"); // filtered searches per search of the runbook
        d.put("filter-queries", "0"); // the queries of a checkpoint that are also scored under every filter cell, at most all of them
        d.put("restarts", "0"); // clean restarts and kills, in turn
        d.put("min-recall", "0"); // the run fails when the mean recall of a checkpoint is below this
        d.put("out", "target/agent-memory/out"); // the directory of the runbooks and the results
        return d;
    }

    private final List<String> lines = new ArrayList<>();
    private final List<String> table = new ArrayList<>();
    private final List<String> curve = new ArrayList<>();
    private final List<String> graphs = new ArrayList<>();
    private final List<String> filtered = new ArrayList<>();
    private final List<String> restarts = new ArrayList<>();
    private final List<String> summary = new ArrayList<>();
    /** the lost rows and the worst queries of each shape and variant (issue #250), also the last columns of results.tsv */
    private final List<String> findable = new ArrayList<>();
    private static final String FINDABILITY = String.join(
        "\t",
        "lostShareFinal",
        "lostShareMax",
        "shareBelow90Max",
        "recallWorst5pctLowest",
        "recallWorst1pctLowest",
        "recallMinQuery"
    );
    private final boolean counted = DistanceCount.active();
    private int failures, selfQueries;
    /** research only, screen S24 (issue #161): the directory of a pool of real vectors (scripts/prep_pool.py), or null for generated data */
    private Path pool;

    private void line(String s) {
        lines.add(s);
        System.out.println(s);
    }

    private void failure(String s) {
        failures++;
        line("FAILURE " + s);
    }

    public static void main(String[] args) throws Exception {
        Map<String, String> o;
        List<Shape> shapes = new ArrayList<>();
        List<MemoryArm.Variant> variants;
        List<Runbook.Params> params = new ArrayList<>();
        double floor;
        int selfQueries = MemoryReplay.SELF_QUERIES;
        Path pool = null;
        try {
            if (args.length % 2 != 0) throw new IllegalArgumentException("options are --key value pairs");
            String preset = "smoke";
            for (int i = 0; i < args.length; i += 2) if (args[i].equals("--preset")) preset = args[i + 1];
            o = defaults(preset);
            for (int i = 0; i < args.length; i += 2) {
                // issue #250: the rows that a checkpoint searches for with their own vector, per collection (0: none). It has a line of its
                // own, SELF-QUERIES, so that the line OPTIONS stays the one of the runs before it.
                // research only (S24): rows and queries from a pool of real vectors; a line of its own, POOL, as for --self-queries
                if (args[i].equals("--pool")) {
                    pool = Path.of(args[i + 1]);
                    continue;
                }
                if (args[i].equals("--self-queries")) {
                    selfQueries = Integer.parseInt(args[i + 1]);
                    if (selfQueries < 0) throw new IllegalArgumentException("--self-queries must be 0 or more");
                    continue;
                }
                if (!args[i].startsWith("--") || !o.containsKey(args[i].substring(2))) {
                    throw new IllegalArgumentException("bad option " + args[i] + " (options are --key value pairs: " + o.keySet() + ")");
                }
                o.put(args[i].substring(2), args[i + 1]);
            }
            for (String name : o.get("shapes").split(",")) {
                Shape shape = SHAPES.stream()
                    .filter(s -> s.name().equals(name.strip()))
                    .findFirst()
                    .orElseThrow(() ->
                        new IllegalArgumentException("unknown shape '" + name + "', the shapes are " + SHAPES.stream().map(Shape::name).toList())
                    );
                if (shapes.contains(shape)) throw new IllegalArgumentException("the shape " + shape.name() + " is named twice");
                shapes.add(shape);
            }
            String text = o.get("variants");
            variants = MemoryArm.Variant.parseAll(text.startsWith("@") ? Files.readString(Path.of(text.substring(1))) : text);
            double searchesPerWrite = switch (o.get("mix")) {
                case "read" -> 4.0;
                case "write" -> 0.125;
                default -> throw new IllegalArgumentException("--mix is read or write");
            };
            int clusters = Integer.parseInt(o.get("clusters"));
            for (Shape s : shapes) {
                params.add(
                    new Runbook.Params(
                        Long.parseLong(o.get("seed")),
                        Integer.parseInt(o.get("dim")),
                        s.rows(),
                        s.collections(),
                        Double.parseDouble(o.get("turnover")),
                        clusters == 0 ? Math.max(4, Math.min(16, s.rows() / 20)) : clusters,
                        searchesPerWrite,
                        Integer.parseInt(o.get("checkpoints")),
                        s.queries(),
                        50,
                        Integer.parseInt(o.get("latent")),
                        Double.parseDouble(o.get("filtered")),
                        Math.min(s.queries(), Integer.parseInt(o.get("filter-queries"))),
                        Integer.parseInt(o.get("restarts"))
                    )
                );
            }
            floor = Double.parseDouble(o.get("min-recall"));
        } catch (IllegalArgumentException | IOException e) {
            System.err.println(e);
            System.exit(2);
            return;
        }
        AgentMemory run = new AgentMemory();
        run.selfQueries = selfQueries;
        run.pool = pool;
        if (o.get("preset").equals("screen") && !run.counted) {
            System.err.println("the screen reports distance computations: compile the copy of the library that scripts/instrument_distances.py makes");
            System.exit(2);
        }
        Path out = Path.of(o.get("out"));
        Files.createDirectories(out);
        run.line("AGENT-MEMORY format=1");
        String commit = Bench.sh("git", "rev-parse", "HEAD");
        String machine =
            "commit=" +
            (commit == null ? "unknown" : commit) +
            " jdk=" +
            System.getProperty("java.runtime.version") +
            " arch=" +
            System.getProperty("os.arch") +
            " kernels=" +
            (Kernels.VECTOR ? "vector" : "scalar") +
            " lanes=" +
            Kern.lanes();
        run.line("RUN started=" + Instant.now() + " " + machine);
        run.line("OPTIONS " + o);
        run.line("SELF-QUERIES perCollection=" + selfQueries + " k=" + MemoryReplay.K + " badRecall=" + MemoryReplay.BAD_RECALL);
        if (pool != null) run.line("POOL dir=" + pool);
        // the columns of issue #250 come after those of the runs before it, so that a column keeps its place
        run.table.add(
            String.join(
                "\t",
                "shape",
                "variant",
                "arm",
                "settings",
                "atomicBatches",
                "violations",
                "writeNotSeen",
                "deletedReturned",
                "oldScore",
                "partOfBatch",
                "tooFewHits",
                "recallFinal",
                "recallLowest",
                "recallChurnMean",
                "distancesPerSearch",
                "quantizedPerSearch",
                "distancesPerRowWritten",
                "rowsBuiltPerRowWritten",
                "rowsRebuiltPerRowWritten",
                "bytesHeldPerRow",
                "heapBytesPerRow",
                FINDABILITY,
                "tailPerSearch"
            )
        );
        run.curve.add(
            String.join(
                "\t",
                "shape",
                "variant",
                "checkpoint",
                "recall",
                "selfQueried",
                "lost",
                "lostShare",
                "shareBelow90",
                "recallWorst5pct",
                "recallWorst1pct",
                "recallMinQuery"
            )
        );
        run.findable.add(String.join("\t", "shape", "variant", FINDABILITY));
        run.graphs.add(String.join("\t", "shape", "variant", "checkpoint", GraphShape.HEADER));
        run.filtered.add(
            String.join(
                "\t",
                "shape",
                "variant",
                "rows",
                "share",
                "searches",
                "meanAllowed",
                "filterShortfall",
                "recallLowest",
                "recallChurnMean",
                "distancesPerSearch"
            )
        );
        run.restarts.add(
            String.join(
                "\t",
                "shape",
                "variant",
                "restart",
                "mode",
                "persists",
                "liveRows",
                "writesReplayed",
                "rowsReloaded",
                "rowsBuilt",
                "distances",
                "recallBefore",
                "recallAfter",
                "violations"
            )
        );
        run.summary.add("## Agent-memory benchmark, preset " + o.get("preset"));
        run.summary.add("");
        String data = pool == null ? "generated data with latent " + o.get("latent") : "real vectors of the pool " + pool.getFileName();
        run.summary.add(
            "Seed " +
                o.get("seed") +
                ", " +
                o.get("dim") +
                " dimensions, " +
                o.get("mix") +
                " mix, " +
                data +
                ". " +
                machine.replace(" ", ", ") +
                ". No timing. A `*` marks an arm without atomic batches, whose batches in part do not fail the run. A `†` marks an arm that does not" +
                " promise `k` ids, whose shorter answers do not fail the run."
        );
        for (int i = 0; i < shapes.size(); i++) run.shape(shapes.get(i), params.get(i), variants, floor, out);
        run.line("SUMMARY status=" + (run.failures == 0 ? "OK" : "FAILED") + " failures=" + run.failures);
        run.section("Filtered searches", run.filtered);
        run.section("Restarts", run.restarts);
        run.section("Lost rows and the worst queries", run.findable);
        run.summary.add("");
        run.summary.add(
            "Lost rows: the share of the live rows that a search with their own vector, without a filter, did not find (`lostShare`, up to " +
                selfQueries +
                " rows per collection and checkpoint). The worst queries: the share of the queries of a checkpoint with recall@10 below " +
                MemoryReplay.BAD_RECALL +
                ", the mean recall of its worst 5% and 1% of queries, and the lowest. Final, highest, or lowest over the checkpoints."
        );
        run.summary.add("");
        run.summary.add(run.failures == 0 ? "No failure." : "**" + run.failures + " failures**, see `result.txt`.");
        Files.write(out.resolve("result.txt"), run.lines);
        Files.write(out.resolve("results.tsv"), run.table);
        Files.write(out.resolve("curve.tsv"), run.curve);
        Files.write(out.resolve("graph.tsv"), run.graphs);
        if (run.filtered.size() > 1) Files.write(out.resolve("filtered.tsv"), run.filtered);
        if (run.restarts.size() > 1) Files.write(out.resolve("restart.tsv"), run.restarts);
        Files.write(out.resolve("summary.md"), run.summary);
        System.exit(run.failures == 0 ? 0 : 1);
    }

    /** the rows of a tab-separated table as a table of the summary; nothing when it has a header only */
    private void section(String title, List<String> rows) {
        if (rows.size() < 2) return;
        summary.add("");
        summary.add("### " + title);
        summary.add("");
        for (int i = 0; i < rows.size(); i++) {
            summary.add("| " + rows.get(i).replace("\t", " | ") + " |");
            if (i == 0) summary.add("|" + "---|".repeat(rows.get(0).split("\t").length));
        }
    }

    private void shape(Shape shape, Runbook.Params params, List<MemoryArm.Variant> variants, double floor, Path out) throws IOException {
        Path file = out.resolve(shape.name() + ".runbook");
        String written;
        Runbook book;
        if (pool == null) {
            written = Runbook.generate(params).write(file);
            Runbook.Read read = Runbook.read(file);
            if (!read.sha256().equals(written)) throw new IOException(file + " changed between the write and the read");
            book = read.runbook();
        } else {
            // research only (S24): the runbook of the pool as screen S23 made it; the file is not kept (at 100,000 rows of the long churn it
            // would hold gigabytes), only the SHA-256 of what it would hold
            RealPool real = new RealPool(pool, params.seed(), 2000);
            Runbook.poolCentres = real.centres();
            book = Runbook.generate(params, real);
            written = book.write(Path.of("/dev/null"));
            line("POOL shape=" + shape.name() + " " + real.describe());
        }
        line("SHAPE name=" + shape.name() + " probeEvery=" + shape.probeEvery() + " runbookSha256=" + written + " " + params.describe());
        summary.add("");
        summary.add("### " + shape.name() + ": " + shape.collections() + " x " + shape.rows() + " rows, runbook `" + written.substring(0, 12) + "`");
        summary.add("");
        MemoryReplay.Answers answers = new MemoryReplay.Answers(book);
        int neighbours = Math.min(MemoryReplay.DIMENSION_NEIGHBOURS, shape.rows() - 1);
        line(
            Bench.f(
                "DATA shape=%s queries=%d intrinsicDimension=%.1f dimensionNeighbours=%d contrast10=%.3f",
                shape.name(),
                answers.queries,
                answers.intrinsicDimension(),
                neighbours,
                answers.contrast()
            )
        );
        summary.add(
            Bench.f(
                "How hard the queries of the checkpoints are: local intrinsic dimension %.1f (from %d neighbours), relative contrast %.3f" +
                    " (mean distance over the distance of the 10th nearest row).",
                answers.intrinsicDimension(),
                neighbours,
                answers.contrast()
            )
        );
        summary.add("");
        summary.add(
            "| Variant | Violations | Batches in part | Recall, lowest | Recall, mean after the load | Recall, final | Distances per search " +
                "| Rows built per row written | Distances per row written | Bytes held per row | Heap bytes per row |"
        );
        summary.add("|---|---|---|---|---|---|---|---|---|---|---|");
        for (MemoryArm.Variant v : variants) {
            String who = "shape=" + shape.name() + " variant=" + v.name();
            try {
                PruneCount.reset();
                MemoryReplay.Result r = MemoryReplay.run(book, answers, () -> v.open(params.dim()), shape.probeEvery(), selfQueries);
                report(shape.name(), who, v, r, floor);
                if (params.extended()) reportOperations(shape.name(), who, v.name(), r);
                pruning(who);
            } catch (RuntimeException | OutOfMemoryError e) {
                e.printStackTrace();
                failure(who + " the replay stopped: " + e);
                summary.add("| " + v.name() + " | the replay stopped | | | | | | | | | |");
            }
        }
    }

    /** what the neighbour selection did in the replay of one variant; no line in a build that does not count, or an arm without graphs */
    private void pruning(String who) {
        for (int s = 0; s < PruneCount.SITES.length; s++) {
            if (PruneCount.count(s, 0) == 0) continue;
            StringBuilder b = new StringBuilder("PRUNE " + who + " site=" + PruneCount.SITES[s]);
            for (int c = 0; c < PruneCount.COUNTS.length; c++) b.append(' ').append(PruneCount.COUNTS[c]).append('=').append(PruneCount.count(s, c));
            line(b.toString());
        }
    }

    /** a count of distances over a number of things, or "-" in a build that does not count */
    private String per(long distances, long things) {
        return counted ? Bench.f("%.1f", (double) distances / things) : "-";
    }

    /** the filtered searches and the restarts of one variant */
    private void reportOperations(String shape, String who, String variant, MemoryReplay.Result r) {
        line(
            "OPERATIONS " +
                who +
                " filteredSearches=" +
                r.filteredSearches +
                " notAllowed=" +
                r.violations.notAllowed() +
                " filterShortfall=" +
                r.violations.filterShortfall() +
                " fullFilteredAnswers=" +
                r.fullFilteredAnswers +
                " restarts=" +
                r.restarts.length +
                " persists=" +
                r.persists
        );
        for (int cell = 0; cell < RowFilter.CELLS; cell++) {
            if (r.cellSearches[cell] == 0) continue;
            RowFilter f = RowFilter.cell(cell, 0);
            String lowest = "-",
                churnMean = "-",
                distances = "-";
            if (r.cellScored[cell] > 0) {
                double min = 1,
                    sum = 0;
                // the mean leaves out the checkpoint that follows the load, as the one of the unfiltered searches does
                int first = r.filteredSum.length == 1 ? 0 : 1;
                for (int i = 0; i < r.filteredSum.length; i++) {
                    min = Math.min(min, r.filteredRecall(i, cell));
                    if (i >= first) sum += r.filteredRecall(i, cell);
                }
                lowest = Bench.f("%.4f", min);
                churnMean = Bench.f("%.4f", sum / (r.filteredSum.length - first));
                distances = per(r.cellDistances[cell], r.cellScored[cell]);
            }
            String searches = String.valueOf(r.cellSearches[cell]),
                allowed = Bench.f("%.1f", (double) r.cellAllowed[cell] / r.cellSearches[cell]);
            String shortfall = String.valueOf(r.cellShort[cell]);
            line(
                "FILTERED " +
                    who +
                    " rows=" +
                    f.rows().key() +
                    " share=" +
                    f.share() +
                    " searches=" +
                    searches +
                    " meanAllowed=" +
                    allowed +
                    " filterShortfall=" +
                    shortfall +
                    " recallLowest=" +
                    lowest +
                    " recallChurnMean=" +
                    churnMean +
                    " distancesPerSearch=" +
                    distances
            );
            filtered.add(
                String.join("\t", shape, variant, f.rows().key(), String.valueOf(f.share()), searches, allowed, shortfall, lowest, churnMean, distances)
            );
        }
        for (int i = 0; i < r.restarts.length; i++) {
            MemoryReplay.Restart x = r.restarts[i];
            String mode = x.kill ? "kill" : "restart",
                distances = counted ? String.valueOf(x.distances) : "-";
            String before = Bench.f("%.4f", x.recallBefore / x.queries),
                after = Bench.f("%.4f", x.recallAfter / x.queries);
            line(
                "RESTART " +
                    who +
                    " n=" +
                    i +
                    " mode=" +
                    mode +
                    " persists=" +
                    r.persists +
                    " liveRows=" +
                    x.liveRows +
                    " writesReplayed=" +
                    x.writesReplayed +
                    " rowsReloaded=" +
                    x.rowsReloaded +
                    " rowsBuilt=" +
                    x.rowsBuilt +
                    " distances=" +
                    distances +
                    " recallBefore=" +
                    before +
                    " recallAfter=" +
                    after +
                    " violations=" +
                    x.violations
            );
            restarts.add(
                String.join(
                    "\t",
                    shape,
                    variant,
                    String.valueOf(i),
                    mode,
                    String.valueOf(r.persists),
                    String.valueOf(x.liveRows),
                    String.valueOf(x.writesReplayed),
                    String.valueOf(x.rowsReloaded),
                    String.valueOf(x.rowsBuilt),
                    distances,
                    before,
                    after,
                    String.valueOf(x.violations)
                )
            );
        }
    }

    private void report(String shape, String who, MemoryArm.Variant v, MemoryReplay.Result r, double floor) {
        line("VARIANT " + who + " arm=" + v.arm() + " atomicBatches=" + r.atomicBatches + " fullAnswers=" + r.fullAnswers + " settings=" + v.describe());
        if (r.about != null) line("ABOUT " + who + " " + r.about);
        if (!r.counters.isEmpty()) {
            StringBuilder own = new StringBuilder("COUNTERS " + who);
            r.counters.forEach((key, value) -> own.append(' ').append(key).append('=').append(value));
            line(own.toString());
        }
        double lostMax = 0,
            belowMax = 0,
            worst5 = 1,
            worst1 = 1,
            minQuery = 1;
        for (int i = 0; i < r.recallSum.length; i++) {
            line(Bench.f("CHECKPOINT %s n=%d recall=%.4f", who, i, r.recall(i)));
            // issue #250: the rows that a search with their own vector did not find, and the worst queries of the checkpoint
            String found = Bench.f(
                "%d\t%d\t%.4f\t%.4f\t%.4f\t%.4f\t%.4f",
                r.selfQueried[i],
                r.lost[i],
                r.lostShare(i),
                r.shareBelow(i, MemoryReplay.BAD_RECALL),
                r.worstRecall(i, 0.05),
                r.worstRecall(i, 0.01),
                r.queryMinRecall(i)
            );
            String[] f = found.split("\t");
            line(
                "FINDABLE " +
                    who +
                    " n=" +
                    i +
                    " selfQueried=" +
                    f[0] +
                    " lost=" +
                    f[1] +
                    " lostShare=" +
                    f[2] +
                    " shareBelow90=" +
                    f[3] +
                    " recallWorst5pct=" +
                    f[4] +
                    " recallWorst1pct=" +
                    f[5] +
                    " recallMinQuery=" +
                    f[6]
            );
            curve.add(Bench.f("%s\t%s\t%d\t%.4f", shape, v.name(), i, r.recall(i)) + "\t" + found);
            if (r.shapes[i].graphs > 0) graphs.add(shape + "\t" + v.name() + "\t" + i + "\t" + r.shapes[i].row());
            lostMax = Math.max(lostMax, r.lostShare(i));
            belowMax = Math.max(belowMax, r.shareBelow(i, MemoryReplay.BAD_RECALL));
            worst5 = Math.min(worst5, r.worstRecall(i, 0.05));
            worst1 = Math.min(worst1, r.worstRecall(i, 0.01));
            minQuery = Math.min(minQuery, r.queryMinRecall(i));
        }
        String findability = Bench.f("%.4f\t%.4f\t%.4f\t%.4f\t%.4f\t%.4f", r.lostShare(r.recallSum.length - 1), lostMax, belowMax, worst5, worst1, minQuery);
        StringBuilder counts = new StringBuilder(),
            cells = new StringBuilder();
        for (Violations.Kind k : Violations.Kind.values()) {
            counts.append(' ').append(k.key).append('=').append(r.violations.count(k));
            cells.append('\t').append(r.violations.count(k));
        }
        long failing = r.violations.failing(r.atomicBatches, r.fullAnswers, r.fullFilteredAnswers);
        String recallFinal = Bench.f("%.4f", r.finalRecall()),
            recallLowest = Bench.f("%.4f", r.lowestRecall());
        String recallChurnMean = Bench.f("%.4f", r.churnMeanRecall());
        String perSearch = per(r.searchDistances, r.checkpointSearches),
            quantized = per(r.searchQuantized, r.checkpointSearches);
        String perWrite = per(r.writeDistances, r.added);
        String built = Bench.f("%.3f", (double) r.rowsBuilt / r.added),
            rebuilt = Bench.f("%.3f", (double) r.rowsRebuilt / r.added);
        String held = Bench.f("%.0f", (double) r.bytesHeld / r.liveRows),
            heap = Bench.f("%.0f", (double) r.heapBytes / r.liveRows);
        line(
            "RESULT " +
                who +
                " violations=" +
                failing +
                counts +
                " added=" +
                r.added +
                " deleted=" +
                r.deleted +
                " batches=" +
                r.batches +
                " searches=" +
                r.searches +
                " probes=" +
                r.probes +
                " recallFinal=" +
                recallFinal +
                " recallLowest=" +
                recallLowest +
                " recallChurnMean=" +
                recallChurnMean +
                " rowsBuiltPerWrite=" +
                built +
                " rowsRebuiltPerWrite=" +
                rebuilt +
                " bytesHeldPerRow=" +
                held +
                " distancesPerSearch=" +
                perSearch +
                " quantizedPerSearch=" +
                quantized +
                " distancesPerRowWritten=" +
                perWrite +
                " heapBytesPerRow=" +
                heap +
                " tailPerSearch=" +
                per(r.searchTail, r.checkpointSearches)
        );
        String[] fa = findability.split("\t");
        line(
            "FINDABILITY " +
                who +
                " lostShareFinal=" +
                fa[0] +
                " lostShareMax=" +
                fa[1] +
                " shareBelow90Max=" +
                fa[2] +
                " recallWorst5pctLowest=" +
                fa[3] +
                " recallWorst1pctLowest=" +
                fa[4] +
                " recallMinQuery=" +
                fa[5]
        );
        findable.add(shape + "\t" + v.name() + "\t" + findability);
        table.add(
            String.join("\t", shape, v.name(), v.arm(), v.describe(), String.valueOf(r.atomicBatches), String.valueOf(failing)) +
                cells +
                "\t" +
                String.join("\t", recallFinal, recallLowest, recallChurnMean, perSearch, quantized, perWrite, built, rebuilt, held, heap) +
                "\t" +
                findability +
                "\t" +
                per(r.searchTail, r.checkpointSearches)
        );
        summary.add(
            "| " +
                String.join(
                    " | ",
                    v.name() + (r.atomicBatches ? "" : " \\*") + (r.fullAnswers ? "" : " †"),
                    String.valueOf(failing),
                    String.valueOf(r.violations.count(Violations.Kind.PART_OF_BATCH)),
                    recallLowest,
                    recallChurnMean,
                    recallFinal,
                    perSearch,
                    built,
                    perWrite,
                    held,
                    heap
                ) +
                " |"
        );
        for (String x : r.violations.examples) line("EXAMPLE " + who + " " + x);
        if (failing > 0) failure(who + " " + failing + " violations");
        for (String x : r.failures) failure(who + " " + x);
        if (r.lowestRecall() < floor) failure(Bench.f("%s recall %.4f is below the floor %.4f", who, r.lowestRecall(), floor));
    }
}
