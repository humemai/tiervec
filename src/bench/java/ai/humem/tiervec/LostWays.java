package ai.humem.tiervec;

import java.io.BufferedWriter;
import java.io.IOException;
import java.io.OutputStreamWriter;
import java.io.PrintWriter;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.HashMap;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.function.IntFunction;
import java.util.function.LongPredicate;
import java.util.zip.GZIPOutputStream;

/**
 * The rows that the long churn loses, row by row against the rebuild (issue #161). Research only: it needs the hooks of GraphIndex on this
 * branch. One live graph is driven as the arm {@code graph-a10} drives it. After every change of the layer-0 graph the set of rows that the
 * walk from the entry reaches is kept up to date, so the operation that cuts a row off is known. At every checkpoint a graph is rebuilt from
 * the same rows as the arm {@code rebuild} builds it, and each lost row is described in {@code rows.tsv.gz}. {@code cuts.tsv} has one line
 * per operation that cut rows off, {@code stats.tsv} the figures of each checkpoint, and {@code result.txt} the checks.
 */
public final class LostWays {
    private static final int NEVER = -1, BORN = 20, REV_REJECTED = 21, FORCE_ORPHAN = 22, SOURCE_DELETED = 23;

    private LostWays() {}

    private static String name(int kind) {
        return switch (kind) {
            case GraphIndex.REV_APPEND -> "insert-reverse-append";
            case GraphIndex.REV_PRUNE -> "insert-reverse-prune";
            case GraphIndex.FORCE -> "insert-forced-link";
            case GraphIndex.REPAIR -> "consolidate-refill";
            case GraphIndex.ENTRY_INSERT -> "insert-new-entry";
            case GraphIndex.CON_ENTRY -> "consolidate-new-entry";
            case GraphIndex.CON_REMOVED -> "consolidate-mark-removed";
            case GraphIndex.CON_END -> "consolidate-end";
            case GraphIndex.ADD_END -> "add-end";
            case BORN -> "born";
            case REV_REJECTED -> "born-no-reverse-link";
            case FORCE_ORPHAN -> "consolidate-orphan-repair";
            case SOURCE_DELETED -> "source-deleted";
            case NEVER -> "none";
            default -> "kind-" + kind;
        };
    }

    public static void main(String[] args) throws IOException {
        Map<String, String> o = new LinkedHashMap<>(Map.of("seed", "1", "rows", "10000", "turnover", "15", "checkpoints", "15", "out", "target/lost-ways/out"));
        for (int i = 0; i + 1 < args.length; i += 2) {
            if (!args[i].startsWith("--") || o.put(args[i].substring(2), args[i + 1]) == null) throw new IllegalArgumentException("bad option " + args[i]);
        }
        int dim = 768;
        // the data and the write mix of the screen, and the shape a10k (AgentMemory), as ConnectivityTrace has them
        Runbook.Params params = new Runbook.Params(Long.parseLong(o.get("seed")), dim, Integer.parseInt(o.get("rows")), 1,
                Double.parseDouble(o.get("turnover")), 8, 0.125, Integer.parseInt(o.get("checkpoints")), 100, 50, dim);
        Path out = Path.of(o.get("out"));
        Files.createDirectories(out);
        Path file = out.resolve("trace.runbook");
        String sha = Runbook.generate(params).write(file);
        Runbook.Read read = Runbook.read(file);
        MemoryReplay.Answers answers = new MemoryReplay.Answers(read.runbook());
        List<String> result = new ArrayList<>();
        result.add("RUN lanes=" + Kern.lanes() + " kernels=" + (Kernels.VECTOR ? "vector" : "scalar") + " runbookSha256=" + sha + " " + params.describe());
        try (PrintWriter rows = new PrintWriter(new OutputStreamWriter(new GZIPOutputStream(Files.newOutputStream(out.resolve("rows.tsv.gz"))), StandardCharsets.UTF_8));
                BufferedWriter cuts = Files.newBufferedWriter(out.resolve("cuts.tsv"));
                BufferedWriter stats = Files.newBufferedWriter(out.resolve("stats.tsv"))) {
            Traced arm = new Traced(dim, Runbook.centres(read.runbook().params, 0), params.rows(), rows, cuts, stats, result);
            MemoryReplay.Result r = MemoryReplay.run(read.runbook(), answers, () -> arm, 10);
            result.add("REPLAY violations=" + r.violations.failing(r.atomicBatches, r.fullAnswers) + " added=" + r.added + " deleted=" + r.deleted
                    + Bench.f(" recallChurnMean=%.4f recallFinal=%.4f", r.churnMeanRecall(), r.finalRecall()));
            arm.finish(result);
        }
        Files.write(out.resolve("result.txt"), result);
        List<String> summary = new ArrayList<>(List.of("## Lost ways, seed " + o.get("seed"), "", "```"));
        summary.addAll(result);
        summary.add("```");
        Files.write(out.resolve("summary.md"), summary);
        result.forEach(System.out::println);
        Files.delete(file);
    }

