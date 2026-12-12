package ai.humem.tiervec;

import java.io.IOException;
import java.lang.reflect.Field;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.concurrent.atomic.AtomicInteger;
import java.util.function.IntFunction;
import java.util.function.LongPredicate;

/**
 * Why rows lose all ways in (docs/SCREEN-IDEAS.md, issue #161). It replays the long churn of the screen into one live {@link GraphIndex},
 * driven as the arm {@code graph-a10} of the benchmark drives it, takes the layer-0 graph before and after every {@code consolidate()}, and
 * compares each graph with the one before it. So every change is one of two phases: {@code writes}, the adds and deletes since the last
 * consolidation, and {@code consolidate}. A row is newly cut off when the walk from the entry reached it before and does not now. For those
 * rows the later graph is walked again with one change undone at a time: the rows that the phase removed are walked as they were
 * ({@code cutSavedByDeadRows}), the dropped edges between rows that live in both graphs are put back ({@code cutSavedByPrunedEdges}), both
 * ({@code cutSavedByBoth}), or the walk starts at the entry of the earlier graph ({@code cutSavedByOldEntry}). Each column counts the newly
 * cut rows that this walk reaches. Nothing is timed. The files are {@code trace.tsv} (one row per comparison), {@code result.txt}, and
 * {@code summary.md}.
 */
public final class ConnectivityTrace {
    private static final String[] SUMS = {
        "newlyCut",
        "reconnected",
        "cutSavedByDeadRows",
        "cutSavedByPrunedEdges",
        "cutSavedByBoth",
        "cutSavedByOldEntry",
        "edgesPruned",
        "edgesSourceGone",
        "edgesTargetGone",
        "edgesGained",
        "crossPruned",
        "crossSourceGone",
        "crossTargetGone",
        "crossGained"
    };

    private ConnectivityTrace() {}

    public static void main(String[] args) throws IOException {
        Map<String, String> o = new LinkedHashMap<>(Map.of(
                "seed", "1", "rows", "10000", "turnover", "15", "checkpoints", "15", "out", "target/connectivity/out"));
        for (int i = 0; i + 1 < args.length; i += 2) {
            if (!args[i].startsWith("--") || o.put(args[i].substring(2), args[i + 1]) == null)
                throw new IllegalArgumentException("bad option " + args[i]);
        }
        int dim = 768;
        // the data and the write mix of the screen, and the shape a10k (AgentMemory)
        Runbook.Params params = new Runbook.Params(
                Long.parseLong(o.get("seed")),
                dim,
                Integer.parseInt(o.get("rows")),
                1,
                Double.parseDouble(o.get("turnover")),
                8,
                0.125,
                Integer.parseInt(o.get("checkpoints")),
                100,
                50,
                dim);
        Path out = Path.of(o.get("out"));
        Files.createDirectories(out);
        Path file = out.resolve("trace.runbook");
        String sha = Runbook.generate(params).write(file);
        Runbook.Read read = Runbook.read(file);
        MemoryReplay.Answers answers = new MemoryReplay.Answers(read.runbook());
        List<String> trace = new ArrayList<>(), result = new ArrayList<>();
        trace.add("event\tphase\twrites\tlive\tunreached\tlistedByNone\tbornUnreached\t" + String.join("\t", SUMS)
                + "\tcrossEdges\tentryChanged\tentryCluster\tunreachedByCluster");
        result.add("RUN lanes=" + Kern.lanes() + " kernels=" + (Kernels.VECTOR ? "vector" : "scalar")
                + " runbookSha256=" + sha + " " + params.describe());
        Traced arm = new Traced(dim, Runbook.centres(read.runbook().params, 0), trace);
        // no searches by the rows' own vectors (issue #250): the trace reports none, and they would only add time
        MemoryReplay.Result r = MemoryReplay.run(read.runbook(), answers, () -> arm, 10, 0);
        result.add("REPLAY violations=" + r.violations.failing(r.atomicBatches, r.fullAnswers) + " added=" + r.added
                + " deleted=" + r.deleted
                + Bench.f(" recallChurnMean=%.4f recallFinal=%.4f", r.churnMeanRecall(), r.finalRecall()));
        arm.sums.forEach((phase, sum) -> {
            StringBuilder b = new StringBuilder("SUM phase=" + phase + " comparisons=" + arm.comparisons.get(phase));
            for (int i = 0; i < SUMS.length; i++)
                b.append(' ').append(SUMS[i]).append('=').append(sum[i]);
            result.add(b.toString());
        });
        for (int i = 0; i < r.shapes.length; i++)
            result.add("CHECKPOINT n=" + i + " unreached=" + r.shapes[i].unreached + " listedByNone="
                    + r.shapes[i].listedByNone);
        Files.write(out.resolve("trace.tsv"), trace);
        Files.write(out.resolve("result.txt"), result);
        List<String> summary = new ArrayList<>(List.of("## Connectivity trace, seed " + o.get("seed"), "", "```"));
        summary.addAll(result);
        summary.add("```");
        Files.write(out.resolve("summary.md"), summary);
        result.forEach(System.out::println);
        Files.delete(file);
    }

