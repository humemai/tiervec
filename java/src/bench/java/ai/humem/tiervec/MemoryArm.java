package ai.humem.tiervec;

import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.io.UncheckedIOException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.Comparator;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.concurrent.Executor;
import java.util.function.LongPredicate;
import java.util.stream.Stream;

/**
 * One design under test in the agent-memory benchmark (docs/AGENT-MEMORY-BENCHMARK.md, issue #159): an index of this library, driven the way
 * a host drives it. All maintenance runs on the calling thread at a point that the runbook alone decides (a write, or on an arm with
 * {@link #refresh} the search that follows writes), so that a replay of one runbook gives the same index every time.
 */
interface MemoryArm extends AutoCloseable {
    /** a create, an update, or a reuse: the id has this vector now */
    void put(long id, float[] v);

    void delete(long id);

    /** whether a search sees all of a batch or none of it */
    default boolean atomicBatches() {
        return false;
    }

    /** applies the writes of a batch at once; the replay calls it only on an arm with atomic batches, and applies one by one on the others */
    default void applyBatch(List<Runbook.Op> writes) {
        throw new UnsupportedOperationException("this arm has no atomic batches");
    }

    /** a timed run calls it before the load of the first rows, which is not timed: an arm may take the writes in groups until {@link #endLoad} */
    default void beginLoad() {}

    /** the load is done: whatever {@link #beginLoad} held back is applied, and writes are applied one by one again */
    default void endLoad() {}

    /** the maintenance that is due after a write or a batch */
    default void maintain() {}

    /**
     * Makes the writes so far visible to the next search, on an arm whose searches do not see a write at once. The replay calls it before
     * every search, on the thread that searches, and counts what it computes as write work.
     */
    default void refresh() {}

    Hit[] search(float[] q, int k, LongPredicate allow);

    /** what an arm does only for a checkpoint, before its graphs are read and its searches are scored */
    default void beforeCheckpoint() {}

    /** the search of a checkpoint, with or without a filter, which an arm may answer from what it built for the checkpoint */
    default Hit[] checkpointSearch(float[] q, int k, LongPredicate allow) {
        return search(q, k, allow);
    }

    /** called on the arm that takes the place of {@code previous} at a restart, so that what it counts per checkpoint goes on from there */
    default void replaces(MemoryArm previous) {}

    /**
     * Whether a filtered search returns {@code k} ids whenever {@code k} allowed rows are live. On an arm that does not promise it, the
     * shorter answers are counted ({@code filterShortfall}) and do not fail the run.
     */
    default boolean fullFilteredAnswers() {
        return false;
    }

    /**
     * Whether the arm writes its state to files and opens them again. At a restart an arm that does not is closed, opened empty, and loaded
     * from the live rows.
     */
    default boolean persists() {
        return false;
    }

    /** writes the state to the files of the arm; only on an arm that persists */
    default void persist() {
        throw new UnsupportedOperationException("this arm persists nothing");
    }

    /** drops what is in memory, writing nothing, and opens what the last {@link #persist} wrote; only on an arm that persists */
    default void reopen() {
        throw new UnsupportedOperationException("this arm persists nothing");
    }

    /** adds the graphs of this arm, as they are at a checkpoint, to the counts of their shape */
    default void describe(GraphShape shape, float[][] centres) {}

    /** the rows that have been put into a graph, first builds and rebuilds */
    default long rowsBuilt() {
        return 0;
    }

    /** the rows that a merge has put into a graph again */
    default long rowsRebuilt() {
        return 0;
    }

    /** the bytes that the index says it holds, see {@link VecIndex#bytesHeld} */
    long bytesHeld();

    /** a failure of the maintenance, or null */
    default String failure() {
        return null;
    }

    /** what the arm runs, for the result file, or null */
    default String about() {
        return null;
    }

    /** counts of the arm's own work, for the result file */
    default Map<String, Long> counters() {
        return Map.of();
    }

    /**
     * Whether a search returns {@code k} ids whenever {@code k} rows are live. On an arm that does not promise it, the shorter answers are
     * counted ({@code tooFewHits}) and do not fail the run.
     */
    default boolean fullAnswers() {
        return true;
    }

    @Override
    void close();