    /** the arm {@code graph} of the benchmark with its default settings, and the trace; "slot" is the node number of GraphIndex */
    private static final class Traced implements MemoryArm, GraphIndex.Probe {
        private final int dim, loadRows;
        private final GraphIndex index;
        private final float[][] centres;
        private final PrintWriter rows;
        private final BufferedWriter cuts, stats;
        private final List<String> result;
        /** the live rows in the order of their last write, as the arm rebuild keeps them */
        private final LinkedHashMap<Long, float[]> live = new LinkedHashMap<>();
        private final Map<Long, Integer> slotOf = new HashMap<>();
        /** an edge between two live rows that was dropped from a list and not put back since: births of both ends, and the operation */
        private final Map<Long, Integer> dropped = new HashMap<>();
        private int cap = 1024;
        private int[] birth = new int[cap], cluster = new int[cap], parent = new int[cap], cause = new int[cap], inherit = new int[cap],
                cutAt = new int[cap], written = new int[cap], lastLoss = new int[cap], queue = new int[cap],
                clusterBefore = new int[cap];
        /** the live rows of each cluster */
        private final int[] liveByCluster;
        private boolean[] reached = new boolean[cap];
        /** the births of the candidates of the insert of a node, sorted, and of the layer-0 list it chose */
        private int[][] cand = new int[cap][], chosen = new int[cap][];
        private int births, writes, checkpoint;
        private boolean consolidating;
        private long recomputes, reused, reusedWhileReached, listsHoldingRemoved;
        private GraphIndex rebuilt;
        private boolean[] lostNow;
        private final List<Integer> pooledLostAges = new ArrayList<>(), pooledReachedAges = new ArrayList<>();

        Traced(int dim, float[][] centres, int loadRows, PrintWriter rows, BufferedWriter cuts, BufferedWriter stats, List<String> result) throws IOException {
            this.dim = dim;
            this.loadRows = loadRows;
            this.centres = centres;
            this.liveByCluster = new int[centres.length];
            this.rows = rows;
            this.cuts = cuts;
            this.stats = stats;
            this.result = result;
            this.index = new GraphIndex(dim, Metric.COSINE);
            index.probe = this;
            rows.println("checkpoint\tid\tcluster\tclusterLost\tclusterLive\tbirth\tfromLoad\tage\tcause\tinherit\tcutWrite\tlistedByNone\tlastListingLostBy"
                    + "\tfrontier\tfrontierNewer\tfrontierCross\tuFromLoad\tvFromLoad\tuAge\tvAge\tfrontierEdge\tnear\tnearCross\tnearNewer\tnearEdge\tnearNewerClusterRowsLive\tnearNewerClusterRowsRebuild\tselfFound\thandoffReaches\tupperReaches\trebuildFound");
            cuts.write("write\toperation\tcut\treconnected\ttreeEdgesDropped\tcrossDropped\ttargetsWithoutInEdge\ttargetMostInEdges\tcutClusters\n");
            stats.write("checkpoint\tkey\tvalue\n");
        }

        // ---- the arm, as MemoryArm.Graph with consolidateAt 0.2 ----

