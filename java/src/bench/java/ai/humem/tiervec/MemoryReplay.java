package ai.humem.tiervec;

import java.lang.management.ManagementFactory;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.TreeSet;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicLong;
import java.util.concurrent.atomic.AtomicReference;
import java.util.function.LongPredicate;
import java.util.function.Supplier;

/**
 * Replays a runbook into one arm and counts (docs/AGENT-MEMORY-BENCHMARK.md, issue #159). Nothing here is timed.
 *
 * <p>Every search of the runbook and of a checkpoint is checked against the live rows. After every {@code probeEvery}-th write, and after
 * every batch, a probe searches with a filter that allows only the written ids. A batch is also watched while it is applied: on an arm with
 * atomic batches a second thread searches during the call, and on the others the replay searches between the writes.
 */
final class MemoryReplay {
    static final int K = 10;
    /** the ids of one probe after a restart; a filter of that size takes the exact path of every arm */
    private static final int PROBED_AT_ONCE = 50;
    /**
     * The live rows of a collection that each checkpoint searches for with their own vector (issue #250), unless a run sets another number:
     * every row of the shapes up to 10,000 rows, and a seeded sample of this many in a larger collection.
     */
    static final int SELF_QUERIES = 10_000;
    /** a query with recall@10 below this counts in {@link Result#shareBelow} as a bad one (issue #250) */
    static final double BAD_RECALL = 0.9;

    private MemoryReplay() {}

    /** the neighbours that the estimate of the intrinsic dimension takes, or all rows but one when a collection is smaller */
    static final int DIMENSION_NEIGHBOURS = 100;

    /**
     * The exact answers of every query of every checkpoint of a runbook, computed once and used for every arm, and how hard those queries are.
     * Both come from the rows alone, so they say nothing about any arm.
     */
    static final class Answers {
        /** by collection, checkpoint, and query */
        private final List<List<LiveRows.Top[]>> tops = new ArrayList<>();
        /** by collection, checkpoint, query, and filter cell: the exact answers of the filtered searches of the checkpoints */
        private final List<List<LiveRows.Top[][]>> filteredTops = new ArrayList<>();
        /** by collection and restart: the exact answers of the queries of the checkpoint before it, over the rows live at the restart */
        private final List<List<LiveRows.Top[]>> restartTops = new ArrayList<>();

        final int checkpoints, restarts;
        /** the queries of all checkpoints, and the mean over them of {@link #intrinsicDimension()} and of {@link #contrast()} */
        long queries;

        private double dimensionSum, contrastSum;

        /** the mean estimate of the local intrinsic dimension at the queries ({@link LiveRows#intrinsicDimension}) */
        double intrinsicDimension() {
            return dimensionSum / queries;
        }

        /**
         * The mean relative contrast of the queries: the mean distance to the live rows over the distance to the 10th nearest. Close to 1: the
         * neighbours of a query are hardly closer than any other row.
         */
        double contrast() {
            return contrastSum / queries;
        }

        /** the queries of one checkpoint, summed over the collections */
        int queriesAt(int checkpoint) {
            int n = 0;
            for (List<LiveRows.Top[]> c : tops) n += c.get(checkpoint).length;
            return n;
        }

        private void measure(LiveRows live, float[] q) {
            double[] d = live.distances(q);
            double mean = 0;
            for (double x : d) mean += x;
            mean /= d.length;
            queries++;
            dimensionSum += LiveRows.intrinsicDimension(d, Math.min(DIMENSION_NEIGHBOURS, d.length - 1));
            contrastSum += mean / d[Math.min(K, d.length) - 1];
        }

