package ai.humem.tiervec;

import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.HashMap;
import java.util.HashSet;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.concurrent.atomic.AtomicLong;
import java.util.function.LongPredicate;

/**
 * The tests of the agent-memory benchmark's own parts (issue #159): the runbook, the exact answers and the violation counters. Maven does not
 * compile java/src/bench, so the CI job "bench smoke" compiles and runs this program. It prints each check that fails and exits with code 1 when
 * one did.
 */
public final class AgentMemorySelfCheck {
    private static int checks, failures;

    private static void check(boolean ok, String what) {
        checks++;
        if (!ok) {
            failures++;
            System.out.println("SELFCHECK-FAILURE " + what);
        }
    }

    public static void main(String[] args) throws Exception {
        exactAnswersKnown();
        runbookFile();
        runbookWorkload();
        difficulty();
        violationCounters();
        replayWithFaultyArms();
        variants();
        graphShapes();
        selectionCounts();
        rowFilters();
        operationsInTheRunbook();
        replayOfFiltersAndRestarts();
        lostRowsAndWorstQueries();
        System.out.println("SELFCHECK-SUMMARY checks=" + checks + " failures=" + failures);
        System.exit(failures == 0 && checks > 0 ? 0 : 1);
    }

    // ---- filtered searches and restarts ----

    /** six rows, two at each of three centres: the allowed sets and what a filtered answer is counted for, with known answers */
    private static void rowFilters() {
        float[][] centres = {at(0), at(90), at(180)};
        LiveRows live = new LiveRows();
        double[] angles = {1, 5, 85, 95, 175, 182};
        for (int i = 0; i < angles.length; i++) live.apply(create(i + 1, angles[i]));
        RowFilter.Clusters clusters = new RowFilter.Clusters(centres);
        float[] q = at(10);
        long[] near = new RowFilter(RowFilter.Rows.NEAR, 0.5, 7).allowed(live, q, clusters);
        check(
                near.length == 3 && near[0] == 1 && near[1] == 2 && (near[2] == 3 || near[2] == 4),
                "near takes the query's cluster, then the next: " + Arrays.toString(near));
        long[] far = new RowFilter(RowFilter.Rows.FAR, 0.5, 7).allowed(live, q, clusters);
        check(
                far.length == 3 && far[1] == 5 && far[2] == 6 && (far[0] == 3 || far[0] == 4),
                "far takes the farthest cluster first: " + Arrays.toString(far));
        RowFilter random = new RowFilter(RowFilter.Rows.RANDOM, 0.5, 7);
        check(
                random.allowed(live, q, clusters).length == 3
                        && Arrays.equals(random.allowed(live, q, clusters), random.allowed(live, at(120), clusters)),
                "a random set does not depend on the query");
        check(
                new RowFilter(RowFilter.Rows.RANDOM, 0.001, 7).count(20) == 1
                        && random.count(0) == 0
                        && random.count(3000) == 1500,
                "the number of allowed rows");
        check(random.allowed(new LiveRows(), q, clusters).length == 0, "no row, no allowed row");
        for (int cell = 0; cell < RowFilter.CELLS; cell++)
            check(RowFilter.cell(cell, 1).cell() == cell, "the cell " + cell);
        LiveRows.Top top = live.top(q, 10, far);
        check(
                top.ids().length == 3 && top.ids()[0] == far[0],
                "the exact answer among the allowed rows: " + Arrays.toString(top.ids()));
        Violations v = new Violations();
        Hit[] right = {
            new Hit(1, (float) LiveRows.cosine(q, live.vector(1))),
            new Hit(2, (float) LiveRows.cosine(q, live.vector(2)))
        };
        check(
                !v.filteredAnswer(live, q, right, new long[] {1, 2}, 10, "right") && v.total() == 0,
                "a full filtered answer counts nothing");
        check(
                v.filteredAnswer(live, q, right, new long[] {1, 3}, 10, "wrong")
                        && v.notAllowed() == 1
                        && v.filterShortfall() == 1,
                "an id outside the filter and a short answer: " + v.examples);
        check(
                v.failing(true, true, false) == 1 && v.failing(true, true, true) == 2,
                "a short filtered answer fails only an arm that promises k");
    }

    private static Runbook.Params operations(double filtered, int filterQueries, int restarts) {
        return new Runbook.Params(11, 8, 100, 2, 2.0, 4, 0.5, 3, 5, 8, 0, filtered, filterQueries, restarts);
    }

    private static void operationsInTheRunbook() throws IOException {
        Path dir = Files.createTempDirectory("runbook-operations");
        Path plain = dir.resolve("plain.rb"), full = dir.resolve("full.rb");
        Runbook base = Runbook.generate(operations(0, 0, 0)), with = Runbook.generate(operations(0.5, 3, 4));
        base.write(plain);
        String sha = with.write(full);
        check(
                Files.readAllBytes(plain)[7] == 2 && Files.readAllBytes(full)[7] == 3,
                "format 2 without the new operations, format 3 with them");
        Runbook.Read read = Runbook.read(full);
        check(
                read.sha256().equals(sha) && read.runbook().params.equals(with.params),
                "a runbook of format 3 is read back");
        for (int c = 0; c < base.collections.size(); c++) {
            List<Runbook.Op> a = base.collections.get(c),
                    b = with.collections.get(c),
                    again = read.runbook().collections.get(c);
            boolean equal = again.size() == b.size();
            for (int i = 0; equal && i < b.size(); i++)
                equal = same(b.get(i), again.get(i))
                        && java.util.Objects.equals(
                                b.get(i).filter(), again.get(i).filter());
            check(equal, "the operations that are read are those that were written");
            List<Runbook.Op> rest = b.stream()
                    .filter(op -> op.kind().ordinal() <= Runbook.Kind.CHECKPOINT.ordinal())
                    .toList();
            boolean unchanged = rest.size() == a.size();
            for (int i = 0; unchanged && i < a.size(); i++) unchanged = same(a.get(i), rest.get(i));
            check(unchanged, "the new operations change no row, write, search, or query");
            List<Runbook.Kind> stops = b.stream()
                    .map(Runbook.Op::kind)
                    .filter(k -> k.ordinal() >= Runbook.Kind.PERSIST.ordinal())
                    .toList();
            check(
                    stops.equals(List.of(
                            Runbook.Kind.RESTART,
                            Runbook.Kind.PERSIST,
                            Runbook.Kind.KILL,
                            Runbook.Kind.RESTART,
                            Runbook.Kind.PERSIST,
                            Runbook.Kind.KILL)),
                    "restarts and kills in turn: " + stops);
            long searches =
                    a.stream().filter(op -> op.kind() == Runbook.Kind.SEARCH).count();
            long filtered =
                    b.stream().filter(op -> op.kind() == Runbook.Kind.FILTERED).count();
            check(filtered == searches / 2, "filtered searches: " + filtered + " for " + searches + " searches");
        }
        boolean refused = false;
        try {
            operations(0, 0, 1000);
        } catch (IllegalArgumentException e) {
            refused = true;
        }
        check(refused, "more restarts than rounds are refused");
    }