    /**
     * The layer-0 graph at one moment. {@code serial} numbers the node in a slot, so a slot that was used again is another node. A walk goes
     * through a node that is {@code passable}: a live one, or a deleted one that no consolidation has removed.
     */
    private record Snapshot(
            int n,
            int[] serial,
            boolean[] live,
            boolean[] passable,
            int[][] list,
            int[] cluster,
            boolean[] reached,
            int entry) {}

    /** which nodes the walk from {@code start} reaches, through the passable ones */
    private static boolean[] walk(int start, boolean[] passable, IntFunction<int[]> list) {
        int n = passable.length;
        boolean[] reached = new boolean[n];
        if (start < 0 || start >= n) return reached;
        int[] queue = new int[n];
        int head = 0, tail = 0;
        queue[tail++] = start;
        reached[start] = true;
        while (head < tail) {
            int u = queue[head++];
            if (!passable[u]) continue;
            for (int v : list.apply(u)) {
                if (v < n && !reached[v]) {
                    reached[v] = true;
                    queue[tail++] = v;
                }
            }
        }
        return reached;
    }

    /** the entries of {@code now} and, after them, those of {@code before} that {@code keep} marks */
    private static int[] with(int[] now, int[] before, boolean[] keep) {
        int[] out = Arrays.copyOf(now, now.length + before.length);
        int m = now.length;
        for (int v : before) if (v < keep.length && keep[v]) out[m++] = v;
        return Arrays.copyOf(out, m);
    }

    /** the arm {@code graph} of the benchmark with its default settings, and the comparisons */
    private static final class Traced implements MemoryArm {
        private final GraphIndex index;
        private final float[][] centres;
        private final List<String> trace;
        private final Map<Long, Integer> ids;
        final Map<String, long[]> sums = new LinkedHashMap<>();
        final Map<String, Integer> comparisons = new LinkedHashMap<>();
        private int[] serial = new int[1024];
        private int adds, events;
        private Snapshot last;

        @SuppressWarnings("unchecked")
        Traced(int dim, float[][] centres, List<String> trace) {
            this.index = new GraphIndex(dim, Metric.COSINE);
            this.centres = centres;
            this.trace = trace;
            this.ids = (Map<Long, Integer>) read("idMap");
        }

        @Override
        public void put(long id, float[] v) {
            index.add(id, v);
            int o = ids.get(id);
            if (o >= serial.length) serial = Arrays.copyOf(serial, Math.max(o + 1, serial.length * 2));
            serial[o] = ++adds;
        }

        @Override
        public void delete(long id) {
            index.delete(id);
        }

        @Override
        public void maintain() {
            int dead = index.tombstoneCount();
            if (!(dead > 0 && dead > 0.2 * index.size())) return;
            if (last == null) throw new IllegalStateException("a consolidation before the first checkpoint");
            Snapshot before = snapshot();
            compare("writes", last, before);
            index.consolidate();
            last = snapshot();
            compare("consolidate", before, last);
        }