        Answers(Runbook runbook) {
            for (int c = 0; c < runbook.collections.size(); c++) {
                LiveRows live = new LiveRows();
                RowFilter.Clusters clusters = new RowFilter.Clusters(Runbook.centres(runbook.params, c));
                List<LiveRows.Top[]> mine = new ArrayList<>(), atRestarts = new ArrayList<>();
                List<LiveRows.Top[][]> filtered = new ArrayList<>();
                float[][] lastQueries = null;
                for (Runbook.Op op : runbook.collections.get(c)) {
                    switch (op.kind()) {
                        case CHECKPOINT -> {
                            lastQueries = op.queries();
                            LiveRows.Top[] t = new LiveRows.Top[lastQueries.length];
                            for (int i = 0; i < t.length; i++) {
                                t[i] = live.top(lastQueries[i], K);
                                measure(live, lastQueries[i]);
                            }
                            LiveRows.Top[][] f = new LiveRows.Top[runbook.params.filterQueries()][RowFilter.CELLS];
                            for (int i = 0; i < f.length; i++) {
                                long salt = RowFilter.checkpointSalt(runbook.params.seed(), c, mine.size(), i);
                                for (int cell = 0; cell < RowFilter.CELLS; cell++) {
                                    f[i][cell] = live.top(
                                            lastQueries[i],
                                            K,
                                            RowFilter.cell(cell, salt).allowed(live, lastQueries[i], clusters));
                                }
                            }
                            mine.add(t);
                            filtered.add(f);
                        }
                        case RESTART, KILL -> {
                            if (lastQueries == null)
                                throw new IllegalStateException("a restart before the first checkpoint");
                            LiveRows.Top[] t = new LiveRows.Top[lastQueries.length];
                            for (int i = 0; i < t.length; i++) t[i] = live.top(lastQueries[i], K);
                            atRestarts.add(t);
                        }
                        case BATCH -> op.writes().forEach(live::apply);
                        case SEARCH, FILTERED, PERSIST -> {}
                        default -> live.apply(op);
                    }
                }
                tops.add(mine);
                filteredTops.add(filtered);
                restartTops.add(atRestarts);
            }
            checkpoints = tops.get(0).size();
            restarts = restartTops.get(0).size();
        }
    }

    /** what one arm did with one runbook, summed over the collections */
    static final class Result {
        final Violations violations = new Violations();
        final List<String> failures = new ArrayList<>();
        boolean atomicBatches;
        /** {@link MemoryArm#fullAnswers} */
        boolean fullAnswers;
        /** what the arm says it runs ({@link MemoryArm#about}), or null */
        String about;
        /** the counts of the arm's own work ({@link MemoryArm#counters}), summed over the collections */
        final Map<String, Long> counters = new LinkedHashMap<>();
        /** rows added or replaced (creates, updates, and reuses), deletes, batches, searches of the runbook, and probes */
        long added, deleted, batches, searches, probes;
        /** by checkpoint: the sum of recall over the queries, and their number */
        double[] recallSum;

        long[] recallCount;
        long rowsBuilt, rowsRebuilt, bytesHeld, liveRows;
        /**
         * Distance computations, see {@link DistanceCount} (0 in a build that does not count): in the searches of the checkpoints, the
         * quantized ones among them, and in the writes with their maintenance and the refreshes that make them visible
         * ({@link MemoryArm#refresh}). The searches of probes are in neither.
         */
        long searchDistances, searchQuantized, searchTail, writeDistances;
        /** the searches of the checkpoints */
        long checkpointSearches;
        /** the heap that closing and dropping the arms gave back after a full collection; small collections put it below the noise */
        long heapBytes;
        /** by checkpoint: the shape of the graphs, summed over the collections; no graphs in an arm that has none */
        GraphShape[] shapes;
        /** {@link MemoryArm#fullFilteredAnswers} and {@link MemoryArm#persists} */
        boolean fullFilteredAnswers, persists;
        /** the filtered searches of the runbook, without those of the checkpoints */
        long filteredSearches;
        /**
         * By filter cell, over the filtered searches of the runbook and of the checkpoints: their number, the allowed rows summed over them,
         * and the short answers. Then those of the checkpoints alone, and their distance computations.
         */
        final long[] cellSearches = new long[RowFilter.CELLS],
                cellAllowed = new long[RowFilter.CELLS],
                cellShort = new long[RowFilter.CELLS],
                cellScored = new long[RowFilter.CELLS],
                cellDistances = new long[RowFilter.CELLS];
        /** by checkpoint and filter cell: the sum of recall over the filtered queries, and their number */
        double[][] filteredSum;