    /**
     * A named variant: an arm and its settings, written {@code name arm key=value ...}. The arms are {@code exact}, {@code tier},
     * {@code graph}, {@code ivf}, {@code rebuild}, {@code jvector}, and {@code lucene}.
     */
    record Variant(String name, String arm, Map<String, String> settings) {
        /** the settings of a tier that would make a replay depend on timing or on thread scheduling, with the values that the benchmark fixes */
        private static final Map<String, String> FIXED = Map.of("buildThreads", "1", "tailAgeMs", "0", "mergeRatePerSec", "0");

        /** variants separated by ';' or by line breaks; a part that starts with '#' is a comment. A name may appear once. */
        static List<Variant> parseAll(String text) {
            List<Variant> all = new ArrayList<>();
            for (String line : text.split("\n")) {
                if (line.strip().startsWith("#")) continue;
                for (String part : line.split(";")) {
                    if (part.isBlank()) continue;
                    Variant v = parse(part.strip());
                    for (Variant other : all) if (other.name().equals(v.name())) throw new IllegalArgumentException("two variants are named " + v.name());
                    all.add(v);
                }
            }
            if (all.isEmpty()) throw new IllegalArgumentException("no variant");
            return all;
        }

        /** one variant; its settings are checked here, so that a wrong one ends the run before any replay */
        static Variant parse(String text) {
            String[] words = text.split("\\s+");
            if (words.length < 2 || !words[0].matches("[A-Za-z0-9._-]+")) throw new IllegalArgumentException(
                "a variant is 'name arm key=value ...', not '" + text + "'"
            );
            Map<String, String> settings = new LinkedHashMap<>();
            for (int i = 2; i < words.length; i++) {
                int eq = words[i].indexOf('=');
                if (eq < 1 || settings.put(words[i].substring(0, eq), words[i].substring(eq + 1)) != null) {
                    throw new IllegalArgumentException("bad or repeated setting '" + words[i] + "' of the variant " + words[0]);
                }
            }
            Variant v = new Variant(words[0], words[1], settings);
            v.open(2).close();
            return v;
        }

        String describe() {
            StringBuilder s = new StringBuilder();
            for (Map.Entry<String, String> e : settings.entrySet())
                s.append(s.length() == 0 ? "" : ",")
                    .append(e.getKey())
                    .append('=')
                    .append(e.getValue());
            return s.length() == 0 ? "defaults" : s.toString();
        }