    private enum OperationFault {
        NONE,
        REBUILT,
        IGNORES_THE_FILTER,
        FILTERED_SHORT,
        PERSISTS_ONCE
    }

    /** the exact arm, wrong on purpose about a filter or about what it persists */
    private static final class OperationArm implements MemoryArm {
        private final MemoryArm.Exact exact = new MemoryArm.Exact(8);
        private final OperationFault fault;
        private boolean persisted;

        OperationArm(OperationFault fault) {
            this.fault = fault;
        }

        @Override
        public void put(long id, float[] v) {
            exact.put(id, v);
        }

        @Override
        public void delete(long id) {
            exact.delete(id);
        }

        @Override
        public Hit[] search(float[] q, int k, LongPredicate allow) {
            // a filtered search of the runbook or of a checkpoint; a probe asks for as many ids as its filter allows,
            // and stays right
            boolean filtered = allow instanceof SizedIdFilter sized && sized.allowedCount() != k;
            if (filtered && fault == OperationFault.IGNORES_THE_FILTER) return exact.search(q, k, null);
            Hit[] hits = exact.search(q, k, allow);
            return filtered && fault == OperationFault.FILTERED_SHORT && hits.length > 0
                    ? Arrays.copyOf(hits, hits.length - 1)
                    : hits;
        }

        @Override
        public boolean fullFilteredAnswers() {
            return true;
        }

        @Override
        public boolean persists() {
            return fault != OperationFault.REBUILT;
        }

        @Override
        public void persist() {
            if (fault == OperationFault.PERSISTS_ONCE && persisted) return;
            exact.persist();
            persisted = true;
        }

        @Override
        public void reopen() {
            exact.reopen();
        }

        @Override
        public long bytesHeld() {
            return exact.bytesHeld();
        }

        @Override
        public void close() {
            exact.close();
        }
    }

    private static void replayOfFiltersAndRestarts() {
        Runbook rb = Runbook.generate(operations(0.5, 3, 2));
        MemoryReplay.Answers answers = new MemoryReplay.Answers(rb);
        for (OperationFault fault : OperationFault.values()) {
            MemoryReplay.Result r = MemoryReplay.run(rb, answers, () -> new OperationArm(fault), 1);
            Violations v = r.violations;
            String what = "the arm with " + fault + " " + v.examples;
            check(
                    r.filteredSearches > 0
                            && Arrays.stream(r.cellSearches).allMatch(n -> n > 0)
                            && r.restarts.length == 2
                            && !r.restarts[0].kill
                            && r.restarts[1].kill,
                    "the filtered searches and restarts ran: " + what);
            switch (fault) {
                case NONE ->
                    check(
                            v.failing(false, true, true) == 0
                                    && r.restarts[0].writesReplayed == 0
                                    && r.restarts[1].writesReplayed > 0
                                    && r.restarts[1].rowsReloaded == 0
                                    && r.restarts[1].recallAfter == r.restarts[1].queries,
                            "a right arm that persists: " + what);
                case REBUILT ->
                    check(
                            v.failing(false, true, true) == 0
                                    && r.restarts[1].writesReplayed == 0
                                    && r.restarts[1].rowsReloaded == 200
                                    && r.restarts[1].recallAfter == r.restarts[1].queries,
                            "a right arm that is loaded again: " + what);
                case IGNORES_THE_FILTER -> check(v.notAllowed() > 0, what);
                case FILTERED_SHORT -> check(v.filterShortfall() > 0 && v.notAllowed() == 0, what);
                case PERSISTS_ONCE ->
                    check(v.count(Violations.Kind.WRITE_NOT_SEEN) > 0 && r.restarts[1].violations > 0, what);
            }
        }
        for (String text : List.of(
                "e exact",
                "t tier tailLimit=50 smallLimit=20 maxSegments=2",
                "r tier tailLimit=50 reopen=true",
                "g graph",
                "b rebuild")) {
            MemoryArm.Variant variant = MemoryArm.Variant.parse(text);
            MemoryReplay.Result r = MemoryReplay.run(rb, answers, () -> variant.open(8), 1);
            check(
                    r.violations.failing(r.atomicBatches, r.fullAnswers, r.fullFilteredAnswers) == 0
                            && r.failures.isEmpty(),
                    "no violation under filters and restarts in " + text + " " + r.violations.examples);
            check(
                    r.persists
                                    == (variant.arm().equals("exact")
                                            || variant.arm().equals("tier"))
                            && r.rowsBuilt >= 0,
                    "what " + text + " persists");
        }
    }

    // ---- lost rows and the worst queries (issue #250) ----

    /** the exact arm, whose searches without a filter never return one id, as a row that no walk of a graph reaches; a filter finds it */
    private static final class HidingArm implements MemoryArm {
        private final MemoryArm.Exact exact = new MemoryArm.Exact(8);
        private final long hidden;

        HidingArm(long hidden) {
            this.hidden = hidden;
        }

        @Override
        public void put(long id, float[] v) {
            exact.put(id, v);
        }