        long[][] filteredCount;
        /** by restart of the runbook, summed over the collections */
        Restart[] restarts;
        /**
         * By checkpoint (issue #250), summed over the collections: the live rows searched for with their own vector and no filter, and those
         * that the search did not find ({@link LiveRows#missed}). The searches count no violation and no distance.
         */
        long[] selfQueried, lost;
        /** by checkpoint: the recall of each query of the checkpoint, of all collections, and how many are filled in */
        double[][] queryRecall;

        int[] queryRecallFilled;

        /** the share of the rows searched for at a checkpoint that were not found; 0 when none was searched for */
        double lostShare(int checkpoint) {
            return selfQueried[checkpoint] == 0 ? 0 : (double) lost[checkpoint] / selfQueried[checkpoint];
        }

        /** the share of the queries of a checkpoint with a recall below {@code bound} */
        double shareBelow(int checkpoint, double bound) {
            int n = queryRecallFilled[checkpoint], below = 0;
            for (int i = 0; i < n; i++) if (queryRecall[checkpoint][i] < bound) below++;
            return n == 0 ? 0 : (double) below / n;
        }

        /** the mean recall of the worst {@code share} of the queries of a checkpoint: of the ceil(share * n) lowest, at least one */
        double worstRecall(int checkpoint, double share) {
            int n = queryRecallFilled[checkpoint];
            if (n == 0) return 1;
            double[] sorted = Arrays.copyOf(queryRecall[checkpoint], n);
            Arrays.sort(sorted);
            int worst = Math.max(1, (int) Math.ceil(share * n - 1e-9));
            double sum = 0;
            for (int i = 0; i < worst; i++) sum += sorted[i];
            return sum / worst;
        }

        /** the lowest recall of a query of a checkpoint */
        double queryMinRecall(int checkpoint) {
            return worstRecall(checkpoint, 0);
        }

        double filteredRecall(int checkpoint, int cell) {
            return filteredSum[checkpoint][cell] / filteredCount[checkpoint][cell];
        }

        double recall(int checkpoint) {
            return recallCount[checkpoint] == 0 ? 0 : recallSum[checkpoint] / recallCount[checkpoint];
        }

        double finalRecall() {
            return recall(recallSum.length - 1);
        }

        double lowestRecall() {
            double min = 1;
            for (int i = 0; i < recallSum.length; i++) min = Math.min(min, recall(i));
            return min;
        }

        /** the mean recall of the checkpoints after the one that follows the load, so under churn; the first one's when there is no other */
        double churnMeanRecall() {
            if (recallSum.length == 1) return recall(0);
            double sum = 0;
            for (int i = 1; i < recallSum.length; i++) sum += recall(i);
            return sum / (recallSum.length - 1);
        }
    }

    /** what one restart of the runbook did, summed over the collections */
    static final class Restart {
        /** whether the arm stopped without persisting ({@link Runbook.Kind#KILL}) */
        boolean kill;
        /**
         * The rows live at the restart; the rows of the writes that the host applied again after an arm opened what it persisted; the rows
         * that the host loaded into an arm that persists nothing; the rows that were put into a graph for either; and the distance
         * computations from the open until the arm could answer.
         */
        long liveRows, writesReplayed, rowsReloaded, rowsBuilt, distances;
        /** the violations of every kind that the searches before the stop and after the open counted, failing or not */
        long violations;
        /** the queries scored before the stop and again after the open, and the sums of their recall */
        long queries;

        double recallBefore, recallAfter;
    }