        MemoryArm open(int dim) {
            return switch (arm) {
                case "exact" -> {
                    refuse(settings, List.of());
                    yield new Exact(dim);
                }
                case "tier" -> {
                    // reopen is a setting of the arm, not of the tier: see Tier.beforeCheckpoint
                    Map<String, String> ofTier = new LinkedHashMap<>(settings);
                    String reopen = ofTier.containsKey("reopen") ? ofTier.remove("reopen") : "false";
                    if (!reopen.equals("true") && !reopen.equals("false")) throw new IllegalArgumentException("reopen must be true or false");
                    // the size-threshold screen (S26, issue #275): settings of the arm, not of the tier, see Tier.beforeWrite
                    double perMinute = Double.parseDouble(ofTier.containsKey("writesPerMinute") ? ofTier.remove("writesPerMinute") : "0");
                    long ageMs = Long.parseLong(ofTier.containsKey("virtualAgeMs") ? ofTier.remove("virtualAgeMs") : "0");
                    // the dead-share and hard-tail screen (S44, issue #636): the host's executor runs its tasks only every sealLag written rows
                    long lag = Long.parseLong(ofTier.containsKey("sealLag") ? ofTier.remove("sealLag") : "0");
                    if (lag < 0 || (lag > 0 && perMinute == 0)) {
                        throw new IllegalArgumentException("sealLag must be 0 or more, and needs writesPerMinute above 0 (variant " + name + ")");
                    }
                    if (!(perMinute >= 0 && perMinute < 1e9) || ageMs < 0 || (ageMs > 0 && perMinute == 0)) {
                        throw new IllegalArgumentException(
                            "writesPerMinute must be 0 or more, and virtualAgeMs needs writesPerMinute above 0 (variant " + name + ")"
                        );
                    }
                    TieredIndex.Config c = tierConfig(ofTier);
                    if (c.vectorStorage() == TieredIndex.VectorStorage.MAPPED && reopen.equals("false")) {
                        throw new IllegalArgumentException("vectorStorage acts on the segments that open reads: set reopen=true (variant " + name + ")");
                    }
                    if (perMinute > 0 && reopen.equals("true")) throw new IllegalArgumentException(
                        "writesPerMinute and reopen do not go together (variant " + name + ")"
                    );
                    if (lag > 0 && reopen.equals("true")) throw new IllegalArgumentException("sealLag and reopen do not go together (variant " + name + ")");
                    yield new Tier(dim, c, reopen.equals("true"), perMinute, ageMs, lag);
                }
                case "graph" -> {
                    refuse(
                        settings,
                        List.of("graph.M", "graph.efConstruction", "graph.efSearch", "graph.alpha", "graph.sq8", "graph.outsideDraws", "consolidateAt")
                    );
                    GraphIndex.Params p = graphParams();
                    double at = Double.parseDouble(value("consolidateAt", 0.2));
                    if (!(at >= 0)) throw new IllegalArgumentException("consolidateAt must be 0 or more");
                    yield new Graph(dim, p, at);
                }
                case "ivf" -> new Ivf(dim, ivfParams());
                case "rebuild" -> {
                    refuse(settings, List.of("graph.M", "graph.efConstruction", "graph.efSearch", "graph.alpha", "graph.sq8", "graph.outsideDraws"));
                    yield new Rebuild(dim, graphParams());
                }
                case "jvector" -> external("ai.humem.tiervec.JVectorMemoryArm", dim);
                case "lucene" -> external("ai.humem.tiervec.LuceneMemoryArm", dim);
                case "arcadedb" -> external("ai.humem.tiervec.ArcadeMemoryArm", dim);
                default -> throw new IllegalArgumentException(
                    "unknown arm '" + arm + "' of the variant " + name + " (exact, tier, graph, ivf, rebuild, jvector, lucene, arcadedb)"
                );
            };
        }

        /** an arm that needs the jars of the profile {@code bench}, reached by reflection so that the rest compiles without them */
        private MemoryArm external(String type, int dim) {
            try {
                return (MemoryArm) Class.forName(type).getDeclaredConstructor(int.class, Map.class).newInstance(dim, settings);
            } catch (java.lang.reflect.InvocationTargetException e) {
                if (e.getCause() instanceof RuntimeException r) throw r; // a wrong setting
                throw new IllegalStateException("the arm " + arm + " did not open", e.getCause());
            } catch (ReflectiveOperationException | LinkageError e) {
                throw new IllegalArgumentException(
                    "the arm " + arm + " needs the jars of the profile bench and java/src/bench/" + arm + " on the class path: " + e
                );
            }
        }

        private GraphIndex.Params graphParams() {
            GraphIndex.Params d = GraphIndex.Params.defaults();
            String sq8 = value("graph.sq8", d.sq8());
            if (!sq8.equals("true") && !sq8.equals("false")) throw new IllegalArgumentException("graph.sq8 must be true or false");
            return new GraphIndex.Params(
                Integer.parseInt(value("graph.M", d.M())),
                Integer.parseInt(value("graph.efConstruction", d.efConstruction())),
                Integer.parseInt(value("graph.efSearch", d.efSearch())),
                Float.parseFloat(value("graph.alpha", d.alpha())),
                sq8.equals("true"),
                d.seed(),
                Integer.parseInt(value("graph.outsideDraws", d.outsideDraws())),
                d.fp16(),
                false
            );
        }

        /**
         * The settings of an {@link IvfIndex} (its keys, see {@link IvfIndex.Params#fromMap}), on top of its defaults. The k-means runs on the
         * calling thread, so that its distances are counted as write work and a replay of one runbook gives the same lists every time.
         */
        private IvfIndex.Params ivfParams() {
            if (settings.containsKey("threads")) throw new IllegalArgumentException(
                "the benchmark fixes threads=1, a variant cannot set it (variant " + name + ")"
            );
            Map<String, String> m = new LinkedHashMap<>(settings);
            m.put("threads", "1");
            return IvfIndex.Params.fromMap(m);
        }

        private String value(String key, Object otherwise) {
            return settings.getOrDefault(key, String.valueOf(otherwise));
        }