        @Override
        public void delete(long id) {
            exact.delete(id);
        }

        @Override
        public Hit[] search(float[] q, int k, LongPredicate allow) {
            if (allow != null) return exact.search(q, k, allow);
            Hit[] all = exact.search(q, k + 1, null);
            Hit[] kept = Arrays.stream(all).filter(h -> h.id() != hidden).toArray(Hit[]::new);
            return Arrays.copyOf(kept, Math.min(k, kept.length));
        }

        @Override
        public long bytesHeld() {
            return exact.bytesHeld();
        }

        @Override
        public void close() {
            exact.close();
        }
    }

    private static void lostRowsAndWorstQueries() {
        // a search with the vector of a row misses it unless it returns it, or k other rows tied with its own score
        LiveRows live = new LiveRows();
        live.apply(create(1, 0));
        live.apply(create(2, 10));
        live.apply(create(3, 20));
        check(
                !live.missed(1, hits(3, 1), 10) && live.missed(1, hits(2, 3), 10) && live.missed(1, hits(), 10),
                "a row is found only when it is returned");
        for (long id = 100; id < 110; id++) live.apply(create(id, 0));
        check(
                !live.missed(1, hits(100, 101, 102, 103, 104, 105, 106, 107, 108, 109), 10),
                "a row tied with the tenth score is not missed");
        check(
                live.missed(1, hits(100, 101, 102, 103, 104, 105, 106, 107, 108, 2), 10),
                "a row behind nine tied rows and a worse one is missed");
        check(
                live.missed(1, hits(100, 101, 102, 103, 104, 105, 106, 107, 108, 108), 10),
                "a tied row returned twice counts once");

        // the worst queries of a checkpoint, with known answers: 37 queries at 1, and 0.9, 0.8, and 0.5
        MemoryReplay.Result made = new MemoryReplay.Result();
        made.queryRecall = new double[][] {new double[41]};
        made.queryRecallFilled = new int[] {40};
        Arrays.fill(made.queryRecall[0], 1);
        made.queryRecall[0][3] = 0.9;
        made.queryRecall[0][17] = 0.5;
        made.queryRecall[0][30] = 0.8;
        made.queryRecall[0][40] = 0; // not filled in, so not read
        check(
                close(made.shareBelow(0, MemoryReplay.BAD_RECALL), 0.05),
                "two of 40 queries are below 0.9: " + made.shareBelow(0, MemoryReplay.BAD_RECALL));
        check(
                close(made.worstRecall(0, 0.05), 0.65)
                        && close(made.worstRecall(0, 0.01), 0.5)
                        && made.queryMinRecall(0) == 0.5,
                "the worst 5% (2 queries), the worst 1% (1 query), and the lowest: " + made.worstRecall(0, 0.05));

        // the sample of the rows: all of them up to the limit, otherwise the same subset for one salt
        long[] ids = new long[100];
        for (int i = 0; i < ids.length; i++) ids[i] = 3 * i;
        long[] a = MemoryReplay.sample(ids, 10, 7),
                b = MemoryReplay.sample(ids, 10, 7),
                c = MemoryReplay.sample(ids, 10, 8);
        Set<Long> all = new HashSet<>();
        for (long id : ids) all.add(id);
        check(
                a.length == 10
                        && Arrays.equals(a, b)
                        && !Arrays.equals(a, c)
                        && Arrays.stream(a).allMatch(all::contains)
                        && Arrays.stream(a).distinct().count() == 10
                        && Arrays.equals(a, Arrays.stream(a).sorted().toArray()),
                "a sample of ten: " + Arrays.toString(a) + " " + Arrays.toString(c));
        check(MemoryReplay.sample(ids, 100, 7) == ids, "every row when there are no more than the limit");

        // a replay with a row that searches without a filter never return: the probes, which have a filter, see every
        // write, so no violation
        // counts it; the self queries count it at each checkpoint where it is live, and the exact arm loses nothing
        Runbook rb = Runbook.generate(new Runbook.Params(11, 8, 100, 2, 2.0, 4, 0.5, 3, 5, 8));
        MemoryReplay.Answers answers = new MemoryReplay.Answers(rb);
        List<LiveRows> lives = new ArrayList<>();
        List<long[]> liveAt = new ArrayList<>(); // by collection: the live rows at each checkpoint
        for (List<Runbook.Op> ops : rb.collections) {
            LiveRows rows = new LiveRows();
            List<Long> counts = new ArrayList<>();
            for (Runbook.Op op : ops) {
                switch (op.kind()) {
                    case BATCH -> op.writes().forEach(rows::apply);
                    case CREATE, UPDATE, DELETE, REUSE -> rows.apply(op);
                    case CHECKPOINT -> counts.add((long) rows.size());
                    default -> {}
                }
            }
            lives.add(rows);
            liveAt.add(counts.stream().mapToLong(Long::longValue).toArray());
        }
        long hidden = lives.get(0).ids()[0]; // live at the end of the first collection
        long[] expected = new long[answers.checkpoints];
        for (List<Runbook.Op> ops : rb.collections) {
            LiveRows rows = new LiveRows();
            int checkpoint = 0;
            for (Runbook.Op op : ops) {
                switch (op.kind()) {
                    case BATCH -> op.writes().forEach(rows::apply);
                    case CREATE, UPDATE, DELETE, REUSE -> rows.apply(op);
                    case CHECKPOINT -> expected[checkpoint++] += rows.holds(hidden) ? 1 : 0;
                    default -> {}
                }
            }
        }
        MemoryReplay.Result hiding = MemoryReplay.run(rb, answers, () -> new HidingArm(hidden), 1);
        long[] queried = new long[answers.checkpoints];
        for (long[] counts : liveAt) for (int i = 0; i < counts.length; i++) queried[i] += counts[i];
        check(
                hiding.violations.failing(false) == 0 && Arrays.stream(expected).sum() > 0,
                "the hidden row fails no violation counter: " + hiding.violations.examples + " "
                        + Arrays.toString(expected));
        check(
                Arrays.equals(hiding.lost, expected) && Arrays.equals(hiding.selfQueried, queried),
                "the hidden row is lost at each checkpoint where it is live: " + Arrays.toString(hiding.lost)
                        + " expected " + Arrays.toString(expected) + ", searched "
                        + Arrays.toString(hiding.selfQueried));
        check(hiding.lowestRecall() > 0.9, "the mean recall hides it: " + hiding.lowestRecall());
        MemoryReplay.Result exact = MemoryReplay.run(rb, answers, () -> new MemoryArm.Exact(8), 1);
        boolean none = true;
        for (int i = 0; i < answers.checkpoints; i++) {
            none &= exact.lost[i] == 0
                    && exact.selfQueried[i] == queried[i]
                    && exact.queryMinRecall(i) == 1
                    && exact.shareBelow(i, MemoryReplay.BAD_RECALL) == 0
                    && exact.queryRecallFilled[i] == answers.queriesAt(i);
        }
        check(none, "the exact arm loses no row and has no bad query: " + Arrays.toString(exact.lost));

        // the self queries change no other figure of a replay
        for (String text :
                List.of("e exact", "t tier tailLimit=50 smallLimit=20 maxSegments=2", "g graph", "b rebuild")) {
            MemoryArm.Variant variant = MemoryArm.Variant.parse(text);
            MemoryReplay.Result with = MemoryReplay.run(rb, answers, () -> variant.open(8), 1),
                    without = MemoryReplay.run(rb, answers, () -> variant.open(8), 1, 0);
            check(
                    Arrays.equals(with.recallSum, without.recallSum)
                            && with.violations.total() == without.violations.total()
                            && with.rowsBuilt == without.rowsBuilt
                            && with.rowsRebuilt == without.rowsRebuilt
                            && with.searchDistances == without.searchDistances
                            && with.writeDistances == without.writeDistances
                            && with.bytesHeld == without.bytesHeld
                            && Arrays.stream(without.selfQueried).sum() == 0
                            && Arrays.stream(with.selfQueried).sum() > 0,
                    "the self queries change nothing else in " + text);
        }
    }