    /**
     * Replays every collection of the runbook into an arm of its own from {@code open}. The arms stay open until the whole runbook is done,
     * as the collections of a host do, and are closed before the method returns.
     */
    static Result run(Runbook runbook, Answers answers, Supplier<MemoryArm> open, int probeEvery) {
        return run(runbook, answers, open, probeEvery, SELF_QUERIES);
    }

    /**
     * {@link #run(Runbook, Answers, Supplier, int)}, and at every checkpoint, after its other searches, up to {@code selfQueries} live rows
     * of each collection are searched for with their own vector (0: none).
     */
    static Result run(Runbook runbook, Answers answers, Supplier<MemoryArm> open, int probeEvery, int selfQueries) {
        if (selfQueries < 0) throw new IllegalArgumentException("selfQueries must be 0 or more");
        Result r = new Result();
        r.selfQueried = new long[answers.checkpoints];
        r.lost = new long[answers.checkpoints];
        r.queryRecall = new double[answers.checkpoints][];
        for (int i = 0; i < answers.checkpoints; i++) r.queryRecall[i] = new double[answers.queriesAt(i)];
        r.queryRecallFilled = new int[answers.checkpoints];
        r.recallSum = new double[answers.checkpoints];
        r.recallCount = new long[answers.checkpoints];
        r.shapes = new GraphShape[answers.checkpoints];
        for (int i = 0; i < r.shapes.length; i++) r.shapes[i] = new GraphShape();
        r.filteredSum = new double[answers.checkpoints][RowFilter.CELLS];
        r.filteredCount = new long[answers.checkpoints][RowFilter.CELLS];
        r.restarts = new Restart[answers.restarts];
        for (int i = 0; i < r.restarts.length; i++) r.restarts[i] = new Restart();
        List<MemoryArm> arms = new ArrayList<>();
        try {
            replayAll(runbook, answers, open, probeEvery, selfQueries, r, arms);
            long held = usedHeap();
            arms.forEach(MemoryArm::close);
            arms.clear();
            r.heapBytes = held - usedHeap();
        } finally {
            arms.forEach(MemoryArm::close);
        }
        return r;
    }

    /** its own method, so that no local variable keeps an arm reachable when the heap is measured */
    private static void replayAll(
            Runbook runbook,
            Answers answers,
            Supplier<MemoryArm> open,
            int probeEvery,
            int selfQueries,
            Result r,
            List<MemoryArm> arms) {
        for (int c = 0; c < runbook.collections.size(); c++) {
            MemoryArm arm = open.get();
            arms.add(arm);
            r.atomicBatches = arm.atomicBatches();
            r.fullAnswers = arm.fullAnswers();
            r.fullFilteredAnswers = arm.fullFilteredAnswers();
            r.persists = arm.persists();
            Replayed replayed = new Replayed(
                    arm, open, r, answers, runbook.params.seed(), Runbook.centres(runbook.params, c), probeEvery, c);
            replayed.selfQueries = selfQueries;
            replayed.replay(runbook.collections.get(c));
            arm = replayed.arm; // a restart of an arm that persists nothing opened another one
            arms.set(c, arm);
            tally(r, arm, c);
            r.bytesHeld += arm.bytesHeld();
            r.about = arm.about();
        }
    }

    /** adds to the result what an arm counted over its life, when its replay is done or a restart is about to close it */
    private static void tally(Result r, MemoryArm arm, int collection) {
        if (arm.failure() != null)
            r.failures.add("collection " + collection + ": the maintenance failed: " + arm.failure());
        r.rowsBuilt += arm.rowsBuilt();
        r.rowsRebuilt += arm.rowsRebuilt();
        arm.counters().forEach((key, value) -> r.counters.merge(key, value, Long::sum));
    }