        @Override
        public Hit[] search(float[] q, int k, LongPredicate allow) {
            return index.search(q, k, allow);
        }

        /** a checkpoint: the first one after the load starts the comparisons; a later one is compared with the last consolidation */
        @Override
        public void describe(GraphShape shape, float[][] unused) {
            shape.add(index, centres);
            Snapshot now = snapshot();
            if (last == null) last = now;
            compare("checkpoint", last, now);
        }

        @Override
        public long bytesHeld() {
            return index.bytesHeld();
        }

        @Override
        public void close() {
            index.close();
        }

        private Object read(String name) {
            try {
                Field f = GraphIndex.class.getDeclaredField(name);
                f.setAccessible(true);
                return f.get(index);
            } catch (ReflectiveOperationException e) {
                throw new IllegalStateException("GraphIndex has no readable field " + name, e);
            }
        }

        private Snapshot snapshot() {
            GraphIndex.Chunk[] chunks = (GraphIndex.Chunk[]) read("chunks");
            int n = ((AtomicInteger) read("nextOrd")).get();
            GraphIndex.Entry entry = (GraphIndex.Entry) read("entry");
            int dim = index.dim();
            boolean[] live = new boolean[n], passable = new boolean[n];
            int[][] list = new int[n][];
            int[] cluster = new int[n];
            for (int o = 0; o < n; o++) {
                GraphIndex.Chunk c = chunks[o >>> GraphIndex.CHUNK_SHIFT];
                int off = o & GraphIndex.MASK;
                live[o] = c.state[off] == GraphIndex.LIVE;
                passable[o] = live[o] || c.state[off] == GraphIndex.DELETED;
                int[][] layers = c.links[off];
                list[o] = layers == null || layers.length == 0 ? GraphIndex.EMPTY : layers[0];
                if (passable[o])
                    cluster[o] = GraphShape.cluster(Arrays.copyOfRange(c.vec, off * dim, (off + 1) * dim), centres);
            }
            int at = entry == null ? -1 : entry.node();
            boolean[] reached = walk(at, passable, o -> list[o]);
            return new Snapshot(n, Arrays.copyOf(serial, n), live, passable, list, cluster, reached, at);
        }

        private static boolean holds(int[] list, int v) {
            for (int x : list) if (x == v) return true;
            return false;
        }

        /** whether the slot holds the same node in both graphs, live in both */
        private static boolean stays(Snapshot a, Snapshot b, int o) {
            return o < a.n() && o < b.n() && a.serial()[o] == b.serial()[o] && a.live()[o] && b.live()[o];
        }