    // ---- the exact answers ----

    /** a unit vector of two dimensions at an angle; the cosine of two of them is the cosine of the angle between them */
    private static float[] at(double degrees) {
        double a = Math.toRadians(degrees);
        return new float[] {(float) Math.cos(a), (float) Math.sin(a)};
    }

    private static Runbook.Op create(long id, double degrees) {
        return Runbook.Op.write(Runbook.Kind.CREATE, id, at(degrees));
    }

    private static Runbook.Op delete(long id) {
        return Runbook.Op.write(Runbook.Kind.DELETE, id, null);
    }

    /** the exact answer for the query at 0 degrees: these ids in this order, each with the cosine of its angle */
    private static void expectTop(LiveRows live, int k, String what, long[] ids, double[] degrees) {
        LiveRows.Top top = live.top(at(0), k);
        check(
                Arrays.equals(top.ids(), ids),
                what + ": ids " + Arrays.toString(top.ids()) + ", expected " + Arrays.toString(ids));
        for (int i = 0; i < degrees.length && i < top.scores().length; i++) {
            check(
                    Math.abs(top.scores()[i] - Math.cos(Math.toRadians(degrees[i]))) < 1e-6,
                    what + ": score " + i + " is " + top.scores()[i]);
        }
    }

    private static void exactAnswersKnown() {
        LiveRows live = new LiveRows();
        expectTop(live, 3, "no rows", new long[0], new double[0]);
        double[] angles = {40, 10, 90, 20, 180};
        for (int i = 0; i < angles.length; i++) live.apply(create(i + 1, angles[i]));
        expectTop(live, 3, "after the load", new long[] {2, 4, 1}, new double[] {10, 20, 40});
        expectTop(live, 10, "k above the live rows", new long[] {2, 4, 1, 3, 5}, new double[] {10, 20, 40, 90, 180});
        live.apply(delete(2));
        expectTop(live, 3, "after a delete", new long[] {4, 1, 3}, new double[] {20, 40, 90});
        live.apply(Runbook.Op.write(Runbook.Kind.UPDATE, 5, at(5)));
        expectTop(live, 3, "after a replacement", new long[] {5, 4, 1}, new double[] {5, 20, 40});
        live.apply(Runbook.Op.write(Runbook.Kind.UPDATE, 4, at(150)));
        expectTop(
                live, 3, "after a replacement that leaves the answer", new long[] {5, 1, 3}, new double[] {5, 40, 90});
        live.apply(Runbook.Op.write(Runbook.Kind.REUSE, 2, at(60)));
        expectTop(live, 3, "after a reuse of a deleted id", new long[] {5, 1, 2}, new double[] {5, 40, 60});
        live.apply(create(9, 60));
        live.apply(create(7, 60));
        expectTop(
                live, 5, "a tie goes to the smaller id", new long[] {5, 1, 2, 7, 9}, new double[] {5, 40, 60, 60, 60});
        check(live.size() == 7, "live rows: " + live.size());
        check(refused(live, create(5, 1)), "a create of a live id is refused");
        check(refused(live, delete(100)), "a delete of an id that is not live is refused");
        check(
                refused(live, Runbook.Op.write(Runbook.Kind.UPDATE, 100, at(1))),
                "an update of an id that is not live is refused");
        expectTop(
                live, 5, "a refused write changes nothing", new long[] {5, 1, 2, 7, 9}, new double[] {5, 40, 60, 60, 60
                });

        // recall: of the best three (5, 1, 2) an answer holds two, and a deleted id and a repeated id fill no place
        float[] q = at(0);
        LiveRows.Top top = live.top(q, 3);
        check(close(live.recall(top, q, hits(5, 1, 2)), 1), "recall of the exact answer");
        check(close(live.recall(top, q, hits(5, 1, 3)), 2.0 / 3), "recall with one wrong id");
        check(
                close(live.recall(top, q, hits(5, 5, 100)), 1.0 / 3),
                "recall with a repeated id and an id that is not live");
        check(close(live.recall(top, q, hits(5, 1, 9)), 1), "recall counts a tie at the boundary");
    }