    /**
     * The ids that a checkpoint searches for: all of {@code ids} when they are at most {@code limit}, otherwise the {@code limit} ids with
     * the smallest hash of the salt and the id, in increasing order. The ids are the live ones, so the sample is the same for every arm.
     */
    static long[] sample(long[] ids, int limit, long salt) {
        if (ids.length <= limit) return ids;
        long[][] byHash = new long[ids.length][];
        for (int i = 0; i < ids.length; i++) byHash[i] = new long[] {Bench.mix(salt + ids[i]), ids[i]};
        Arrays.sort(byHash, (a, b) -> a[0] != b[0] ? Long.compare(a[0], b[0]) : Long.compare(a[1], b[1]));
        long[] picked = new long[limit];
        for (int i = 0; i < limit; i++) picked[i] = byHash[i][1];
        Arrays.sort(picked);
        return picked;
    }

    private static long usedHeap() {
        for (int i = 0; i < 3; i++) System.gc();
        return ManagementFactory.getMemoryMXBean().getHeapMemoryUsage().getUsed();
    }

    /** the replay of one collection */
    private static final class Replayed {
        private MemoryArm arm;
        private final Supplier<MemoryArm> open;
        private final Result r;
        private final List<LiveRows.Top[]> tops, restartTops;
        private final List<LiveRows.Top[][]> filteredTops;
        private final long seed;
        private final float[][] centres;
        private final RowFilter.Clusters clusters;
        private final int probeEvery, collection;
        private final String name;
        private final LiveRows live = new LiveRows();
        /** every id that the collection has held, and the writes since the last persist, as a host's log would keep them */
        private final Set<Long> everHeld = new TreeSet<>();

        private final List<Runbook.Op> unpersisted = new ArrayList<>();
        private float[][] lastQueries;
        private long singleWrites;
        private int checkpoint, restart;
        /** see {@link MemoryReplay#run(Runbook, Answers, Supplier, int, int)} */
        private int selfQueries;

        private String where;

        Replayed(
                MemoryArm arm,
                Supplier<MemoryArm> open,
                Result r,
                Answers answers,
                long seed,
                float[][] centres,
                int probeEvery,
                int collection) {
            this.arm = arm;
            this.open = open;
            this.r = r;
            this.tops = answers.tops.get(collection);
            this.filteredTops = answers.filteredTops.get(collection);
            this.restartTops = answers.restartTops.get(collection);
            this.seed = seed;
            this.centres = centres;
            this.clusters = new RowFilter.Clusters(centres);
            this.probeEvery = probeEvery;
            this.collection = collection;
            this.name = "collection " + collection;
        }

        void replay(List<Runbook.Op> ops) {
            for (int i = 0; i < ops.size(); i++) {
                Runbook.Op op = ops.get(i);
                where = name + " operation " + i + " (" + op.kind() + ")";
                switch (op.kind()) {
                    case SEARCH -> {
                        r.violations.searchAnswer(live, op.vec(), search(op.vec(), K, null), K, where);
                        r.searches++;
                    }
                    case FILTERED -> filtered(op);
                    case CHECKPOINT -> checkpoint(op.queries());
                    case PERSIST -> persist();
                    case RESTART, KILL -> restart(op.kind() == Runbook.Kind.KILL);
                    case BATCH -> {
                        batch(op.writes());
                        log(op, op.writes());
                    }
                    default -> {
                        single(op);
                        log(op, List.of(op));
                    }
                }
            }
            r.liveRows += live.size();
        }

        private void log(Runbook.Op op, List<Runbook.Op> writes) {
            for (Runbook.Op w : writes) everHeld.add(w.id());
            unpersisted.add(op);
        }

        private void filtered(Runbook.Op op) {
            long[] allowed = op.filter().allowed(live, op.vec(), clusters);
            Hit[] hits = search(op.vec(), K, Violations.only(allowed));
            boolean isShort = r.violations.filteredAnswer(live, op.vec(), hits, allowed, K, where);
            count(op.filter().cell(), allowed.length, isShort);
            r.filteredSearches++;
        }