        private void refuse(Map<String, String> given, List<String> known) {
            for (String key : given.keySet()) {
                if (!known.contains(key)) throw new IllegalArgumentException("the arm " + arm + " has no setting '" + key + "' (variant " + name + ")");
            }
        }

        /** the defaults of the tier, the settings of the variant on top, and the fixed ones */
        private static TieredIndex.Config tierConfig(Map<String, String> settings) {
            Map<String, String> m = new LinkedHashMap<>(settings);
            for (Map.Entry<String, String> e : FIXED.entrySet()) {
                if (m.put(e.getKey(), e.getValue()) != null) {
                    throw new IllegalArgumentException("the benchmark fixes " + e.getKey() + "=" + e.getValue() + ", a variant cannot set it");
                }
            }
            return TieredIndex.Config.fromMap(m);
        }
    }

    /** every live row is scanned: {@link FlatIndex}, with its compaction run when its policy asks for it */
    final class Exact implements MemoryArm {

        private FlatIndex index;
        /** the file that persist() writes and reopen() reads, made at the first persist */
        private Path saved;

        Exact(int dim) {
            index = new FlatIndex(dim, Metric.COSINE);
        }

        @Override
        public void put(long id, float[] v) {
            index.add(id, v);
        }

        @Override
        public void delete(long id) {
            index.delete(id);
        }

        @Override
        public void maintain() {
            index.compactIfNeeded();
        }

        @Override
        public Hit[] search(float[] q, int k, LongPredicate allow) {
            return index.search(q, k, allow);
        }

        @Override
        public boolean fullFilteredAnswers() {
            return true;
        }

        @Override
        public boolean persists() {
            return true;
        }

        @Override
        public void persist() {
            try {
                if (saved == null) saved = Files.createTempFile("agent-memory-flat", ".bin");
                try (OutputStream out = Files.newOutputStream(saved)) {
                    index.serialize(out);
                }
            } catch (IOException e) {
                throw new UncheckedIOException(e);
            }
        }

        @Override
        public void reopen() {
            if (saved == null) throw new IllegalStateException("nothing was persisted");
            try (InputStream in = Files.newInputStream(saved)) {
                index.close();
                index = FlatIndex.load(in);
            } catch (IOException e) {
                throw new UncheckedIOException(e);
            }
        }

        @Override
        public long bytesHeld() {
            return index.bytesHeld();
        }

        @Override
        public void close() {
            index.close();
            if (saved != null) saved.toFile().delete();
            saved = null;
        }
    }

    /**
     * The tiervec tier with a host environment that runs every task on the submitting thread: a seal or a merge runs inside the write that
     * made it due.
     */
    final class Tier implements MemoryArm {

        private static final HostEnv INLINE = new HostEnv() {
            @Override
            public Executor executor() {
                return Runnable::run;
            }

            @Override
            public Permit acquireBuild(BuildKind kind, long estimatedPeakBytes) {
                return () -> {};
            }
        };

        private TieredIndex index;
        private final TieredIndex.Config config;
        private final int dim;
        private final boolean reopen;
        /** the directory of the checkpoints of an arm that reopens, made at the first of them, and the one of persist() */
        private Path dir, saved;
        private long reopens;
        /** what the tiers that a reopen closed had counted, and the first failure of their maintenance */
        private long built, rebuilt;
        private String earlier;

        /**
         * The size-threshold screen (S26, issue #275). The benchmark fixes {@code tailAgeMs} at 0, because the tier reads its age from
         * {@link System#nanoTime()}. With {@code writesPerMinute} above 0 the arm keeps a clock of its own instead: every written row moves it
         * on by 60,000 / {@code writesPerMinute} ms, and searches and checkpoints take no time. With {@code virtualAgeMs} above 0 the arm
         * runs, before each write, the seal by age that a host's timer would have run since the last one, under the condition of
         * {@code TieredIndex.sealDue}: the tail holds a row, the tier holds at least {@code smallLimit} live rows, and the first row of the tail
         * is older than {@code virtualAgeMs}. It seals with {@link TieredIndex#sealNow()} and then lets the tier run the merges that became due.
         */
        private final double msPerWrite;
        private final long ageMs;
        /**
         * The dead-share and hard-tail screen (S44, issue #636). With {@code sealLag} above 0 the host's executor keeps the maintenance task it
         * is given and runs it only after that many written rows, so the writer is faster than the seals; a write that finds the tail at the hard
         * limit ({@code awaitCapacity} says no) runs the task at once, as a host that waits for room does. {@code tailMax} is the largest tail.
         */
        private final long lag;
        private final java.util.ArrayDeque<Runnable> pending = new java.util.ArrayDeque<>();
        private long sinceRun, hostWaits, tailMax;
        /** the clock, and the time of the first row of the tail */
        private double now, first;
        private TieredIndex.Stats last;
        private final Map<String, Long> sizes = new LinkedHashMap<>();
        private long segmentsMax;