    private static boolean refused(LiveRows live, Runbook.Op write) {
        try {
            live.apply(write);
            return false;
        } catch (IllegalStateException e) {
            return true;
        }
    }

    private static boolean close(double a, double b) {
        return Math.abs(a - b) < 1e-9;
    }

    private static Hit[] hits(long... ids) {
        Hit[] h = new Hit[ids.length];
        for (int i = 0; i < ids.length; i++) h[i] = new Hit(ids[i], 0f);
        return h;
    }

    // ---- the runbook ----

    private static Runbook.Params params(long seed) {
        return new Runbook.Params(seed, 8, 60, 2, 3.0, 6, 0.5, 4, 5, 10);
    }

    private static Runbook.Params latent(long seed, int latent) {
        return new Runbook.Params(seed, 8, 60, 2, 3.0, 6, 0.5, 4, 5, 10, latent);
    }

    private static void runbookFile() throws IOException {
        Path dir = Files.createTempDirectory("runbook");
        Path a = dir.resolve("a.rb"), b = dir.resolve("b.rb"), c = dir.resolve("c.rb");
        Runbook made = Runbook.generate(params(7));
        String shaA = made.write(a),
                shaB = Runbook.generate(params(7)).write(b),
                shaC = Runbook.generate(params(8)).write(c);
        check(shaA.equals(shaB) && Files.mismatch(a, b) == -1, "one seed gives one file");
        check(!shaA.equals(shaC), "another seed gives another file");
        Runbook.Read read = Runbook.read(a);
        check(read.sha256().equals(shaA), "the checksum of the read is the one of the write");
        check(read.runbook().params.equals(made.params), "the parameters come back");
        check(same(read.runbook(), made), "the operations come back");
        check(read.runbook().write(b).equals(shaA), "the runbook that was read writes the same bytes");

        Runbook latent = Runbook.generate(latent(7, 3));
        String shaL = latent.write(b);
        check(!shaL.equals(shaA), "the kind of data changes the file");
        Runbook.Read readL = Runbook.read(b);
        check(
                readL.sha256().equals(shaL)
                        && readL.runbook().params.equals(latent.params)
                        && same(readL.runbook(), latent),
                "a runbook of latent data comes back");

        byte[] bytes = Files.readAllBytes(a);
        Files.write(c, Arrays.copyOf(bytes, bytes.length - 3));
        check(unreadable(c), "a file that is cut short is refused");
        Files.write(c, Arrays.copyOf(bytes, bytes.length + 1));
        check(unreadable(c), "a file with bytes after the last operation is refused");
        byte[] other = bytes.clone();
        other[0] ^= 1;
        Files.write(c, other);
        check(unreadable(c), "a file that is not a runbook is refused");
        for (Path p : List.of(a, b, c, dir)) Files.delete(p);
    }

    private static boolean unreadable(Path file) {
        try {
            Runbook.read(file);
            return false;
        } catch (IOException e) {
            return true;
        }
    }

    private static boolean same(Runbook a, Runbook b) {
        if (a.collections.size() != b.collections.size()) return false;
        for (int c = 0; c < a.collections.size(); c++) {
            List<Runbook.Op> x = a.collections.get(c), y = b.collections.get(c);
            if (x.size() != y.size()) return false;
            for (int i = 0; i < x.size(); i++) if (!same(x.get(i), y.get(i))) return false;
        }
        return true;
    }

    private static boolean same(Runbook.Op a, Runbook.Op b) {
        if (a.kind() != b.kind()
                || a.id() != b.id()
                || !Arrays.equals(a.vec(), b.vec())
                || !Arrays.deepEquals(a.queries(), b.queries())) return false;
        if (a.writes() == null || b.writes() == null) return a.writes() == b.writes();
        if (a.writes().size() != b.writes().size()) return false;
        for (int i = 0; i < a.writes().size(); i++)
            if (!same(a.writes().get(i), b.writes().get(i))) return false;
        return true;
    }

    private static void runbookWorkload() {
        for (Runbook.Params p : List.of(
                params(7),
                new Runbook.Params(3, 8, 4, 3, 3.0, 4, 4.0, 3, 2, 50),
                new Runbook.Params(5, 8, 500, 1, 3.0, 16, 0.125, 10, 5, 50),
                new Runbook.Params(5, 8, 100, 1, 3.0, 16, 0.0, 10, 5, 0),
                latent(7, 3),
                latent(9, 8))) {
            Runbook rb = Runbook.generate(p);
            check(rb.collections.size() == p.collections(), "collections of " + p.describe());
            for (List<Runbook.Op> ops : rb.collections) workload(p, ops);
        }
        Runbook two = Runbook.generate(params(7));
        check(
                !same(two.collections.get(0).get(0), two.collections.get(1).get(0)),
                "two collections of a runbook differ");
    }