        private void count(int cell, int allowed, boolean isShort) {
            r.cellSearches[cell]++;
            r.cellAllowed[cell] += allowed;
            if (isShort) r.cellShort[cell]++;
        }

        /** the filtered searches of a checkpoint: each of the first queries under every cell, scored against the exact answer of its set */
        private void scoreFiltered(float[][] queries) {
            LiveRows.Top[][] truth = filteredTops.get(checkpoint);
            for (int i = 0; i < truth.length; i++) {
                float[] q = queries[i];
                long salt = RowFilter.checkpointSalt(seed, collection, checkpoint, i);
                for (int cell = 0; cell < RowFilter.CELLS; cell++) {
                    long[] allowed = RowFilter.cell(cell, salt).allowed(live, q, clusters);
                    SizedIdFilter only = Violations.only(allowed);
                    refresh();
                    long before = DistanceCount.soFar();
                    Hit[] hits = arm.checkpointSearch(q, K, only);
                    r.cellDistances[cell] += DistanceCount.soFar() - before;
                    r.cellScored[cell]++;
                    count(
                            cell,
                            allowed.length,
                            r.violations.filteredAnswer(live, q, hits, allowed, K, where + " filtered query " + i));
                    Hit[] inside =
                            Arrays.stream(hits).filter(h -> only.test(h.id())).toArray(Hit[]::new);
                    r.filteredSum[checkpoint][cell] += live.recall(truth[i][cell], q, inside);
                    r.filteredCount[checkpoint][cell]++;
                }
            }
        }

        private void persist() {
            if (arm.persists()) {
                long before = DistanceCount.soFar();
                arm.persist();
                r.writeDistances += DistanceCount.soFar() - before;
            }
            unpersisted.clear();
        }

        /**
         * A clean restart or a kill. The queries of the last checkpoint are scored before the stop and after the open. An arm that persists
         * opens what it wrote last, which a clean restart writes right before, and gets the writes since then again. An arm that persists
         * nothing is closed, and a new one is loaded from the live rows in the order of their ids. Then every id that the collection has held
         * is probed: a live one has to be found with its current vector, and a deleted one must not come back.
         */
        private void restart(boolean kill) {
            Restart x = r.restarts[restart];
            x.kill = kill;
            LiveRows.Top[] truth = restartTops.get(restart++);
            long counted = r.violations.total();
            x.recallBefore += score(truth, " before the stop");
            if (!kill) persist();
            long built, rebuilt = 0, from;
            if (arm.persists()) {
                built = arm.rowsBuilt();
                rebuilt = arm.rowsRebuilt();
                from = DistanceCount.soFar();
                arm.reopen();
                for (Runbook.Op op : unpersisted) x.writesReplayed += applyAgain(op);
                arm.refresh();
                x.distances += DistanceCount.soFar() - from;
                built = arm.rowsBuilt() - built;
                rebuilt = arm.rowsRebuilt() - rebuilt;
            } else {
                tally(r, arm, collection);
                MemoryArm old = arm;
                arm = open.get();
                arm.replaces(old);
                old.close();
                from = DistanceCount.soFar();
                for (long id : live.ids()) {
                    arm.put(id, live.vector(id));
                    arm.maintain();
                    x.rowsReloaded++;
                }
                arm.refresh();
                x.distances += DistanceCount.soFar() - from;
                built = arm.rowsBuilt();
                rebuilt = arm.rowsRebuilt();
            }
            // what the restart built is no work of the writes of the runbook
            x.rowsBuilt += built;
            r.rowsBuilt -= built;
            r.rowsRebuilt -= rebuilt;
            long[] ids = everHeld.stream().mapToLong(Long::longValue).toArray();
            for (int i = 0; i < ids.length; i += PROBED_AT_ONCE)
                probe(lastQueries[0], Arrays.copyOfRange(ids, i, Math.min(ids.length, i + PROBED_AT_ONCE)));
            x.recallAfter += score(truth, " after the open");
            x.queries += truth.length;
            x.liveRows += live.size();
            x.violations += r.violations.total() - counted;
        }