        @Override public void put(long id, float[] v) {
            writes++;
            live.remove(id);
            live.put(id, v);
            Integer old = slotOf.get(id);
            index.add(id, v);
            if (old != null) {
                lostListings(old);
                liveByCluster[cluster[old]]--;
            }
        }

        @Override public void delete(long id) {
            writes++;
            live.remove(id);
            Integer old = slotOf.remove(id);
            index.delete(id);
            if (old != null) {
                lostListings(old);
                liveByCluster[cluster[old]]--;
            }
        }

        /** the rows that a deleted row lists have lost a live listing */
        private void lostListings(int dead) {
            for (int v : list(index, dead)) lastLoss[v] = SOURCE_DELETED;
        }

        @Override public void maintain() {
            int dead = index.tombstoneCount();
            if (dead > 0 && dead > 0.2 * index.size()) index.consolidate();
        }

        @Override public Hit[] search(float[] q, int k, LongPredicate allow) { return index.search(q, k, allow); }
        @Override public long bytesHeld() { return index.bytesHeld(); }

        @Override public void close() {
            if (rebuilt != null) rebuilt.close();
            rebuilt = null;
            index.close();
        }

        // ---- reading the graph ----

        private int state(GraphIndex g, int o) {
            return g.probeChunk(o).state[o & GraphIndex.MASK];
        }

        private boolean passable(int o) {
            int s = state(index, o);
            return s == GraphIndex.LIVE || s == GraphIndex.DELETED;
        }

        private static int[] list(GraphIndex g, int o) {
            int[][] layers = g.probeChunk(o).links[o & GraphIndex.MASK];
            return layers == null || layers.length == 0 ? GraphIndex.EMPTY : layers[0];
        }

        private float[] vector(GraphIndex g, int o) {
            return Arrays.copyOfRange(g.probeChunk(o).vec, (o & GraphIndex.MASK) * dim, ((o & GraphIndex.MASK) + 1) * dim);
        }

        private static boolean holds(int[] a, int v) {
            for (int x : a) if (x == v) return true;
            return false;
        }

        private static long key(int fromBirth, int toBirth) { return ((long) fromBirth << 32) | toBirth; }

        /** a walk of layer 0 from every start; seen as GraphShape sees: a node that is not passable is reached and not walked */
        private static boolean[] walk(int n, int[] starts, java.util.function.IntPredicate through, IntFunction<int[]> next, int[] parents) {
            boolean[] seen = new boolean[n];
            int[] queue = new int[n];
            int head = 0, tail = 0;
            for (int s : starts) {
                if (s >= 0 && s < n && !seen[s]) {
                    seen[s] = true;
                    queue[tail++] = s;
                    if (parents != null) parents[s] = -1;
                }
            }
            while (head < tail) {
                int u = queue[head++];
                if (!through.test(u)) continue;
                for (int v : next.apply(u)) {
                    if (v < n && !seen[v]) {
                        seen[v] = true;
                        if (parents != null) parents[v] = u;
                        queue[tail++] = v;
                    }
                }
            }
            return seen;
        }

        // ---- the hooks ----

        @Override public void born(int o) {
            if (o >= cap) grow(o + 1);
            if (birth[o] != 0) {
                reused++;
                if (reached[o]) reusedWhileReached++;
            }
            birth[o] = ++births;
            written[o] = writes;
            cluster[o] = GraphShape.cluster(vector(index, o), centres);
            clusterBefore[o] = liveByCluster[cluster[o]]++;
            reached[o] = false;
            parent[o] = -1;
            cause[o] = NEVER;
            inherit[o] = NEVER;
            cutAt[o] = -1;
            lastLoss[o] = NEVER;
            cand[o] = null;
            chosen[o] = null;
            slotOf.put(index.probeChunk(o).ids[o & GraphIndex.MASK], o);
        }

        private void grow(int need) {
            while (cap < need) cap *= 2;
            birth = Arrays.copyOf(birth, cap);
            cluster = Arrays.copyOf(cluster, cap);
            parent = Arrays.copyOf(parent, cap);
            cause = Arrays.copyOf(cause, cap);
            inherit = Arrays.copyOf(inherit, cap);
            cutAt = Arrays.copyOf(cutAt, cap);
            written = Arrays.copyOf(written, cap);
            lastLoss = Arrays.copyOf(lastLoss, cap);
            clusterBefore = Arrays.copyOf(clusterBefore, cap);
            queue = new int[cap];
            reached = Arrays.copyOf(reached, cap);
            cand = Arrays.copyOf(cand, cap);
            chosen = Arrays.copyOf(chosen, cap);
        }