        Tier(int dim, TieredIndex.Config config, boolean reopen) {
            this(dim, config, reopen, 0, 0, 0);
        }

        Tier(int dim, TieredIndex.Config config, boolean reopen, double writesPerMinute, long ageMs, long lag) {
            this.dim = dim;
            this.lag = lag;
            this.config = config;
            this.reopen = reopen;
            this.msPerWrite = writesPerMinute > 0 ? 60_000.0 / writesPerMinute : 0;
            this.ageMs = ageMs;
            index = new TieredIndex(dim, Metric.COSINE, config, lag > 0 ? deferred() : INLINE);
            if (msPerWrite > 0) {
                last = index.stats();
                for (String kind : List.of("age", "size")) {
                    for (String k : List.of("Seals", "SealRows", "SealRows1", "SealRows2to10", "SealRows11to100", "SealRows101to1000", "SealRowsOver1000")) {
                        sizes.put(kind + k, 0L);
                    }
                }
                for (String k : List.of("sealsShared", "merges", "mergedRows", "searchCalls", "segmentsSearched")) sizes.put(k, 0L);
            }
        }

        /** a host environment whose executor only keeps the tasks; {@link #runPending} runs them */
        private HostEnv deferred() {
            return new HostEnv() {
                @Override
                public Executor executor() {
                    return pending::add;
                }

                @Override
                public Permit acquireBuild(BuildKind kind, long estimatedPeakBytes) {
                    return () -> {};
                }
            };
        }

        private boolean runPending() {
            boolean any = false;
            for (Runnable r = pending.poll(); r != null; r = pending.poll()) {
                r.run();
                any = true;
            }
            if (any) account("size");
            return any;
        }

        /** the host's side of the lag: its timer runs the kept task every {@code lag} written rows, and a full tail runs it at once */
        private void hostRuns(int rows) {
            sinceRun += rows;
            if (sinceRun >= lag) {
                sinceRun = 0;
                runPending();
            }
            for (int round = 0; round < 8 && !index.awaitCapacity(System.nanoTime()); round++) {
                hostWaits++;
                index.maintain();
                if (!runPending()) break;
            }
        }

        /** before a write of {@code rows} rows: the clock moves on, and the seal by age that has become due runs first */
        private void beforeWrite(int rows) {
            if (msPerWrite == 0) return;
            now += rows * msPerWrite;
            if (lag > 0) hostRuns(rows);
            TieredIndex.Stats s = index.stats();
            if (ageMs > 0 && s.tailSize() > 0 && s.live() >= config.smallLimit() && now - first > ageMs) {
                index.sealNow();
                account("age");
                index.maintain(); // the merges that the seal made due, which the worker runs after a seal
                account("size");
            }
        }

        /** after a write: what it sealed and merged, and the time of the first row of a new tail */
        private void afterWrite(int tailBefore) {
            if (msPerWrite == 0) return;
            long seals = last.seals();
            account("size");
            int tail = last.tailSize();
            tailMax = Math.max(tailMax, tail);
            if (tail > 0 && (tailBefore == 0 || last.seals() > seals)) first = now;
        }

        private int tailNow() {
            return msPerWrite == 0 ? 0 : index.stats().tailSize();
        }