        /** a write or a batch of the log again, as the host applies it to an index that opened an older state; returns its rows */
        private int applyAgain(Runbook.Op op) {
            List<Runbook.Op> writes = op.kind() == Runbook.Kind.BATCH ? op.writes() : List.of(op);
            if (op.kind() == Runbook.Kind.BATCH && arm.atomicBatches()) {
                arm.applyBatch(writes);
            } else {
                for (Runbook.Op w : writes) {
                    if (w.kind() == Runbook.Kind.DELETE) arm.delete(w.id());
                    else arm.put(w.id(), w.vec());
                }
            }
            arm.maintain();
            return writes.size();
        }

        /** searches the queries of the last checkpoint and returns the sum of their recall */
        private double score(LiveRows.Top[] truth, String when) {
            double sum = 0;
            for (int i = 0; i < truth.length; i++) {
                Hit[] hits = search(lastQueries[i], K, null);
                r.violations.searchAnswer(live, lastQueries[i], hits, K, where + when + " query " + i);
                sum += live.recall(truth[i], lastQueries[i], hits);
            }
            return sum;
        }

        private void checkpoint(float[][] queries) {
            maintain();
            long before = DistanceCount.soFar();
            arm.beforeCheckpoint();
            r.writeDistances += DistanceCount.soFar() - before;
            arm.describe(r.shapes[checkpoint], centres);
            for (int i = 0; i < queries.length; i++) {
                float[] q = queries[i];
                refresh();
                long full = DistanceCount.fullSoFar(),
                        quantized = DistanceCount.quantizedSoFar(),
                        tail = DistanceCount.tailSoFar();
                Hit[] hits = arm.checkpointSearch(q, K, null);
                r.searchTail += DistanceCount.tailSoFar() - tail;
                quantized = DistanceCount.quantizedSoFar() - quantized;
                r.searchDistances += DistanceCount.fullSoFar() - full + quantized;
                r.searchQuantized += quantized;
                r.checkpointSearches++;
                r.violations.searchAnswer(live, q, hits, K, where + " query " + i);
                double recall = live.recall(tops.get(checkpoint)[i], q, hits);
                r.recallSum[checkpoint] += recall;
                r.recallCount[checkpoint]++;
                r.queryRecall[checkpoint][r.queryRecallFilled[checkpoint]++] = recall;
            }
            scoreFiltered(queries);
            selfQueries();
            lastQueries = queries;
            checkpoint++;
        }

        /**
         * After the other searches of a checkpoint, each sampled live row is searched for with its own vector, without a filter, as the
         * search of the checkpoint does it (issue #250). These searches count no violation and no distance, so every other figure of the
         * run stays what it is without them. The refresh finds nothing to do after the searches of the checkpoint.
         */
        private void selfQueries() {
            if (selfQueries == 0) return;
            refresh();
            long[] ids = sample(live.ids(), selfQueries, RowFilter.salt(seed, collection, Long.MIN_VALUE + checkpoint));
            for (long id : ids) {
                if (live.missed(id, arm.checkpointSearch(live.vector(id), K, null), K)) r.lost[checkpoint]++;
            }
            r.selfQueried[checkpoint] += ids.length;
        }

        private void write(Runbook.Op w) {
            long before = DistanceCount.soFar();
            if (w.kind() == Runbook.Kind.DELETE) {
                arm.delete(w.id());
                r.deleted++;
            } else {
                arm.put(w.id(), w.vec());
                r.added++;
            }
            r.writeDistances += DistanceCount.soFar() - before;
        }

        private void maintain() {
            long before = DistanceCount.soFar();
            arm.maintain();
            r.writeDistances += DistanceCount.soFar() - before;
        }