        @Override public void candidates(int o, int[] cn, int m) {
            int[] b = new int[m];
            for (int i = 0; i < m; i++) b[i] = birth[cn[i]];
            Arrays.sort(b);
            cand[o] = b;
        }

        @Override public void list(int kind, int u, int[] old, int[] nu) {
            if (kind == GraphIndex.INS_FORWARD) {
                int[] b = new int[nu.length];
                for (int i = 0; i < nu.length; i++) b[i] = birth[nu[i]];
                Arrays.sort(b);
                chosen[u] = b;
                return;
            }
            if (kind == GraphIndex.FORCE && consolidating) kind = FORCE_ORPHAN;
            boolean uLive = state(index, u) == GraphIndex.LIVE;
            List<Integer> broken = new ArrayList<>();
            for (int v : old) {
                if (holds(nu, v)) continue;
                if (uLive && state(index, v) == GraphIndex.LIVE) dropped.put(key(birth[u], birth[v]), kind);
                if (uLive) lastLoss[v] = kind;
                if (reached[v] && parent[v] == u) broken.add(v);
            }
            for (int v : nu) if (!holds(old, v)) dropped.remove(key(birth[u], birth[v]));
            // the walk is taken again when the refill of consolidate() is over: see phase
            if (kind == GraphIndex.REPAIR) return;
            if (!broken.isEmpty()) {
                recompute(kind, u, broken);
            } else if (reached[u] && passable(u)) {
                for (int v : nu) if (!reached[v]) reach(v, u);
            }
        }

        /** v became reachable through u: it and what lies behind it */
        private void reach(int v, int u) {
            int head = 0, tail = 0;
            reached[v] = true;
            parent[v] = u;
            cause[v] = NEVER;
            queue[tail++] = v;
            while (head < tail) {
                int x = queue[head++];
                if (!passable(x)) continue;
                for (int w : list(index, x)) {
                    if (!reached[w]) {
                        reached[w] = true;
                        parent[w] = x;
                        cause[w] = NEVER;
                        queue[tail++] = w;
                    }
                }
            }
        }

        /** walks the whole graph again, and records what the operation cut off. broken: the targets of walked edges that the list of owner dropped */
        private void recompute(int kind, int owner, List<Integer> broken) {
            recomputes++;
            int n = index.probeSlots();
            if (n > cap) grow(n);
            GraphIndex.Entry e = index.probeEntry();
            int[] par = new int[cap];
            Arrays.fill(par, -1);
            boolean[] now = walk(n, new int[] {e == null ? -1 : e.node()}, this::passable, x -> list(index, x), par);
            int cut = 0, back = 0;
            int[] by = new int[centres.length];
            for (int o = 0; o < n; o++) {
                if (reached[o] && !now[o]) {
                    cause[o] = kind;
                    cutAt[o] = writes;
                    if (state(index, o) == GraphIndex.LIVE) {
                        cut++;
                        by[cluster[o]]++;
                    }
                } else if (!reached[o] && now[o]) {
                    cause[o] = NEVER;
                    if (state(index, o) == GraphIndex.LIVE) back++;
                }
                reached[o] = now[o];
                parent[o] = par[o];
            }
            if (cut == 0) return;
            int cross = 0, without = 0, most = 0;
            if (broken != null) {
                for (int v : broken) {
                    if (cluster[v] != cluster[owner]) cross++;
                    int in = index.probeChunk(v).indeg[v & GraphIndex.MASK];
                    if (in <= 0) without++;
                    most = Math.max(most, in);
                }
            }
            StringBuilder s = new StringBuilder();
            for (int c = 0; c < by.length; c++) s.append(c == 0 ? "" : ",").append(by[c]);
            try {
                cuts.write(writes + "\t" + name(kind) + "\t" + cut + "\t" + back + "\t" + (broken == null ? 0 : broken.size()) + "\t"
                        + (broken == null ? 0 : cross) + "\t" + without + "\t" + most + "\t" + s + "\n");
            } catch (IOException x) {
                throw new java.io.UncheckedIOException(x);
            }
        }