        private void compare(String phase, Snapshot a, Snapshot b) {
            long[] t = new long[SUMS.length];
            boolean[] cut = new boolean[b.n()];
            long live = 0, unreached = 0, born = 0, crossEdges = 0;
            long[] liveBy = new long[centres.length], lostBy = new long[centres.length];
            boolean[] held = new boolean[b.n()];
            for (int o = 0; o < b.n(); o++) {
                if (!b.live()[o]) continue;
                live++;
                liveBy[b.cluster()[o]]++;
                if (!b.reached()[o]) {
                    unreached++;
                    lostBy[b.cluster()[o]]++;
                }
                if (stays(a, b, o)) {
                    if (a.reached()[o] && !b.reached()[o]) {
                        cut[o] = true;
                        t[0]++;
                    }
                    if (!a.reached()[o] && b.reached()[o]) t[1]++;
                } else if (!b.reached()[o]) {
                    born++;
                }
            }
            if (t[0] > 0) undo(a, b, cut, t);
            for (int u = 0; u < a.n(); u++) {
                if (!a.live()[u]) continue;
                boolean source = stays(a, b, u);
                for (int v : a.list()[u]) {
                    if (v >= a.n() || !a.live()[v]) continue;
                    boolean target = stays(a, b, v);
                    int cross = a.cluster()[u] != a.cluster()[v] ? 1 : 0;
                    if (!source) {
                        if (target) {
                            t[7]++;
                            t[11] += cross;
                        }
                    } else if (!target) {
                        t[8]++;
                        t[12] += cross;
                    } else if (!holds(b.list()[u], v)) {
                        t[6]++;
                        t[10] += cross;
                    }
                }
            }
            for (int u = 0; u < b.n(); u++) {
                if (!b.live()[u]) continue;
                for (int v : b.list()[u]) {
                    if (v >= b.n() || !b.live()[v]) continue;
                    held[v] = true;
                    int cross = b.cluster()[u] != b.cluster()[v] ? 1 : 0;
                    crossEdges += cross;
                    if (!(stays(a, b, u) && stays(a, b, v) && holds(a.list()[u], v))) {
                        t[9]++;
                        t[13] += cross;
                    }
                }
            }
            long listedByNone = 0;
            for (int o = 0; o < b.n(); o++) if (b.live()[o] && !held[o]) listedByNone++;
            boolean changed = a.entry() != b.entry()
                    || (b.entry() >= 0 && b.entry() < a.n() && a.serial()[b.entry()] != b.serial()[b.entry()]);
            StringBuilder by = new StringBuilder();
            for (int c = 0; c < centres.length; c++)
                by.append(c == 0 ? "" : ",").append(lostBy[c]).append('/').append(liveBy[c]);
            StringBuilder row = new StringBuilder(events + "\t" + phase + "\t" + adds + "\t" + live + "\t" + unreached
                    + "\t" + listedByNone + "\t" + born);
            for (long x : t) row.append('\t').append(x);
            row.append('\t')
                    .append(crossEdges)
                    .append('\t')
                    .append(changed ? 1 : 0)
                    .append('\t')
                    .append(b.entry() >= 0 && b.live()[b.entry()] ? b.cluster()[b.entry()] : -1)
                    .append('\t')
                    .append(by);
            trace.add(row.toString());
            events++;
            if (!phase.equals("checkpoint")) {
                long[] sum = sums.computeIfAbsent(phase, x -> new long[SUMS.length]);
                for (int i = 0; i < t.length; i++) sum[i] += t[i];
                comparisons.merge(phase, 1, Integer::sum);
            }
        }

        /** counts, into t[2] to t[5], the newly cut rows that the later graph reaches when one kind of change is undone */
        private static void undo(Snapshot a, Snapshot b, boolean[] cut, long[] t) {
            int n = b.n();
            boolean[] gone = new boolean[n],
                    same = new boolean[n],
                    walkable = b.passable().clone();
            for (int o = 0; o < n; o++) {
                same[o] = stays(a, b, o);
                gone[o] = o < a.n() && a.passable()[o] && !b.passable()[o];
                walkable[o] |= gone[o];
            }
            IntFunction<int[]> dead =
                    o -> gone[o] ? a.list()[o] : same[o] ? with(b.list()[o], a.list()[o], gone) : b.list()[o];
            IntFunction<int[]> pruned = o -> same[o] ? with(b.list()[o], a.list()[o], same) : b.list()[o];
            IntFunction<int[]> both = o -> gone[o]
                    ? a.list()[o]
                    : same[o] ? with(with(b.list()[o], a.list()[o], gone), a.list()[o], same) : b.list()[o];
            boolean[] byDead = walk(b.entry(), walkable, dead),
                    byPruned = walk(b.entry(), b.passable(), pruned),
                    byBoth = walk(b.entry(), walkable, both);
            boolean oldWalks = a.entry() >= 0 && a.entry() < n && b.passable()[a.entry()];
            boolean[] byOld = walk(oldWalks ? a.entry() : -1, b.passable(), o -> b.list()[o]);
            for (int o = 0; o < n; o++) {
                if (!cut[o]) continue;
                if (byDead[o]) t[2]++;
                if (byPruned[o]) t[3]++;
                if (byBoth[o]) t[4]++;
                if (byOld[o]) t[5]++;
            }
        }
    }
}