        /** {@link MemoryArm#refresh}, with what it computes counted as write work: it is what a write leaves to the next search */
        private void refresh() {
            long before = DistanceCount.soFar();
            arm.refresh();
            r.writeDistances += DistanceCount.soFar() - before;
        }

        /** a search outside the checkpoints, which must see every write before it */
        private Hit[] search(float[] q, int k, LongPredicate allow) {
            refresh();
            return arm.search(q, k, allow);
        }

        private void single(Runbook.Op w) {
            float[] old = live.vector(w.id());
            write(w);
            maintain();
            live.apply(w);
            // a delete is probed with the vector that the id had, so that an index which kept it returns it
            if (singleWrites++ % probeEvery == 0) probe(w.vec() != null ? w.vec() : old, new long[] {w.id()});
        }

        private void probe(float[] q, long[] ids) {
            r.violations.probeAnswer(live, q, ids, search(q, ids.length, Violations.only(ids)), where + " probe");
            r.probes++;
        }

        private void batch(List<Runbook.Op> writes) {
            int n = writes.size();
            long[] ids = new long[n];
            float[][] before = new float[n][], after = new float[n][];
            for (int i = 0; i < n; i++) {
                Runbook.Op w = writes.get(i);
                ids[i] = w.id();
                before[i] = live.vector(w.id());
                after[i] = w.vec();
            }
            float[] q = after[0] != null ? after[0] : before[0];
            boolean part = false;
            if (arm.atomicBatches()) {
                part = watched(q, ids, before, after, writes);
                for (Runbook.Op w : writes) {
                    if (w.kind() == Runbook.Kind.DELETE) r.deleted++;
                    else r.added++;
                }
            } else {
                SizedIdFilter only = Violations.only(ids);
                for (int i = 0; i < n; i++) {
                    write(writes.get(i));
                    if (i < n - 1) part |= Violations.showsPart(q, ids, before, after, search(q, n, only));
                }
            }
            maintain();
            writes.forEach(live::apply);
            r.batches++;
            if (part) r.violations.add(Violations.Kind.PART_OF_BATCH, where + " of " + n + " writes was seen in part");
            probe(q, ids);
        }

        /** applies a batch while a second thread searches for its ids, and says whether one of those searches saw it in part */
        private boolean watched(float[] q, long[] ids, float[][] before, float[][] after, List<Runbook.Op> writes) {
            AtomicBoolean done = new AtomicBoolean(), part = new AtomicBoolean();
            AtomicReference<Throwable> error = new AtomicReference<>();
            CountDownLatch started = new CountDownLatch(1);
            SizedIdFilter only = Violations.only(ids);
            AtomicLong refreshed = new AtomicLong(); // what the refreshes of the watching thread computed
            Thread watcher = new Thread(
                    () -> {
                        try {
                            do {
                                long counted = DistanceCount.soFar(); // of the watching thread
                                arm.refresh();
                                refreshed.addAndGet(DistanceCount.soFar() - counted);
                                if (Violations.showsPart(q, ids, before, after, arm.search(q, ids.length, only)))
                                    part.set(true);
                                started.countDown();
                            } while (!done.get());
                        } catch (Throwable t) {
                            error.set(t);
                        } finally {
                            started.countDown();
                        }
                    },
                    "batch-watcher");
            watcher.start();
            try {
                started.await();
                try {
                    long counted =
                            DistanceCount
                                    .soFar(); // of this thread only, so the searches of the watching thread are not
                    // counted
                    arm.applyBatch(writes);
                    r.writeDistances += DistanceCount.soFar() - counted;
                } finally {
                    done.set(true);
                    watcher.join();
                    r.writeDistances += refreshed.get();
                }
            } catch (InterruptedException e) {
                Thread.currentThread().interrupt();
                throw new IllegalStateException("interrupted while a batch was applied", e);
            }
            if (error.get() != null)
                throw new IllegalStateException(where + ": a search beside the batch failed", error.get());
            return part.get();
        }
    }
}