    /** replays the operations of one collection against a set of live ids and checks what the generator promises */
    private static void workload(Runbook.Params p, List<Runbook.Op> ops) {
        LiveRows live = new LiveRows();
        Set<Long> everDeleted = new HashSet<>();
        Map<Runbook.Kind, Integer> seen = new HashMap<>();
        long written = 0, retired = 0, searches = 0;
        int checkpoints = 0;
        boolean unit = true, batches = true, reuse = true, liveAtCheckpoints = true;
        for (Runbook.Op op : ops) {
            seen.merge(op.kind(), 1, Integer::sum);
            if (op.kind() == Runbook.Kind.SEARCH) {
                searches++;
                unit &= unit(op.vec());
            } else if (op.kind() == Runbook.Kind.CHECKPOINT) {
                checkpoints++;
                liveAtCheckpoints &= live.size() == p.rows();
                check(op.queries().length == p.queries(), "queries of a checkpoint");
                for (float[] q : op.queries()) unit &= unit(q);
            } else {
                List<Runbook.Op> writes = op.kind() == Runbook.Kind.BATCH ? op.writes() : List.of(op);
                if (op.kind() == Runbook.Kind.BATCH) {
                    batches &= !writes.isEmpty()
                            && writes.size() <= p.maxBatch()
                            && writes.stream().map(Runbook.Op::id).distinct().count() == writes.size();
                }
                for (Runbook.Op w : writes) {
                    if (op.kind() == Runbook.Kind.BATCH) seen.merge(w.kind(), 1, Integer::sum);
                    written++;
                    if (w.kind() == Runbook.Kind.UPDATE || w.kind() == Runbook.Kind.DELETE) retired++;
                    if (w.kind() == Runbook.Kind.DELETE) everDeleted.add(w.id());
                    if (w.kind() == Runbook.Kind.REUSE) reuse &= everDeleted.contains(w.id());
                    if (w.kind() == Runbook.Kind.CREATE) reuse &= !everDeleted.contains(w.id());
                    if (w.vec() != null) unit &= unit(w.vec()) && w.vec().length == p.dim();
                    live.apply(w); // throws when a write does not fit the live rows
                }
            }
        }
        String what = " of " + p.describe() + " " + seen;
        check(unit, "every vector has length 1" + what);
        check(batches, "a batch has 1 to maxBatch writes of different ids" + what);
        check(reuse, "a reused id was deleted before, and a created one never" + what);
        check(liveAtCheckpoints, "the live rows at every checkpoint" + what);
        check(live.size() == p.rows(), "the live rows at the end" + what);
        check(ops.get(ops.size() - 1).kind() == Runbook.Kind.CHECKPOINT, "the last operation is a checkpoint" + what);
        check(checkpoints >= 2 && checkpoints <= p.checkpoints() + 1, "checkpoints: " + checkpoints + what);
        check(retired >= p.turnover() * p.rows(), "turnover: " + retired + " versions retired" + what);
        check(
                Math.abs(searches - written * p.searchesPerWrite()) <= 1,
                "searches: " + searches + " for " + written + " written rows" + what);
        for (Runbook.Kind k :
                List.of(Runbook.Kind.CREATE, Runbook.Kind.UPDATE, Runbook.Kind.DELETE, Runbook.Kind.REUSE)) {
            check(seen.getOrDefault(k, 0) > 0, "the runbook has " + k + what);
        }
        check(
                p.maxBatch() == 0
                        ? !seen.containsKey(Runbook.Kind.BATCH)
                        : p.rows() < 100 || seen.containsKey(Runbook.Kind.BATCH),
                "batches" + what);
    }

    private static boolean unit(float[] v) {
        double n = 0;
        for (float x : v) n += (double) x * x;
        return Math.abs(n - 1) < 1e-5;
    }

    // ---- how hard the data is ----

    private static void difficulty() {
        // points that fill a ball of 5 dimensions evenly have their i-th of k neighbours at about (i / k)^(1/5) of the
        // distance of the k-th
        double[] five = new double[1000];
        for (int i = 0; i < five.length; i++) five[i] = Math.pow((i + 1) / 1000.0, 0.2);
        double estimate = LiveRows.intrinsicDimension(five, five.length);
        check(Math.abs(estimate - 5) < 0.05, "the intrinsic dimension of a ball of 5 dimensions: " + estimate);
        check(LiveRows.intrinsicDimension(new double[] {1, 1, 1}, 3) == 0, "equal distances give no estimate");
        check(close(LiveRows.intrinsicDimension(new double[] {0, 1, Math.E}, 3), 2), "a distance of 0 is left out");

        // one cluster of 600 rows in 32 dimensions: noise in 2 directions gives rows that use about 2 dimensions, noise
        // in all gives many more
        MemoryReplay.Answers two =
                new MemoryReplay.Answers(Runbook.generate(new Runbook.Params(13, 32, 600, 1, 0, 2, 0, 1, 50, 0, 2)));
        MemoryReplay.Answers all =
                new MemoryReplay.Answers(Runbook.generate(new Runbook.Params(13, 32, 600, 1, 0, 2, 0, 1, 50, 0, 32)));
        check(
                two.queries == 50 && two.intrinsicDimension() > 1.2 && two.intrinsicDimension() < 3.5,
                "the dimension of latent 2: " + two.intrinsicDimension());
        check(
                all.intrinsicDimension() > 3 * two.intrinsicDimension(),
                "the dimension of latent 32: " + all.intrinsicDimension());
        check(
                all.contrast() > 1 && two.contrast() > 2 * all.contrast(),
                "the contrast of latent 2 and 32: " + two.contrast() + " " + all.contrast());
    }

    // ---- the violation counters ----

    private static Hit hit(long id, double degrees) {
        return new Hit(id, (float) Math.cos(Math.toRadians(degrees)));
    }

    /** the counters after one check of the live rows 1, 2 and 3 at 10, 20 and 30 degrees, with the query at 0 degrees */
    private static String counted(boolean probe, long[] ids, Hit... answer) {
        LiveRows live = new LiveRows();
        for (int i = 1; i <= 3; i++) live.apply(create(i, 10 * i));
        Violations v = new Violations();
        if (probe) v.probeAnswer(live, at(0), ids, answer, "probe");
        else v.searchAnswer(live, at(0), answer, 2, "search");
        StringBuilder s = new StringBuilder();
        for (Violations.Kind k : Violations.Kind.values())
            if (v.count(k) > 0)
                s.append(s.length() == 0 ? "" : " ").append(k.key).append('=').append(v.count(k));
        return s.toString();
    }

    private static void expect(String expected, String got, String what) {
        check(expected.equals(got), what + ": counted [" + got + "], expected [" + expected + "]");
    }