        /** the seals and merges since the last look; a seal is of the kind given, and a look that saw several seals shares their rows out */
        private void account(String kind) {
            TieredIndex.Stats s = index.stats();
            long seals = s.seals() - last.seals(),
                rows = s.sealedVectors() - last.sealedVectors();
            if (seals > 0) {
                if (seals > 1) sizes.merge("sealsShared", seals, Long::sum);
                for (long i = 0; i < seals; i++) {
                    long r = rows / seals + (i < rows % seals ? 1 : 0);
                    sizes.merge(kind + "Seals", 1L, Long::sum);
                    sizes.merge(kind + "SealRows", r, Long::sum);
                    String bucket = r <= 1 ? "1" : r <= 10 ? "2to10" : r <= 100 ? "11to100" : r <= 1000 ? "101to1000" : "Over1000";
                    sizes.merge(kind + "SealRows" + bucket, 1L, Long::sum);
                }
            }
            sizes.merge("merges", s.merges() - last.merges(), Long::sum);
            sizes.merge("mergedRows", s.mergedVectors() - last.mergedVectors(), Long::sum);
            segmentsMax = Math.max(segmentsMax, s.segments());
            last = s;
        }

        /**
         * With {@code reopen}, the tier is written to its directory, closed and opened again before the searches of a checkpoint, so that
         * its segments are those that {@code open} reads, and their vectors are where {@code vectorStorage} says (idea S14).
         */
        @Override
        public void beforeCheckpoint() {
            if (!reopen) return;
            try {
                if (dir == null) dir = Files.createTempDirectory("agent-memory-tier");
                index.checkpoint(dir);
                openAgain(dir);
                reopens++;
            } catch (IOException e) {
                throw new UncheckedIOException(e);
            }
        }

        /** closes the tier, which writes nothing, and opens the one that the directory holds; the counts of the closed one are kept */
        private void openAgain(Path from) throws IOException {
            TieredIndex.Stats s = index.stats();
            built += s.sealedVectors() + s.mergedVectors();
            rebuilt += s.mergedVectors();
            if (earlier == null && index.lastError() != null) earlier = index.lastError().toString();
            index.close();
            index = TieredIndex.open(from, config, INLINE);
        }

        @Override
        public boolean fullFilteredAnswers() {
            return true;
        }

        @Override
        public boolean persists() {
            return true;
        }

        /** a checkpoint into a directory of its own, apart from the one of the setting {@code reopen} */
        @Override
        public void persist() {
            try {
                if (saved == null) saved = Files.createTempDirectory("agent-memory-saved");
                index.checkpoint(saved);
            } catch (IOException e) {
                throw new UncheckedIOException(e);
            }
        }

        @Override
        public void reopen() {
            if (saved == null) throw new IllegalStateException("nothing was persisted");
            try {
                openAgain(saved);
            } catch (IOException e) {
                throw new UncheckedIOException(e);
            }
        }

        /** with {@code reopen}: where the rows are, and the bytes of the files, of which the vectors of {@code MAPPED} are not on the heap */
        @Override
        public Map<String, Long> counters() {
            if (msPerWrite > 0) {
                Map<String, Long> own = new LinkedHashMap<>(sizes);
                own.put("segmentsMax", segmentsMax);
                own.put("tailMax", tailMax);
                own.put("hostWaits", hostWaits);
                own.put("segmentsFinal", (long) index.segmentCount());
                own.put("tailFinal", (long) index.stats().tailSize());
                own.put("bigMerges", index.stats().bigMerges());
                own.put("minutes", Math.round(now / 60_000.0));
                return own;
            }
            if (!reopen || dir == null) return Map.of();
            long segmentRows = Arrays.stream(index.segmentSizes()).asLongStream().sum();
            Map<String, Long> own = new LinkedHashMap<>();
            own.put("reopens", reopens);
            own.put("segmentRows", segmentRows);
            own.put("tailRows", (long) index.stats().tailSize());
            // what the segments map, from their layout: a codes-only segment (#562) has no vector to map whatever the storage says
            long mappedRows = 0;
            for (TieredIndex.SegmentLayout l : index.segmentLayouts()) if (l.mapped()) mappedRows += l.rows();
            own.put("mappedVectorBytes", 4L * dim * mappedRows);
            try (Stream<Path> files = Files.list(dir)) {
                own.put("segmentDirectoryBytes", files.mapToLong(f -> f.toFile().length()).sum());
            } catch (IOException e) {
                throw new UncheckedIOException(e);
            }
            return own;
        }