        @Override public void phase(int phase, int o) {
            switch (phase) {
                case GraphIndex.ENTRY_INSERT -> recompute(phase, -1, null);
                case GraphIndex.ADD_END -> {
                    GraphIndex.Entry e = index.probeEntry();
                    if (!reached[o] && e != null && e.node() == o) recompute(phase, -1, null);
                    if (!reached[o]) {
                        cause[o] = BORN;
                        cutAt[o] = writes;
                        // the operation that cut off the rows that this one chose, the earliest of them
                        int first = Integer.MAX_VALUE;
                        inherit[o] = REV_REJECTED;
                        for (int w : list(index, o)) {
                            if (reached[w] || cause[w] == NEVER || cutAt[w] >= first) continue;
                            first = cutAt[w];
                            inherit[o] = cause[w] == BORN ? inherit[w] : cause[w];
                        }
                    }
                }
                case GraphIndex.CON_START -> consolidating = true;
                case GraphIndex.CON_REPAIRED -> recompute(GraphIndex.REPAIR, -1, null);
                case GraphIndex.CON_ENTRY -> recompute(GraphIndex.CON_ENTRY, -1, null);
                case GraphIndex.CON_REMOVED -> recompute(GraphIndex.CON_REMOVED, -1, null);
                case GraphIndex.CON_END -> {
                    recompute(GraphIndex.CON_END, -1, null);
                    consolidating = false;
                    int n = index.probeSlots();
                    for (int u = 0; u < n; u++) {
                        if (state(index, u) != GraphIndex.LIVE) continue;
                        for (int v : list(index, u)) if (!passable(v)) listsHoldingRemoved++;
                    }
                }
                default -> throw new IllegalStateException("unknown phase " + phase);
            }
        }

        // ---- a checkpoint ----

        private void stat(String key, Object value) {
            try {
                stats.write(checkpoint + "\t" + key + "\t" + value + "\n");
            } catch (IOException x) {
                throw new java.io.UncheckedIOException(x);
            }
        }

        private static String median(List<Integer> values) {
            if (values.isEmpty()) return "-";
            int[] a = values.stream().mapToInt(Integer::intValue).sorted().toArray();
            return String.valueOf(a[a.length / 2]);
        }

        /** why the live graph does not hold the edge a to b, which the rebuild holds; both rows are live */
        private String why(int a, int b) {
            Integer how = dropped.get(key(birth[a], birth[b]));
            if (how != null) return "dropped:" + name(how);
            int late = birth[a] > birth[b] ? a : b, early = late == a ? b : a;
            if (late == b && Arrays.binarySearch(chosen[b] == null ? GraphIndex.EMPTY : chosen[b], birth[a]) >= 0) return "never:reverse-link-rejected";
            if (Arrays.binarySearch(cand[late] == null ? GraphIndex.EMPTY : cand[late], birth[early]) >= 0) {
                return late == a && Arrays.binarySearch(chosen[a], birth[b]) >= 0 ? "inconsistent" : "never:candidate-not-chosen";
            }
            return "never:not-a-candidate";
        }

        private static boolean found(Hit[] hits, long id) {
            for (Hit h : hits) if (h.id() == id) return true;
            return false;
        }