    private static void violationCounters() {
        long[] none = new long[0];
        expect("", counted(false, none, hit(1, 10), hit(2, 20)), "a right answer");
        expect("deletedReturned=1", counted(false, none, hit(1, 10), hit(8, 5)), "a deleted id");
        expect("oldScore=1", counted(false, none, hit(1, 50), hit(2, 20)), "the score of an old vector");
        expect("tooFewHits=1", counted(false, none, hit(1, 10)), "one hit although two rows qualify");
        expect("tooFewHits=1", counted(false, none, hit(1, 10), hit(1, 10)), "the same id twice");
        expect("", counted(true, new long[] {2, 8}, hit(2, 20)), "a probe that sees the live id and not the dead one");
        expect("writeNotSeen=1", counted(true, new long[] {2}), "a probe that misses a write");
        expect("writeNotSeen=2", counted(true, new long[] {1, 2, 8}), "a probe that misses two writes");
        expect("deletedReturned=1", counted(true, new long[] {8}, hit(8, 5)), "a probe that returns a deleted id");
        expect("oldScore=1", counted(true, new long[] {2}, hit(2, 70)), "a probe that returns an old score");
        boolean threw = false;
        try {
            counted(true, new long[] {2}, hit(1, 10), hit(2, 20));
        } catch (IllegalStateException e) {
            threw = true;
        }
        check(threw, "a hit that the filter does not allow stops the run");

        // a batch that updates 1 (10 to 40 degrees), deletes 2 and creates 3
        long[] ids = {1, 2, 3};
        float[][] before = {at(10), at(20), null}, after = {at(40), null, at(30)};
        check(
                !Violations.showsPart(at(0), ids, before, after, new Hit[] {hit(1, 10), hit(2, 20)}),
                "the state before the batch");
        check(
                !Violations.showsPart(at(0), ids, before, after, new Hit[] {hit(1, 40), hit(3, 30)}),
                "the state after the batch");
        check(
                Violations.showsPart(at(0), ids, before, after, new Hit[] {hit(1, 40), hit(2, 20)}),
                "an update of the batch without its delete");
        check(
                Violations.showsPart(at(0), ids, before, after, new Hit[] {hit(1, 10), hit(2, 20), hit(3, 30)}),
                "a create of the batch alone");
        check(
                Violations.showsPart(at(0), ids, before, after, new Hit[] {hit(3, 30)}),
                "an updated row that is missing in both states");
        check(
                Violations.showsPart(at(0), ids, before, after, new Hit[] {hit(1, 75), hit(3, 30)}),
                "a score of neither state");

        Violations v = new Violations();
        v.add(Violations.Kind.PART_OF_BATCH, "x");
        check(
                v.failing(true) == 1 && v.failing(false) == 0,
                "a batch in part fails only an arm that promises atomic batches");
        for (int i = 0; i < 20; i++) v.add(Violations.Kind.PART_OF_BATCH, "x");
        v.add(Violations.Kind.WRITE_NOT_SEEN, "y");
        check(
                v.count(Violations.Kind.PART_OF_BATCH) == 21
                        && v.failing(false) == 1
                        && v.examples.contains("writeNotSeen: y")
                        && v.examples.size() == 4,
                "many batches in part do not hide the example of another kind: " + v.examples);
        SizedIdFilter only = Violations.only(new long[] {4, 5, 5});
        check(only.test(4) && !only.test(6) && only.allowedCount() == 2, "the filter of a probe");
    }

    // ---- the replay, with arms that are wrong on purpose ----

    private enum Fault {
        NONE,
        KEEPS_DELETED,
        KEEPS_OLD_VECTOR,
        LOSES_A_WRITE,
        ANSWERS_SHORT,
        TEARS_A_BATCH
    }

    /** the exact arm with one fault */
    private static final class Faulty implements MemoryArm {
        private final MemoryArm exact = MemoryArm.Variant.parse("exact exact").open(8);
        private final Fault fault;
        private final Set<Long> held = new HashSet<>();
        private final AtomicLong searches = new AtomicLong();

        Faulty(Fault fault) {
            this.fault = fault;
        }

        @Override
        public void put(long id, float[] v) {
            if (fault == Fault.LOSES_A_WRITE && id % 5 == 0) return;
            if (fault == Fault.KEEPS_OLD_VECTOR && held.contains(id)) return;
            held.add(id);
            exact.put(id, v);
        }

        @Override
        public void delete(long id) {
            if (fault == Fault.KEEPS_DELETED) return;
            held.remove(id);
            exact.delete(id);
        }

        @Override
        public boolean atomicBatches() {
            return fault == Fault.TEARS_A_BATCH;
        }

        /** claims to be atomic, and lets two searches of the watching thread run after the first write */
        @Override
        public void applyBatch(List<Runbook.Op> writes) {
            for (int i = 0; i < writes.size(); i++) {
                Runbook.Op w = writes.get(i);
                if (w.kind() == Runbook.Kind.DELETE) delete(w.id());
                else put(w.id(), w.vec());
                if (i == 0 && writes.size() > 1) {
                    long until = searches.get() + 2, deadline = System.nanoTime() + 30_000_000_000L;
                    while (searches.get() < until) {
                        if (System.nanoTime() > deadline)
                            throw new IllegalStateException("no search ran beside the batch");
                        Thread.onSpinWait();
                    }
                }
            }
        }

        @Override
        public Hit[] search(float[] q, int k, LongPredicate allow) {
            Hit[] hits = exact.search(q, k, allow);
            searches.incrementAndGet();
            return fault == Fault.ANSWERS_SHORT && allow == null && hits.length > 0
                    ? Arrays.copyOf(hits, hits.length - 1)
                    : hits;
        }

        @Override
        public long bytesHeld() {
            return exact.bytesHeld();
        }

        @Override
        public void close() {
            exact.close();
        }
    }