        @Override
        public void put(long id, float[] v) {
            beforeWrite(1);
            int tail = tailNow();
            index.add(id, v);
            afterWrite(tail);
        }

        @Override
        public void delete(long id) {
            beforeWrite(1);
            int tail = tailNow();
            index.delete(id);
            afterWrite(tail);
        }

        @Override
        public boolean atomicBatches() {
            return true;
        }

        @Override
        public void applyBatch(List<Runbook.Op> writes) {
            beforeWrite(writes.size());
            int tail = tailNow();
            applyBatchNow(writes);
            afterWrite(tail);
        }

        private void applyBatchNow(List<Runbook.Op> writes) {
            List<TieredIndex.IdVector> adds = new ArrayList<>();
            List<Long> deletes = new ArrayList<>();
            for (Runbook.Op w : writes) {
                if (w.kind() == Runbook.Kind.DELETE) deletes.add(w.id());
                else adds.add(new TieredIndex.IdVector(w.id(), w.vec()));
            }
            index.apply(new TieredIndex.Batch(adds, deletes));
        }

        @Override
        public void maintain() {
            index.maintain();
            if (msPerWrite > 0) account("size");
        }

        @Override
        public Hit[] search(float[] q, int k, LongPredicate allow) {
            if (msPerWrite > 0) {
                sizes.merge("searchCalls", 1L, Long::sum);
                sizes.merge("segmentsSearched", (long) index.segmentCount(), Long::sum);
            }
            return index.search(q, k, allow);
        }

        @Override
        public long rowsBuilt() {
            TieredIndex.Stats s = index.stats();
            return built + s.sealedVectors() + s.mergedVectors();
        }

        @Override
        public long rowsRebuilt() {
            return rebuilt + index.stats().mergedVectors();
        }

        @Override
        public void describe(GraphShape shape, float[][] centres) {
            shape.add(index, centres);
        }

        @Override
        public long bytesHeld() {
            return index.bytesHeld();
        }

        @Override
        public String failure() {
            if (earlier != null) return earlier;
            return index.lastError() == null ? null : index.lastError().toString();
        }

        @Override
        public void close() {
            index.close();
            delete(dir);
            delete(saved);
            dir = null;
            saved = null;
        }

        private static void delete(Path directory) {
            if (directory == null) return;
            try (Stream<Path> files = Files.walk(directory)) {
                files.sorted(Comparator.reverseOrder()).forEach(f -> f.toFile().delete());
            } catch (IOException e) {
                throw new UncheckedIOException(e);
            }
        }
    }

    /**
     * One mutable {@link GraphIndex} with adds and deletes, and {@code consolidate()} when the deleted nodes are more than
     * {@code consolidateAt} times the live ones.
     */
    final class Graph implements MemoryArm {

        private final GraphIndex index;
        private final double consolidateAt;
        private long added;

        Graph(int dim, GraphIndex.Params params, double consolidateAt) {
            this.index = new GraphIndex(dim, Metric.COSINE, params);
            this.consolidateAt = consolidateAt;
        }

        @Override
        public void put(long id, float[] v) {
            index.add(id, v);
            added++;
        }

        @Override
        public void delete(long id) {
            index.delete(id);
        }

        @Override
        public void maintain() {
            int dead = index.tombstoneCount();
            if (dead > 0 && dead > consolidateAt * index.size()) index.consolidate();
        }

        @Override
        public Hit[] search(float[] q, int k, LongPredicate allow) {
            return index.search(q, k, allow);
        }

        @Override
        public boolean fullFilteredAnswers() {
            return true;
        }

        @Override
        public void describe(GraphShape shape, float[][] centres) {
            shape.add(index, centres);
        }

        @Override
        public long rowsBuilt() {
            return added;
        }

        @Override
        public long bytesHeld() {
            return index.bytesHeld();
        }

        @Override
        public void close() {
            index.close();
        }
    }

    /**
     * One {@link IvfIndex}: k-means lists, trained when the live count first reaches {@code trainAt}, and trained again when it says
     * {@code needsRetrain()} (drift of the added rows from their centroids, a list that grew far above the mean, or growth). The retrain
     * runs on the calling thread inside {@code maintain()}, after the write that made it due, so its distances count as write work.
     */
    final class Ivf implements MemoryArm {