        @Override public void describe(GraphShape shape, float[][] unused) {
            shape.add(index, centres);
            int n = index.probeSlots();
            GraphIndex.Entry entry = index.probeEntry();
            boolean[] fresh = walk(n, new int[] {entry.node()}, this::passable, x -> list(index, x), null);
            int unreached = 0, liveCount = 0, mismatch = 0;
            boolean[] isLive = new boolean[n], held = new boolean[n];
            int[] in = new int[n];
            int[] clusterLive = new int[centres.length], clusterLost = new int[centres.length];
            for (int u = 0; u < n; u++) {
                int s = state(index, u);
                if (s == GraphIndex.FREE || s == GraphIndex.INIT) continue;
                for (int v : list(index, u)) {
                    in[v]++;
                    if (s == GraphIndex.LIVE) held[v] = true;
                }
            }
            lostNow = new boolean[n];
            for (int u = 0; u < n; u++) {
                isLive[u] = state(index, u) == GraphIndex.LIVE;
                if (!isLive[u]) continue;
                liveCount++;
                if (index.probeChunk(u).indeg[u & GraphIndex.MASK] != in[u]) mismatch++;
                if (fresh[u] != reached[u]) throw new IllegalStateException("the kept walk differs from a new one at slot " + u + ", checkpoint " + checkpoint);
                clusterLive[cluster[u]]++;
                if (!reached[u]) {
                    unreached++;
                    lostNow[u] = true;
                    clusterLost[cluster[u]]++;
                }
            }
            if (unreached != shape.unreached) throw new IllegalStateException("unreached " + unreached + " but GraphShape has " + shape.unreached);
            if (liveCount != live.size()) throw new IllegalStateException("live " + liveCount + " but the rows are " + live.size());

            // the rebuild of the same rows
            if (rebuilt != null) rebuilt.close();
            rebuilt = new GraphIndex(dim, Metric.COSINE);
            live.forEach(rebuilt::add);
            int rn = rebuilt.probeSlots();
            Map<Long, Integer> rslot = new HashMap<>();
            long[] rid = new long[rn];
            for (int r = 0; r < rn; r++) {
                rid[r] = rebuilt.probeChunk(r).ids[r & GraphIndex.MASK];
                rslot.put(rid[r], r);
            }
            int[] rparent = new int[rn];
            boolean[] rreached = walk(rn, new int[] {rebuilt.probeEntry().node()}, x -> true, x -> list(rebuilt, x), rparent);
            int runreached = 0;
            for (int r = 0; r < rn; r++) if (!rreached[r]) runreached++;
            boolean[] source = new boolean[rn];
            List<Integer> sources = new ArrayList<>();
            int[] rank = new int[rn], seenOf = new int[centres.length];
            for (int r = 0; r < rn; r++) {
                int a = slotOf.get(rid[r]);
                rank[r] = seenOf[cluster[a]]++;
                if (reached[a]) {
                    source[r] = true;
                    sources.add(r);
                }
            }
            int[] nearParent = new int[rn];
            boolean[] nearSeen = walk(rn, sources.stream().mapToInt(Integer::intValue).toArray(), x -> true, x -> list(rebuilt, x), nearParent);

            // what the upper layers lead to
            List<Integer> upper = new ArrayList<>();
            for (int u = 0; u < n; u++) {
                int[][] layers = index.probeChunk(u).links[u & GraphIndex.MASK];
                if (isLive[u] && layers != null && layers.length > 1) upper.add(u);
            }
            boolean[] fromUpper = walk(n, upper.stream().mapToInt(Integer::intValue).toArray(), this::passable, x -> list(index, x), null);

            List<Integer> lostAges = new ArrayList<>(), reachedAges = new ArrayList<>();
            Map<Integer, boolean[]> fromHandoff = new HashMap<>();
            int reachedFound = 0, reachedSearched = 0;
            for (int u = 0; u < n; u++) {
                if (!isLive[u]) continue;
                long id = index.probeChunk(u).ids[u & GraphIndex.MASK];
                float[] v = vector(index, u);
                int age = writes - written[u];
                boolean selfFound = found(index.search(v, 10, null), id);
                if (reached[u]) {
                    reachedAges.add(age);
                    reachedSearched++;
                    if (selfFound) reachedFound++;
                    continue;
                }
                lostAges.add(age);
                int handoff = index.probeHandoff(v);
                boolean[] set = fromHandoff.computeIfAbsent(handoff, h -> walk(n, new int[] {h}, this::passable, x -> list(index, x), null));
                int r = rslot.get(id);
                // the rebuild's path to the row, from its entry; the first edge that leaves what the live graph reaches
                List<Integer> path = new ArrayList<>();
                for (int x = r; x >= 0 && rreached[r]; x = rparent[x]) path.add(0, x);
                String frontier = rreached[r] ? "rebuild-entry-lost" : "unreached-in-rebuild", newer = "-", edge = "-";
                String cross = "-", uLoad = "-", vLoad = "-", uAge = "-", vAge = "-";
                for (int i = 1; i < path.size(); i++) {
                    int a = slotOf.get(rid[path.get(i - 1)]), b = slotOf.get(rid[path.get(i)]);
                    if (!(reached[a] && !reached[b])) continue;
                    if (holds(list(index, a), b)) throw new IllegalStateException("a reached row lists an unreached one");
                    newer = birth[a] > birth[b] ? "source" : "target";
                    frontier = why(a, b);
                    edge = birth[a] + ">" + birth[b];
                    cross = cluster[a] != cluster[b] ? "1" : "0";
                    uLoad = birth[a] <= loadRows ? "1" : "0";
                    vLoad = birth[b] <= loadRows ? "1" : "0";
                    uAge = String.valueOf(writes - written[a]);
                    vAge = String.valueOf(writes - written[b]);
                    break;
                }
                // the same from every row that the live graph reaches: the first edge of the rebuild's shortest path from them to this row
                String near = "unreached-from-reached", nearCross = "-", nearNewer = "-", nearEdge = "-", liveRows = "-", rebuildRows = "-";
                if (nearSeen[r]) {
                    int y = r;
                    while (!source[nearParent[y]]) y = nearParent[y];
                    int a = slotOf.get(rid[nearParent[y]]), b = slotOf.get(rid[y]);
                    if (holds(list(index, a), b)) throw new IllegalStateException("a reached row lists an unreached one");
                    near = why(a, b);
                    nearCross = cluster[a] != cluster[b] ? "1" : "0";
                    int late = birth[a] > birth[b] ? a : b;
                    nearNewer = late == a ? "source" : "target";
                    nearEdge = birth[a] + ">" + birth[b];
                    liveRows = String.valueOf(clusterBefore[late]);
                    rebuildRows = String.valueOf(rank[late == a ? nearParent[y] : y]);
                }
                rows.println(checkpoint + "\t" + id + "\t" + cluster[u] + "\t" + clusterLost[cluster[u]] + "\t" + clusterLive[cluster[u]] + "\t" + birth[u] + "\t"
                        + (birth[u] <= loadRows ? 1 : 0) + "\t" + age + "\t" + name(cause[u]) + "\t" + name(inherit[u]) + "\t" + cutAt[u] + "\t"
                        + (held[u] ? 0 : 1) + "\t" + name(lastLoss[u]) + "\t" + frontier + "\t" + newer + "\t" + cross + "\t" + uLoad + "\t"
                        + vLoad + "\t" + uAge + "\t" + vAge + "\t" + edge + "\t"
                        + near + "\t" + nearCross + "\t" + nearNewer + "\t" + nearEdge + "\t" + liveRows + "\t" + rebuildRows + "\t" + (selfFound ? 1 : 0) + "\t" + (set[u] ? 1 : 0) + "\t" + (fromUpper[u] ? 1 : 0) + "\t"
                        + (found(rebuilt.search(v, 10, null), id) ? 1 : 0));
            }
            pooledLostAges.addAll(lostAges);
            pooledReachedAges.addAll(reachedAges);

            // lost neighbours in embedding space, in the clusters that are cut off in part: up to 200 lost and 200 reached rows of each
            long[] nn = new long[4]; // lost rows sampled, their lost neighbours, reached rows sampled, their lost neighbours
            long partLost = 0, partLive = 0;
            for (int c = 0; c < centres.length; c++) {
                if (clusterLost[c] == 0 || clusterLost[c] >= 0.99 * clusterLive[c]) continue;
                partLost += clusterLost[c];
                partLive += clusterLive[c];
                for (int want = 0; want < 2; want++) {
                    List<Integer> of = new ArrayList<>();
                    for (int u = 0; u < n; u++) if (isLive[u] && cluster[u] == c && reached[u] == (want == 1)) of.add(u);
                    int step = Math.max(1, of.size() / 200);
                    for (int i = 0, taken = 0; i < of.size() && taken < 200; i += step, taken++) {
                        int u = of.get(i);
                        float[] v = vector(index, u);
                        Heap h = new Heap();
                        for (int w = 0; w < n; w++) {
                            if (w == u || !isLive[w]) continue;
                            GraphIndex.Chunk cw = index.probeChunk(w);
                            float sim = Kern.dot(v, 0, cw.vec, (w & GraphIndex.MASK) * dim, dim);
                            if (h.n < 10) {
                                h.push(sim, w);
                            } else if (sim > h.topKey()) {
                                h.pop();
                                h.push(sim, w);
                            }
                        }
                        nn[want * 2]++;
                        while (h.n > 0) {
                            if (!reached[h.topVal()]) nn[want * 2 + 1]++;
                            h.pop();
                        }
                    }
                }
            }
            stat("live", liveCount);
            stat("unreached", unreached);
            stat("rebuildUnreached", runreached);
            stat("indegMismatch", mismatch);
            stat("reachedSelfSearches", reachedSearched);
            stat("reachedSelfFound", reachedFound);
            stat("ageMedianLost", median(lostAges));
            stat("ageMedianReached", median(reachedAges));
            stat("partLost", partLost);
            stat("partLive", partLive);
            stat("nnLostRows", nn[0]);
            stat("nnLostRowsLostNeighbours", nn[1]);
            stat("nnReachedRows", nn[2]);
            stat("nnReachedRowsLostNeighbours", nn[3]);
            stat("clusterLost", Arrays.toString(clusterLost).replace(" ", ""));
            stat("clusterLive", Arrays.toString(clusterLive).replace(" ", ""));
            result.add("CHECKPOINT n=" + checkpoint + " unreached=" + unreached + " rebuildUnreached=" + runreached + " indegMismatch=" + mismatch);
        }