    private static void replayWithFaultyArms() {
        MemoryReplay.Result made = new MemoryReplay.Result();
        made.recallSum = new double[] {0.5, 3.0, 4.0};
        made.recallCount = new long[] {1, 4, 4};
        check(
                close(made.churnMeanRecall(), 0.875) && made.lowestRecall() == 0.5,
                "the mean after the load leaves the load out: " + made.churnMeanRecall());
        made.recallSum = new double[] {0.5};
        made.recallCount = new long[] {1};
        check(made.churnMeanRecall() == 0.5, "the mean of a run with the load only");

        Runbook rb = Runbook.generate(new Runbook.Params(11, 8, 100, 2, 2.0, 4, 0.5, 3, 5, 8));
        MemoryReplay.Answers answers = new MemoryReplay.Answers(rb);
        for (Fault fault : Fault.values()) {
            MemoryReplay.Result r = MemoryReplay.run(rb, answers, () -> new Faulty(fault), 1);
            Violations v = r.violations;
            String what = "the arm with the fault " + fault + " " + v.examples;
            check(
                    r.batches > 0
                            && r.searches > 0
                            && r.probes > r.batches
                            && r.added > 200
                            && r.deleted > 0
                            && r.liveRows == 200,
                    "the replay ran: " + what);
            switch (fault) {
                case NONE -> {
                    check(v.failing(false) == 0, "a right arm has no failing violation: " + what);
                    check(
                            v.count(Violations.Kind.PART_OF_BATCH) > 0,
                            "a batch applied one write at a time is seen in part: " + what);
                    check(
                            r.lowestRecall() == 1 && r.finalRecall() == 1 && r.churnMeanRecall() == 1,
                            "the exact arm has recall 1: " + r.lowestRecall());
                }
                case KEEPS_DELETED -> check(v.count(Violations.Kind.DELETED_RETURNED) > 0, what);
                case KEEPS_OLD_VECTOR -> check(v.count(Violations.Kind.OLD_SCORE) > 0, what);
                case LOSES_A_WRITE -> check(v.count(Violations.Kind.WRITE_NOT_SEEN) > 0 && r.lowestRecall() < 1, what);
                case ANSWERS_SHORT -> check(v.count(Violations.Kind.TOO_FEW_HITS) > 0, what);
                case TEARS_A_BATCH ->
                    check(
                            v.count(Violations.Kind.PART_OF_BATCH) > 0
                                    && v.failing(true) == v.count(Violations.Kind.PART_OF_BATCH),
                            what);
            }
        }
    }

    private static void variants() {
        List<MemoryArm.Variant> all = MemoryArm.Variant.parseAll(
                "a exact; b tier tailLimit=50 mergeMode=INSERT\n# c is not read; d neither\ne graph graph.alpha=1.2");
        check(
                all.size() == 3
                        && all.get(1).describe().equals("tailLimit=50,mergeMode=INSERT")
                        && all.get(2).arm().equals("graph"),
                "variants are read: " + all);
        for (String bad : List.of(
                "",
                "a",
                "a other",
                "a exact x=1",
                "a tier nothing=1",
                "a tier buildThreads=4",
                "a graph alpha=1",
                "a graph graph.sq8=yes",
                "a tier tailLimit",
                "a exact; a exact",
                "a b/c exact",
                "a rebuild consolidateAt=1")) {
            boolean refused = false;
            try {
                MemoryArm.Variant.parseAll(bad);
            } catch (IllegalArgumentException e) {
                refused = true;
            }
            check(refused, "the variants '" + bad + "' are refused");
        }
    }

    /** the shape of a live graph, of the segments of a tier, and of the graphs that the rebuild arm makes at the checkpoints */
    private static void graphShapes() {
        Runbook rb = Runbook.generate(new Runbook.Params(11, 8, 100, 2, 2.0, 4, 0.5, 3, 5, 8));
        MemoryReplay.Answers answers = new MemoryReplay.Answers(rb);
        for (String text : List.of(
                "g graph consolidateAt=0.1",
                "r rebuild",
                "t tier tailLimit=50 smallLimit=20 maxSegments=2 mergeMode=INSERT")) {
            MemoryArm.Variant v = MemoryArm.Variant.parse(text);
            MemoryReplay.Result r = MemoryReplay.run(rb, answers, () -> v.open(8), 1);
            GraphShape s = r.shapes[r.shapes.length - 1];
            String what = text + ": " + s.row();
            check(
                    r.violations.failing(r.atomicBatches) == 0 && r.failures.isEmpty(),
                    "no violation in " + text + " " + r.violations.examples);
            check(r.finalRecall() > 0.9, "recall of " + text + " " + r.finalRecall());
            check(
                    s.graphs >= 2
                            && s.nodes > 0
                            && s.nodes <= 200
                            && s.edges > 0
                            && s.edges <= s.listed
                            && s.unreached <= s.nodes
                            && s.listedByNone <= s.nodes
                            && s.crossEdges <= s.edges,
                    "the shape of " + what);
            check(
                    s.degreeAt(0) <= s.degreeAt(0.5) && s.degreeAt(0.5) <= s.degreeAt(1) && s.degreeAt(1) <= 33,
                    "the degrees of " + what);
            if (!v.arm().equals("tier"))
                check(
                        s.graphs == 2 && s.nodes == 200 && s.unreached == 0,
                        "a graph holds and reaches every live row of " + what);
        }
        check(
                GraphShape.cluster(new float[] {0.1f, 0.9f}, new float[][] {{1, 0}, {0, 1}}) == 1,
                "a row is of the nearest centre");
    }

    private static void selectionCounts() {
        PruneCount.reset();
        PruneCount.site(1);
        boolean[] none = new boolean[5]; // no candidate is left to a second pass, as at alpha 1
        PruneCount.selected(
                new boolean[] {true, false, true, false, false},
                none,
                5,
                2,
                2,
                false); // full after the third candidate
        PruneCount.selected(
                new boolean[] {true, false, true, false, false}, none, 5, 2, 4, true); // looked at all five, filled two
        // the second pass filled the list with the second candidate, so the first pass had looked at all five
        PruneCount.selected(
                new boolean[] {true, true, false, false, false},
                new boolean[] {false, true, false, false, false},
                5,
                2,
                2,
                false);
        long[] want = {3, 15, 13, 6, 2, 1};
        for (int c = 0; c < want.length; c++)
            check(PruneCount.count(1, c) == want[c], PruneCount.COUNTS[c] + " " + PruneCount.count(1, c));
        check(PruneCount.count(0, 0) == 0, "the other callers counted nothing");
        PruneCount.reset();
        check(PruneCount.count(1, 0) == 0, "reset");
    }
}