        private final IvfIndex index;
        private final IvfIndex.Params params;
        /** the trainings so far at each checkpoint, so that a result says between which checkpoints the lists were trained again */
        private final Map<String, Long> atCheckpoint = new LinkedHashMap<>();
        /** the checkpoints and the trainings of the arms that this one replaced at restarts, so that both numbers go on across them */
        private int checkpointsBefore;
        private long trainingsBefore;

        Ivf(int dim, IvfIndex.Params params) {
            this.index = new IvfIndex(dim, Metric.COSINE, params);
            this.params = params;
        }

        @Override
        public void put(long id, float[] v) {
            index.add(id, v);
        }

        @Override
        public void delete(long id) {
            index.delete(id);
        }

        @Override
        public void maintain() {
            index.compactIfNeeded();
            index.retrainIfNeeded();
        }

        @Override
        public void beforeCheckpoint() {
            atCheckpoint.put("trainingsAtCheckpoint" + (checkpointsBefore + atCheckpoint.size()), trainingsBefore + index.rebuildCount());
        }

        @Override
        public void replaces(MemoryArm previous) {
            if (previous instanceof Ivf p) {
                checkpointsBefore = p.checkpointsBefore + p.atCheckpoint.size();
                trainingsBefore = p.trainingsBefore + p.index.rebuildCount();
            }
        }

        @Override
        public Hit[] search(float[] q, int k, LongPredicate allow) {
            return index.search(q, k, allow);
        }

        @Override
        public Map<String, Long> counters() {
            Map<String, Long> own = new LinkedHashMap<>();
            own.put("nlist", (long) index.nlist());
            own.put("trainings", (long) index.rebuildCount());
            own.putAll(atCheckpoint);
            return own;
        }

        @Override
        public String about() {
            return "quant=" + params.quant + " overlap=" + params.overlap + " nprobe=" + params.nprobe + " nlist=" + params.nlist;
        }

        @Override
        public String failure() {
            return index.lastError() == null ? null : index.lastError().toString();
        }

        @Override
        public long bytesHeld() {
            return index.bytesHeld();
        }

        @Override
        public void close() {
            index.close();
        }
    }

    /**
     * The control of the graphs that live through changes (issue #161): at every checkpoint a new {@link GraphIndex} is built from the live
     * rows, in the order of their last write, and the checkpoint is searched in it. Between the checkpoints every search is exact, so this
     * arm says nothing about searches under writes.
     */
    final class Rebuild implements MemoryArm {

        private final int dim;
        private final GraphIndex.Params params;
        private final FlatIndex exact;
        private final LinkedHashMap<Long, float[]> rows = new LinkedHashMap<>();
        private GraphIndex built;
        private long builtRows;

        Rebuild(int dim, GraphIndex.Params params) {
            this.dim = dim;
            this.params = params;
            this.exact = new FlatIndex(dim, Metric.COSINE);
        }

        @Override
        public void put(long id, float[] v) {
            exact.add(id, v);
            rows.remove(id);
            rows.put(id, v);
        }

        @Override
        public void delete(long id) {
            exact.delete(id);
            rows.remove(id);
        }

        @Override
        public void maintain() {
            exact.compactIfNeeded();
        }

        @Override
        public void beforeCheckpoint() {
            if (built != null) built.close();
            built = new GraphIndex(dim, Metric.COSINE, params);
            rows.forEach(built::add);
            builtRows += rows.size();
        }

        @Override
        public Hit[] search(float[] q, int k, LongPredicate allow) {
            return exact.search(q, k, allow);
        }

        @Override
        public Hit[] checkpointSearch(float[] q, int k, LongPredicate allow) {
            return built.search(q, k, allow);
        }

        @Override
        public boolean fullFilteredAnswers() {
            return true;
        }

        @Override
        public void describe(GraphShape shape, float[][] centres) {
            shape.add(built, centres);
        }

        @Override
        public long rowsBuilt() {
            return builtRows;
        }

        @Override
        public long bytesHeld() {
            return built == null ? 0 : built.bytesHeld();
        }

        @Override
        public void close() {
            if (built != null) built.close();
            exact.close();
        }
    }
}