        /** the search of a checkpoint query, and for each of its true 10 nearest rows whether it is lost and whether each graph returns it */
        @Override public Hit[] checkpointSearch(float[] q, int k) {
            Hit[] hits = index.search(q, k, null);
            float[] unit = q.clone();
            double norm = 0;
            for (float x : unit) norm += (double) x * x;
            for (int i = 0; i < dim; i++) unit[i] /= (float) Math.sqrt(norm);
            Heap h = new Heap();
            int n = index.probeSlots();
            for (int w = 0; w < n; w++) {
                if (state(index, w) != GraphIndex.LIVE) continue;
                float sim = Kern.dot(unit, 0, index.probeChunk(w).vec, (w & GraphIndex.MASK) * dim, dim);
                if (h.n < 10) {
                    h.push(sim, w);
                } else if (sim > h.topKey()) {
                    h.pop();
                    h.push(sim, w);
                }
            }
            Hit[] other = rebuilt.search(q, k, null);
            long[] t = new long[6];
            while (h.n > 0) {
                int w = h.topVal();
                h.pop();
                long id = index.probeChunk(w).ids[w & GraphIndex.MASK];
                int at = lostNow[w] ? 0 : 3;
                t[at]++;
                if (found(hits, id)) t[at + 1]++;
                if (found(other, id)) t[at + 2]++;
            }
            String[] keys = {"truthLost", "truthLostFound", "truthLostFoundByRebuild", "truthReached", "truthReachedFound", "truthReachedFoundByRebuild"};
            // MemoryReplay calls the queries of a checkpoint one by one, so the sums are written per query
            for (int i = 0; i < 6; i++) stat(keys[i], t[i]);
            if (++queries % 100 == 0) checkpoint++;
            return hits;
        }

        private int queries;

        void finish(List<String> out) {
            out.add("CHECKS checkpoints=" + checkpoint + " listsHoldingRemoved=" + listsHoldingRemoved + " slotsReused=" + reused
                    + " reusedWhileReached=" + reusedWhileReached + " walksTakenAgain=" + recomputes);
            out.add("AGES medianLost=" + median(pooledLostAges) + " medianReached=" + median(pooledReachedAges) + " lostRowsPooled=" + pooledLostAges.size()
                    + " reachedRowsPooled=" + pooledReachedAges.size());
        }
    }
}
