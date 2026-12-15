package ai.humem.tiervec;

import io.github.jbellis.jvector.disk.ReaderSupplier;
import io.github.jbellis.jvector.disk.ReaderSupplierFactory;
import io.github.jbellis.jvector.graph.GraphIndexBuilder;
import io.github.jbellis.jvector.graph.GraphSearcher;
import io.github.jbellis.jvector.graph.ImmutableGraphIndex;
import io.github.jbellis.jvector.graph.NodesIterator;
import io.github.jbellis.jvector.graph.RandomAccessVectorValues;
import io.github.jbellis.jvector.graph.SearchResult;
import io.github.jbellis.jvector.graph.disk.GraphIndexWriter;
import io.github.jbellis.jvector.graph.disk.GraphIndexWriterTypes;
import io.github.jbellis.jvector.graph.disk.OnDiskGraphIndex;
import io.github.jbellis.jvector.graph.disk.OnDiskGraphIndexCompactor;
import io.github.jbellis.jvector.graph.disk.OrdinalMapper;
import io.github.jbellis.jvector.graph.disk.feature.FeatureId;
import io.github.jbellis.jvector.graph.disk.feature.InlineVectors;
import io.github.jbellis.jvector.graph.similarity.BuildScoreProvider;
import io.github.jbellis.jvector.graph.similarity.DefaultSearchScoreProvider;
import io.github.jbellis.jvector.util.Bits;
import io.github.jbellis.jvector.util.FixedBitSet;
import io.github.jbellis.jvector.vector.VectorSimilarityFunction;
import io.github.jbellis.jvector.vector.VectorizationProvider;
import io.github.jbellis.jvector.vector.types.VectorFloat;
import io.github.jbellis.jvector.vector.types.VectorTypeSupport;
import java.io.EOFException;
import java.io.IOException;
import java.io.InputStream;
import java.lang.reflect.Constructor;
import java.lang.reflect.Field;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.nio.channels.FileChannel;
import java.nio.file.Files;
import java.nio.file.Path;
import java.security.MessageDigest;
import java.time.Instant;
import java.util.AbstractList;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.HashMap;
import java.util.HexFormat;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Properties;
import java.util.SplittableRandom;
import java.util.TreeMap;
import java.util.concurrent.ForkJoinPool;
import java.util.concurrent.atomic.AtomicLong;
import java.util.stream.IntStream;
import java.util.stream.Stream;
import java.util.zip.CRC32;

/**
 * One large graph and one small graph, merged over many generations with deletes, by tiervec and by JVector's {@code OnDiskGraphIndexCompactor}
 * (issue #249; results/249/README.md). One run is one arm:
 *
 * <ul>
 *   <li>{@code tier-rebuild} and {@code tier-insert}: a {@link TieredIndex} with one segment and a sealed tail, merged by {@code mergeNow} with
 *       {@link TieredIndex.MergeMode#REBUILD} or {@link TieredIndex.MergeMode#INSERT}, then written by {@code checkpoint}.
 *   <li>{@code jv-compact}: a persisted JVector graph (the base) and a live JVector graph of the added rows, both on disk with their vectors
 *       inline, merged by the stock compactor, which drops the deleted rows of the base. This is the design of ArcadeDB's branch.
 *   <li>{@code jv777-compact}: the same with both graphs stored without vectors and the vectors given by the caller, through the constructor that
 *       datastax/jvector#777 adds (looked up by reflection, so this class compiles against a release that does not have it). The caller gives
 *       the vectors of live rows only: a request for a deleted row is counted and fails the run, as a host that dropped them would fail.
 *   <li>{@code jv-rebuild}: a JVector graph built again over all live rows every generation, the control of what a merge saves.
 * </ul>
 *
 * <p>The rows are generated from {@code --seed}: unit vectors near a {@code --latent}-dimensional space with {@code --clusters} clusters, plus
 * isotropic noise. With {@code --data}, a directory that scripts/prep_pool.py wrote, the rows and queries are instead vectors of that pool of real
 * embeddings: a permutation of the pool from {@code --seed}, its first {@code --queries} vectors the queries and the next ones the rows, so a
 * query is never a row. Every arm gets the same rows, the same deletes and the same adds. A generation deletes {@code --churn-pct} percent of the rows
 * live at its start and adds the same percent of {@code --base} new rows. After the base build and after every merge (a checkpoint) the run
 * reports recall@k at a fixed {@code --ef} against an exact scan of the live rows, the share of queries below a recall of 0.9, a sample of live
 * rows searched with their own vectors and not returned, the live rows that no walk from the entry node reaches on layer 0, the live rows the
 * graph does not hold, and the deleted rows it still holds. It also searches up to {@code --self-queries} live rows (a seeded sample, the same
 * for every arm) with their own vectors at {@code --ef} and counts the lost ones, as the agent-memory benchmark does (#256): a row is lost when
 * the answer does not hold it, unless the answer holds k rows that each score at least the row's own score (a tie). Recall is also reported
 * at every search beam of {@code --ef-more}, with no bar. For a tiervec arm every checkpoint also writes the layer-0 in-degree histograms of the
 * live rows and of the self-searched rows, by the generation that added the row ({@code INDEG}, {@code SELFHIST}), and one {@code SELFLOST} line
 * per lost row with its generation, in-degree, level, and whether a search at ef 20 and at ef 100 finds it (#283).
 *
 * <p>The work of the seal (the live graph) and of the merge is counted: distance computations, through the copy of the library made by
 * scripts/instrument_distances.py ({@link DistanceCount}) and the copy of JVector's VectorUtil made by scripts/instrument_jvector.py
 * ({@link JvCount}); rows written and rows put into a graph; bytes of the merged result and bytes written by the process (/proc/self/io). The run
 * refuses to start when its arm would not be counted. Times are wall times of one process and are indicative only.
 *
 * <p>Options are {@code --key value} pairs, see {@link #defaults()}. The exit code is 1 when a check fails (an exception, a deleted or unknown id
 * in an answer, a mapping of the compactor that is not one ordinal per live row), and 2 for a wrong option or a run that would not be counted.
 */
public final class CompactorMerges {

    private CompactorMerges() {}

    static final VectorTypeSupport VTS = VectorizationProvider.getInstance().getVectorTypeSupport();
    static final VectorSimilarityFunction VSF = VectorSimilarityFunction.DOT_PRODUCT;
    static final List<String> ARMS = List.of("tier-rebuild", "tier-insert", "jv-compact", "jv777-compact", "jv-rebuild");

    static Map<String, String> defaults() {
        Map<String, String> d = new LinkedHashMap<>();
        d.put("arm", ""); // required, one of ARMS
        d.put("base", "100000"); // rows of the first build
        d.put("churn-pct", "5"); // rows deleted per generation, percent of the live rows; as many rows added, percent of the base
        d.put("generations", "10");
        d.put("dim", "128");
        d.put("latent", "16"); // dimension of the space the rows are near
        d.put("clusters", "64");
        d.put("noise", "0.3"); // standard deviation of the isotropic noise of a coordinate, before the row is made a unit vector
        d.put("queries", "200");
        d.put("k", "10");
        d.put("ef", "100"); // search beam of every arm (JVector: rerankK)
        d.put("efc", "100"); // build beam of every arm
        d.put("m", "16"); // tiervec M (2 M links on layer 0); JVector gets a maximum degree of 2 M
        d.put("jv-alpha", "1.2"); // the values of JVector's own examples
        d.put("jv-overflow", "1.2");
        d.put("threads", "2"); // threads of a build, a seal and a merge, in every arm
        d.put("ef-more", ""); // more search beams, comma separated, whose recall is reported too
        d.put("self-sample", "1000"); // live rows searched with their own vector at every checkpoint
        d.put("self-queries", "10000"); // live rows searched with their own vector for the lost-row count of #256 (all when fewer are live)
        d.put("data", ""); // a directory of scripts/prep_pool.py (pool.f32, meta.properties) instead of generated rows
        d.put("seed", "42");
        d.put("work", ""); // required: an empty directory for the files of the arm
        d.put("jvector-label", ""); // what JVector is: a release, or the repository and commit of a build
        d.put("host-label", "");
        d.put("repo", ".");
        d.put("out", "");
        return d;
    }

    public static void main(String[] args) throws Exception {
        Map<String, String> o = defaults();
        try {
            for (int i = 0; i < args.length; i += 2) {
                if (!args[i].startsWith("--") || !o.containsKey(args[i].substring(2)) || i + 1 >= args.length) throw new IllegalArgumentException(
                    "bad option " + args[i] + " (options are --key value pairs: " + defaults().keySet() + ")"
                );
                o.put(args[i].substring(2), args[i + 1]);
            }
            if (!ARMS.contains(o.get("arm"))) throw new IllegalArgumentException("--arm is one of " + ARMS);
            if (o.get("work").isEmpty()) throw new IllegalArgumentException("--work is required");
            double churn = Double.parseDouble(o.get("churn-pct"));
            if (!(churn > 0 && churn <= MergeGenerations.MAX_DELETE_PCT)) throw new IllegalArgumentException(
                "--churn-pct is above 0 and at most " + MergeGenerations.MAX_DELETE_PCT
            );
        } catch (IllegalArgumentException e) {
            System.err.println(e.getMessage());
            System.exit(2);
            return;
        }
        boolean tier = o.get("arm").startsWith("tier");
        if (tier ? !DistanceCount.active() : !JvCount.active()) {
            System.err.println(
                "the comparison counts distance computations: compile " +
                    (tier
                        ? "the copy of scripts/instrument_distances.py"
                        : "the copy of VectorUtil of scripts/instrument_jvector.py, before the JVector jar on the class path")
            );
            System.exit(2);
            return;
        }
        System.exit(new Run(o).go());
    }

    /** distance work of all threads so far: whole float vectors, elements of partial products, codes */
    static long[] work() {
        long[] j = JvCount.soFar(),
            t = DistanceCount.allThreads();
        return new long[] { j[0] + t[0], j[1], j[2] + t[1] };
    }

    /** write_bytes and wchar of /proc/self/io */
    static long[] io() {
        long wb = -1,
            wc = -1;
        for (String l : Bench.readLines("/proc/self/io")) {
            if (l.startsWith("write_bytes:")) wb = Long.parseLong(l.substring(12).trim());
            if (l.startsWith("wchar:")) wc = Long.parseLong(l.substring(6).trim());
        }
        return new long[] { wb, wc };
    }

    static Object read(Object owner, String name) {
        try {
            Field f = owner.getClass().getDeclaredField(name);
            f.setAccessible(true);
            return f.get(owner);
        } catch (ReflectiveOperationException e) {
            throw new IllegalStateException(owner.getClass().getSimpleName() + " has no readable field " + name, e);
        }
    }

    /** rows near a low-dimensional space with clusters; W and the centres come from seed - 1, so rows and queries share them */
    static float[][] generate(int n, int dim, int latent, int clusters, double noise, long seed, long stream) {
        SplittableRandom shape = new SplittableRandom(seed - 1);
        float[][] w = new float[dim][latent];
        for (float[] row : w) for (int j = 0; j < latent; j++) row[j] = (float) (shape.nextGaussian() / Math.sqrt(latent));
        float[][] centre = new float[clusters][latent];
        for (float[] c : centre) for (int j = 0; j < latent; j++) c[j] = (float) (2 * shape.nextGaussian());
        SplittableRandom r = new SplittableRandom(seed + stream);
        float[][] out = new float[n][dim];
        float[] z = new float[latent];
        for (float[] x : out) {
            float[] c = centre[r.nextInt(clusters)];
            for (int j = 0; j < latent; j++) z[j] = (float) (c[j] + r.nextGaussian());
            double norm = 0;
            for (int i = 0; i < dim; i++) {
                double s = noise * r.nextGaussian();
                for (int j = 0; j < latent; j++) s += w[i][j] * z[j];
                x[i] = (float) s;
                norm += s * s;
            }
            float inv = (float) (1 / Math.sqrt(norm));
            for (int i = 0; i < dim; i++) x[i] *= inv;
        }
        return out;
    }

    /** rows and queries of a real pool: a permutation of the pool from the seed, the first nq vectors the queries, the next n the rows */
    record Data(float[][] rows, float[][] qs, int dim, String about) {}

    static Data pool(Path dir, int n, int nq, long seed) throws IOException {
        Properties meta = new Properties();
        try (var in = Files.newBufferedReader(dir.resolve("meta.properties"))) {
            meta.load(in);
        }
        int count = Integer.parseInt(meta.getProperty("count")),
            dim = Integer.parseInt(meta.getProperty("dim"));
        Path f = dir.resolve("pool.f32");
        if (Files.size(f) != (long) count * dim * Float.BYTES) throw new IllegalArgumentException(
            f + " has " + Files.size(f) + " bytes, not " + count + " vectors of " + dim
        );
        if (count < n + nq) throw new IllegalArgumentException("the pool holds " + count + " vectors, the run needs " + n + " rows and " + nq + " queries");
        int[] perm = new int[count];
        for (int i = 0; i < count; i++) perm[i] = i;
        SplittableRandom r = new SplittableRandom(Bench.mix(seed) + 31);
        for (int i = 0; i < n + nq; i++) MergeGenerations.swap(perm, i, i + r.nextInt(count - i));
        float[][] qs = new float[nq][dim],
            rows = new float[n][dim];
        ByteBuffer buf = ByteBuffer.allocate(dim * Float.BYTES).order(ByteOrder.LITTLE_ENDIAN);
        try (FileChannel ch = FileChannel.open(f)) {
            for (int i = 0; i < n + nq; i++) {
                buf.clear();
                long at = (long) perm[i] * dim * Float.BYTES;
                while (buf.hasRemaining()) if (ch.read(buf, at + buf.position()) < 0) throw new EOFException(f.toString());
                buf.flip();
                buf.asFloatBuffer().get(i < nq ? qs[i] : rows[i - nq]);
            }
        }
        String about =
            "source=pool poolCount=" +
            count +
            " poolSha256=" +
            meta.getProperty("poolSha256", "unknown") +
            " poolSource=" +
            meta.getProperty("source", "unknown") +
            " poolRevision=" +
            meta.getProperty("revision", "unknown") +
            " poolShards=" +
            meta.getProperty("shards", "unknown");
        return new Data(rows, qs, dim, about);
    }

    static float dot(float[] a, float[] b) {
        float s = 0;
        for (int i = 0; i < a.length; i++) s += a[i] * b[i];
        return s;
    }

    static String sha256(Path p) {
        try (InputStream in = Files.newInputStream(p)) {
            MessageDigest md = MessageDigest.getInstance("SHA-256");
            byte[] buf = new byte[1 << 16];
            for (int n; (n = in.read(buf)) > 0; ) md.update(buf, 0, n);
            return HexFormat.of().formatHex(md.digest());
        } catch (Exception e) {
            return "unknown";
        }
    }

    /** what one arm does; the driver counts and times each call */
    interface Arm extends AutoCloseable {
        void build(int[] ids) throws Exception;

        /** the deletes of a generation, and the small graph of its added rows */
        void seal(int[] deleted, int[] added) throws Exception;

        /** {rowsWritten, rowsBuilt, rowsRelinked, outBytes}; -1 where the arm has no such number */
        long[] merge(int[] live, int liveCount) throws Exception;

        /** bytes of the merged result that this step writes */
        long persist() throws Exception;

        long[] search(float[] q, int k, int ef);

        /** {graph nodes that are live rows, graph nodes that are deleted rows, live nodes not reached from the entry on layer 0} */
        long[] shape() throws Exception;

        String about();
    }

    // ---- tiervec ----

    static final class TierArm implements Arm {

        final Run run;
        final TieredIndex.MergeMode mode;
        final Path dir;
        TieredIndex tier;

        TierArm(Run run, TieredIndex.MergeMode mode) {
            this.run = run;
            this.mode = mode;
            this.dir = run.work.resolve("tier");
        }

        @Override
        public void build(int[] ids) throws Exception {
            GraphIndex.Params gp0 = GraphIndex.Params.defaults().withM(run.m).withEfConstruction(run.efc);
            GraphIndex.Params gp = new GraphIndex.Params(
                gp0.M(),
                gp0.efConstruction(),
                run.ef,
                gp0.alpha(),
                false,
                gp0.seed(),
                gp0.outsideDraws(),
                gp0.fp16(),
                false
            );
            TieredIndex.Config d = TieredIndex.Config.defaults();
            TieredIndex.Config cfg = new TieredIndex.Config(
                MergeGenerations.TAIL_LIMIT,
                0L,
                d.smallLimit(),
                MergeGenerations.MAX_SEGMENTS,
                d.mergeFan(),
                d.deadFraction(),
                0,
                d.hardTailFactor(),
                Quant.NONE,
                gp,
                run.threads,
                false,
                0.0,
                mode
            );
            run.out.line("CONFIG " + cfg);
            tier = new TieredIndex(run.dim, Metric.COSINE, cfg);
            tier.rebuildFrom(
                new AbstractList<TieredIndex.IdVector>() {
                    @Override
                    public TieredIndex.IdVector get(int i) {
                        return new TieredIndex.IdVector(ids[i], run.rows[ids[i]]);
                    }

                    @Override
                    public int size() {
                        return ids.length;
                    }
                }
            );
            Files.createDirectories(dir);
            tier.checkpoint(dir);
        }

        @Override
        public void seal(int[] deleted, int[] added) {
            for (int id : deleted) if (!tier.delete(id)) throw new IllegalStateException("the delete of the live id " + id + " returned false");
            for (int id : added) tier.add(id, run.rows[id]);
            tier.sealNow();
            int[] sizes = tier.stats().segmentSizes();
            if (sizes.length != 2) throw new IllegalStateException("before the merge the tier has segments " + Arrays.toString(sizes));
        }

        @Override
        public long[] merge(int[] live, int liveCount) {
            TieredIndex.Stats s0 = tier.stats();
            tier.mergeNow();
            TieredIndex.Stats s1 = tier.stats();
            if (s1.merges() - s0.merges() != 1 || s1.segments() != 1 || s1.failures() != 0 || tier.lastError() != null) throw new IllegalStateException(
                "mergeNow ran " + (s1.merges() - s0.merges()) + " merges, segments " + Arrays.toString(s1.segmentSizes()) + ", " + tier.lastError()
            );
            return new long[] { s1.segmentSizes()[0], s1.mergedVectors() - s0.mergedVectors(), -1, -1 };
        }

        @Override
        public long persist() throws IOException {
            Map<String, Long> before = files(dir);
            tier.checkpoint(dir);
            long bytes = 0;
            for (Map.Entry<String, Long> e : files(dir).entrySet()) if (!before.containsKey(e.getKey())) bytes += e.getValue();
            return bytes;
        }

        static Map<String, Long> files(Path dir) throws IOException {
            Map<String, Long> m = new HashMap<>();
            try (Stream<Path> s = Files.list(dir)) {
                for (Path p : (Iterable<Path>) s::iterator) m.put(p.getFileName().toString(), Files.size(p));
            }
            return m;
        }

        @Override
        public long[] search(float[] q, int k, int ef) {
            Hit[] h = tier.search(q, k, null, ef);
            long[] ids = new long[h.length];
            for (int i = 0; i < h.length; i++) ids[i] = h[i].id();
            return ids;
        }

        @Override
        public long[] shape() {
            GraphShape s = new GraphShape();
            s.add(tier, new float[][] { new float[run.dim] });
            long total = 0;
            for (Object segment : (Object[]) read(read(tier, "view"), "segs")) total += ((SealedGraph) read(segment, "g")).n;
            return new long[] { s.nodes, total - s.nodes, s.unreached };
        }

        /**
         * The layer-0 in-degree and the level of every row of the one sealed segment, indexed by row id, -1 for an id the segment does not
         * hold (#283). Every row of the segment is live here: a checkpoint follows a merge that dropped the hidden rows.
         */
        int[][] degrees() {
            Object[] segs = (Object[]) read(read(tier, "view"), "segs");
            if (segs.length != 1) throw new IllegalStateException("in-degrees need one segment, the tier has " + segs.length);
            SealedGraph g = (SealedGraph) read(segs[0], "g");
            int[] in = new int[run.rows.length];
            int[] lv = new int[run.rows.length];
            Arrays.fill(in, -1);
            for (int r = 0; r < g.n; r++) {
                in[(int) g.ids[r]] = 0;
                lv[(int) g.ids[r]] = g.level[r];
            }
            for (int r = 0; r < g.n; r++) for (int e = g.off0[r]; e < g.off0[r + 1]; e++) in[(int) g.ids[g.edges0[e]]]++;
            return new int[][] { in, lv };
        }

        @Override
        public String about() {
            return "library=tiervec mode=" + mode;
        }

        @Override
        public void close() {
            if (tier != null) tier.close();
        }
    }

    // ---- JVector ----

    /** the vectors of a graph's ordinals; with live set, a request for an ordinal that is not live is counted, and fails when fail is set */
    static final class OrdVectors implements RandomAccessVectorValues {

        final VectorFloat<?>[] all;
        final int[] idOf;
        final int n, dim;
        final FixedBitSet live;
        final AtomicLong deadAsks;

        OrdVectors(VectorFloat<?>[] all, int[] idOf, int n, int dim, FixedBitSet live, AtomicLong deadAsks) {
            this.all = all;
            this.idOf = idOf;
            this.n = n;
            this.dim = dim;
            this.live = live;
            this.deadAsks = deadAsks;
        }

        @Override
        public int size() {
            return n;
        }

        @Override
        public int dimension() {
            return dim;
        }

        @Override
        public VectorFloat<?> getVector(int ord) {
            if (live != null && !live.get(ord)) {
                deadAsks.incrementAndGet();
                throw new IllegalStateException("the compactor asked the caller for the vector of the deleted ordinal " + ord);
            }
            return all[idOf[ord]];
        }

        @Override
        public boolean isValueShared() {
            return false;
        }

        @Override
        public RandomAccessVectorValues copy() {
            return this;
        }
    }

    abstract static class JvArm implements Arm {

        final Run run;
        final ForkJoinPool pool;
        final int degree;
        ImmutableGraphIndex graph;
        GraphSearcher searcher;
        int[] idOf = new int[0];
        int nodes;

        JvArm(Run run) {
            this.run = run;
            this.pool = new ForkJoinPool(run.threads);
            this.degree = 2 * run.m;
        }

        GraphIndexBuilder builder(RandomAccessVectorValues ravv) {
            return new GraphIndexBuilder(
                BuildScoreProvider.randomAccessScoreProvider(ravv, VSF),
                run.dim,
                degree,
                run.efc,
                run.jvOverflow,
                run.jvAlpha,
                true,
                true,
                pool,
                pool
            );
        }

        /** writes a graph with its vectors inline (storedDim = dim) or without them (storedDim = 0); the bytes of the file */
        long write(ImmutableGraphIndex g, RandomAccessVectorValues v, int storedDim, Path p) throws IOException {
            VectorFloat<?> empty = VTS.createFloatVector(0);
            try (
                GraphIndexWriter w = GraphIndexWriter.getBuilderFor(GraphIndexWriterTypes.RANDOM_ACCESS_PARALLEL, g, p)
                    .with(new InlineVectors(storedDim))
                    .build()
            ) {
                w.write(Map.of(FeatureId.INLINE_VECTORS, ord -> new InlineVectors.State(storedDim == 0 ? empty : v.getVector(ord))));
            }
            return Files.size(p);
        }

        void searchOn(ImmutableGraphIndex g, int[] ids, int n) throws IOException {
            if (searcher != null) searcher.close();
            graph = g;
            idOf = ids;
            nodes = n;
            searcher = new GraphSearcher(g);
        }

        @Override
        public long[] search(float[] q, int k, int ef) {
            RandomAccessVectorValues v = new OrdVectors(run.vf, idOf, nodes, run.dim, null, null);
            SearchResult r = searcher.search(
                DefaultSearchScoreProvider.exact(VTS.createFloatVector(q), VSF, v),
                k,
                Math.max(ef, k),
                Float.NEGATIVE_INFINITY,
                0.0f,
                Bits.ALL
            );
            SearchResult.NodeScore[] ns = r.getNodes();
            long[] ids = new long[ns.length];
            for (int i = 0; i < ns.length; i++) ids[i] = idOf[ns[i].node];
            return ids;
        }

        /** every ordinal of these graphs is a live row; the live ordinals that a walk from the entry on layer 0 does not reach */
        @Override
        public long[] shape() throws IOException {
            boolean[] seen = new boolean[nodes];
            try (ImmutableGraphIndex.View view = graph.getView()) {
                ImmutableGraphIndex.NodeAtLevel e = view.entryNode();
                if (e != null) {
                    int[] queue = new int[nodes];
                    int head = 0,
                        tail = 0;
                    queue[tail++] = e.node;
                    seen[e.node] = true;
                    while (head < tail) {
                        NodesIterator it = view.getNeighborsIterator(0, queue[head++]);
                        while (it.hasNext()) {
                            int x = it.nextInt();
                            if (x >= 0 && x < nodes && !seen[x]) {
                                seen[x] = true;
                                queue[tail++] = x;
                            }
                        }
                    }
                }
            }
            long unreached = 0;
            for (boolean s : seen) if (!s) unreached++;
            return new long[] { nodes, 0, unreached };
        }

        String jar() {
            Path p = Path.of(GraphIndexBuilder.class.getProtectionDomain().getCodeSource().getLocation().getPath());
            return (
                "library=jvector jar=" +
                p.getFileName() +
                " jarSha256=" +
                sha256(p) +
                " label=" +
                (run.o.get("jvector-label").isEmpty() ? "none" : run.o.get("jvector-label")) +
                " provider=" +
                VectorizationProvider.getInstance().getClass().getSimpleName() +
                " maxDegree=" +
                degree +
                " alpha=" +
                run.jvAlpha +
                " overflow=" +
                run.jvOverflow +
                " hierarchy=true refine=true"
            );
        }

        @Override
        public void close() throws Exception {
            if (searcher != null) searcher.close();
            pool.shutdown();
        }
    }

    /** a base on disk, a live graph on disk, and the compactor; external: graphs without vectors and the vectors from the caller (#777) */
    static final class CompactArm extends JvArm {

        final boolean external;
        final AtomicLong deadAsks = new AtomicLong();
        final int[] ordOf;
        OnDiskGraphIndex base, live;
        ReaderSupplier baseRs, liveRs;
        Path baseFile, liveFile, next;
        FixedBitSet baseLive;
        int[] liveIds;
        int gen;
        long retainedOnly;

        CompactArm(Run run, boolean external) {
            super(run);
            this.external = external;
            ordOf = new int[run.rows.length];
            Arrays.fill(ordOf, -1);
        }

        int stored() {
            return external ? 0 : run.dim;
        }

        @Override
        public void build(int[] ids) throws Exception {
            RandomAccessVectorValues v = new OrdVectors(run.vf, ids, ids.length, run.dim, null, null);
            try (GraphIndexBuilder b = builder(v)) {
                ImmutableGraphIndex g = b.build(v);
                baseFile = run.work.resolve("base-0.graph");
                write(g, v, stored(), baseFile);
            }
            openBase(ids);
        }

        void openBase(int[] ids) throws IOException {
            baseRs = ReaderSupplierFactory.open(baseFile);
            base = OnDiskGraphIndex.load(baseRs);
            if (base.getIdUpperBound() != ids.length) throw new IllegalStateException(
                "the base holds " + base.getIdUpperBound() + " ordinals, " + ids.length + " rows were written"
            );
            baseLive = new FixedBitSet(ids.length);
            for (int i = 0; i < ids.length; i++) {
                baseLive.set(i);
                ordOf[ids[i]] = i;
            }
            searchOn(base, ids, ids.length);
        }

        @Override
        public void seal(int[] deleted, int[] added) throws Exception {
            for (int id : deleted) {
                int o = ordOf[id];
                if (o < 0 || !baseLive.get(o)) throw new IllegalStateException("the deleted row " + id + " is not a live node of the base");
                baseLive.clear(o);
                ordOf[id] = -1;
            }
            gen++;
            liveIds = added.clone();
            RandomAccessVectorValues v = new OrdVectors(run.vf, liveIds, liveIds.length, run.dim, null, null);
            try (GraphIndexBuilder b = builder(v)) {
                ImmutableGraphIndex g = b.build(v);
                liveFile = run.work.resolve("live-" + gen + ".graph");
                run.sealBytes = write(g, v, stored(), liveFile);
            }
            liveRs = ReaderSupplierFactory.open(liveFile);
            live = OnDiskGraphIndex.load(liveRs);
        }

        @Override
        public long[] merge(int[] liveRows, int liveCount) throws Exception {
            FixedBitSet liveAll = new FixedBitSet(liveIds.length);
            for (int i = 0; i < liveIds.length; i++) liveAll.set(i);
            List<OnDiskGraphIndex> sources = List.of(base, live);
            List<FixedBitSet> alive = List.of(baseLive, liveAll);
            OnDiskGraphIndexCompactor c;
            if (external) {
                Constructor<OnDiskGraphIndexCompactor> k;
                try {
                    k = OnDiskGraphIndexCompactor.class.getConstructor(
                        List.class,
                        List.class,
                        List.class,
                        List.class,
                        VectorSimilarityFunction.class,
                        ForkJoinPool.class
                    );
                } catch (NoSuchMethodException e) {
                    throw new IllegalStateException("this JVector has no constructor with vectors from the caller (datastax/jvector#777)", e);
                }
                List<RandomAccessVectorValues> vectors = List.of(
                    new OrdVectors(run.vf, idOf, base.getIdUpperBound(), run.dim, baseLive, deadAsks),
                    new OrdVectors(run.vf, liveIds, liveIds.length, run.dim, liveAll, deadAsks)
                );
                c = k.newInstance(sources, vectors, null, alive, VSF, pool);
            } else {
                c = new OnDiskGraphIndexCompactor(sources, alive, VSF, pool);
            }
            next = run.work.resolve("base-" + gen + ".graph");
            c.compact(next);
            retainedOnly = ((AtomicLong) read(c, "retainedOnlyNodes")).get();
            List<OrdinalMapper> maps = c.ordinalMappers();
            int written = baseLive.cardinality() + liveIds.length;
            int[] ids = new int[written];
            Arrays.fill(ids, -1);
            int[][] srcIds = { idOf, liveIds };
            FixedBitSet[] srcLive = { baseLive, liveAll };
            for (int s = 0; s < 2; s++) {
                for (int o = 0; o < srcIds[s].length; o++) {
                    int to = maps.get(s).oldToNew(o);
                    if (!srcLive[s].get(o)) {
                        if (to != OrdinalMapper.OMITTED) throw new IllegalStateException(
                            "the deleted ordinal " + o + " of source " + s + " has the output ordinal " + to
                        );
                        continue;
                    }
                    if (to < 0 || to >= written || ids[to] != -1) throw new IllegalStateException(
                        "source " + s + " ordinal " + o + " maps to " + to + " of " + written
                    );
                    ids[to] = srcIds[s][o];
                }
            }
            if (written != liveCount) throw new IllegalStateException("the merge wrote " + written + " rows, " + liveCount + " are live");
            pendingIds = ids;
            return new long[] { written, 0, written - retainedOnly, Files.size(next) };
        }

        int[] pendingIds;

        @Override
        public long persist() throws Exception {
            searcher.close();
            searcher = null;
            base.close();
            baseRs.close();
            live.close();
            liveRs.close();
            Files.delete(baseFile);
            Files.delete(liveFile);
            baseFile = next;
            openBase(pendingIds);
            return 0;
        }

        @Override
        public String about() {
            return jar() + " compactor=" + (external ? "callerVectors" : "inlineVectors") + " deadAsks=" + deadAsks.get();
        }

        @Override
        public void close() throws Exception {
            super.close();
            if (base != null) base.close();
            if (baseRs != null) baseRs.close();
        }
    }

    /** a JVector graph built again over the live rows at every merge */
    static final class RebuildArm extends JvArm {

        GraphIndexBuilder current;
        RandomAccessVectorValues vectors;

        RebuildArm(Run run) {
            super(run);
        }

        void rebuild(int[] ids) throws Exception {
            RandomAccessVectorValues v = new OrdVectors(run.vf, ids, ids.length, run.dim, null, null);
            GraphIndexBuilder b = builder(v);
            ImmutableGraphIndex g = b.build(v);
            if (current != null) current.close();
            current = b;
            vectors = v;
            searchOn(g, ids, ids.length);
        }

        @Override
        public void build(int[] ids) throws Exception {
            rebuild(ids);
        }

        @Override
        public void seal(int[] deleted, int[] added) {}

        @Override
        public long[] merge(int[] live, int liveCount) throws Exception {
            rebuild(Arrays.copyOf(live, liveCount));
            return new long[] { liveCount, liveCount, liveCount, -1 };
        }

        @Override
        public long persist() throws IOException {
            Path p = run.work.resolve("rebuilt.graph");
            long bytes = write(graph, vectors, run.dim, p);
            Files.delete(p);
            return bytes;
        }

        @Override
        public String about() {
            return jar() + " compactor=none";
        }

        @Override
        public void close() throws Exception {
            super.close();
            if (current != null) current.close();
        }
    }

    // ---- the driver ----

    static final class Run {

        final Map<String, String> o;
        final int base, add, generations, dim, nq, k, ef, efc, m, threads, selfSample, selfQueries;
        final int[] efMore;
        final String source;
        final double churn;
        final float jvAlpha, jvOverflow;
        final long seed;
        final Path work;
        final float[][] rows, qs;
        final VectorFloat<?>[] vf;
        final List<String> failures = new ArrayList<>();
        final ForkJoinPool scanPool = new ForkJoinPool(Runtime.getRuntime().availableProcessors());
        Bench.Out out;
        boolean[] alive;
        long sealBytes;

        Run(Map<String, String> o) throws IOException {
            this.o = o;
            base = num("base");
            churn = Double.parseDouble(o.get("churn-pct"));
            add = (int) Math.round((base * churn) / 100);
            generations = num("generations");
            nq = num("queries");
            k = num("k");
            ef = num("ef");
            efc = num("efc");
            m = num("m");
            threads = num("threads");
            selfSample = num("self-sample");
            selfQueries = num("self-queries");
            efMore = o.get("ef-more").isEmpty()
                ? new int[0]
                : Arrays.stream(o.get("ef-more").split(","))
                      .mapToInt(x -> Integer.parseInt(x.trim()))
                      .toArray();
            jvAlpha = Float.parseFloat(o.get("jv-alpha"));
            jvOverflow = Float.parseFloat(o.get("jv-overflow"));
            seed = Long.parseLong(o.get("seed"));
            work = Path.of(o.get("work"));
            int n = base + generations * add;
            if (o.get("data").isEmpty()) {
                dim = num("dim");
                rows = generate(n, dim, num("latent"), num("clusters"), Double.parseDouble(o.get("noise")), seed, 0);
                qs = generate(nq, dim, num("latent"), num("clusters"), Double.parseDouble(o.get("noise")), seed, 1_000_003);
                source = "source=synthetic";
            } else {
                Data d = pool(Path.of(o.get("data")), n, nq, seed);
                dim = d.dim();
                rows = d.rows();
                qs = d.qs();
                source = d.about();
            }
            vf = new VectorFloat<?>[n];
            for (int i = 0; i < n; i++) vf[i] = VTS.createFloatVector(rows[i]);
        }

        private int num(String key) {
            return Integer.parseInt(o.get(key));
        }

        private void fail(String why) {
            failures.add(why);
            out.line("FAIL " + why);
        }

        Arm arm() {
            return switch (o.get("arm")) {
                case "tier-rebuild" -> new TierArm(this, TieredIndex.MergeMode.REBUILD);
                case "tier-insert" -> new TierArm(this, TieredIndex.MergeMode.INSERT);
                case "jv-compact" -> new CompactArm(this, false);
                case "jv777-compact" -> new CompactArm(this, true);
                default -> new RebuildArm(this);
            };
        }

        int go() throws Exception {
            out = new Bench.Out(o.get("out"));
            long t0 = System.nanoTime();
            Arm arm = null;
            try {
                out.line("CMERGE-RESULT format=1 harness=ai.humem.tiervec.CompactorMerges");
                header();
                Files.createDirectories(work);
                try (Stream<Path> s = Files.list(work)) {
                    if (s.findAny().isPresent()) throw new IllegalArgumentException("--work " + work + " is not empty");
                }
                arm = arm();
                int[] live = new int[rows.length];
                int liveCount = base;
                for (int i = 0; i < base; i++) live[i] = i;
                alive = new boolean[rows.length];
                for (int i = 0; i < base; i++) alive[i] = true;
                long[] w0 = work();
                long a = System.nanoTime();
                arm.build(Arrays.copyOf(live, base));
                long[] w1 = work();
                out.line(
                    Bench.f(
                        "BASE rows=%d buildFull=%d buildSubEq=%.0f buildCodes=%d buildSeconds=%.3f",
                        base,
                        w1[0] - w0[0],
                        (w1[1] - w0[1]) / (double) dim,
                        w1[2] - w0[2],
                        (System.nanoTime() - a) / 1e9
                    )
                );
                out.line("ABOUT " + arm.about());
                checkpoint(arm, 0, live, liveCount, 0, 0, null, null, null, 0, 0, 0, null);
                int nextId = base;
                for (int g = 1; g <= generations; g++) {
                    int deletes = (int) Math.round((liveCount * churn) / 100);
                    SplittableRandom r = new SplittableRandom(Bench.mix(seed) + g);
                    for (int i = 0; i < deletes; i++) MergeGenerations.swap(live, i, i + r.nextInt(liveCount - i));
                    int[] deleted = Arrays.copyOf(live, deletes);
                    for (int id : deleted) alive[id] = false;
                    System.arraycopy(live, deletes, live, 0, liveCount - deletes);
                    liveCount -= deletes;
                    int[] added = new int[add];
                    for (int i = 0; i < add; i++) {
                        added[i] = nextId++;
                        alive[added[i]] = true;
                        live[liveCount++] = added[i];
                    }
                    sealBytes = 0;
                    long[] s0 = work();
                    long ts = System.nanoTime();
                    arm.seal(deleted, added);
                    long sealNs = System.nanoTime() - ts;
                    long[] s1 = work();
                    long[] io0 = io();
                    long tm = System.nanoTime();
                    long[] merged = arm.merge(live, liveCount);
                    long mergeNs = System.nanoTime() - tm;
                    long[] s2 = work();
                    long tp = System.nanoTime();
                    long persisted = arm.persist();
                    long persistNs = System.nanoTime() - tp;
                    long[] io1 = io();
                    long[] s3 = work();
                    checkpoint(arm, g, live, liveCount, deletes, add, diff(s0, s1), diff(s1, s2), diff(s2, s3), sealNs, mergeNs, persistNs, new long[] {
                        merged[0],
                        merged[1],
                        merged[2],
                        merged[3] < 0 ? persisted : merged[3] + persisted,
                        io1[0] - io0[0],
                        io1[1] - io0[1]
                    });
                }
                out.line("ABOUT-END " + arm.about());
                out.line(Bench.f("MEMORY end rssPeakMB=%.0f", Bench.statusKb("VmHWM") / 1024.0));
            } catch (Throwable e) {
                fail("exception: " + e);
                e.printStackTrace();
            } finally {
                if (arm != null) arm.close();
                scanPool.shutdown();
            }
            for (String why : failures) out.line("CMERGE-FAILURE " + why);
            out.line(
                Bench.f("SUMMARY status=%s failures=%d wallSeconds=%.1f", failures.isEmpty() ? "OK" : "FAIL", failures.size(), (System.nanoTime() - t0) / 1e9)
            );
            out.line("END");
            out.close();
            return failures.isEmpty() ? 0 : 1;
        }

        static long[] diff(long[] a, long[] b) {
            long[] d = new long[a.length];
            for (int i = 0; i < a.length; i++) d[i] = b[i] - a[i];
            return d;
        }

        void header() {
            String label = o.get("host-label").isEmpty() ? Bench.firstLine("/proc/sys/kernel/hostname") : o.get("host-label");
            out.line("RUN started=" + Instant.now() + " host=" + label);
            String sha = Bench.sh("git", "-C", o.get("repo"), "rev-parse", "HEAD");
            out.line("COMMIT sha=" + (sha == null ? "unknown" : sha));
            out.line("CPU model=\"" + Bench.cpuinfoOf(0)[0] + "\" availableProcessors=" + Runtime.getRuntime().availableProcessors());
            out.line(
                "JDK version=" +
                    System.getProperty("java.version") +
                    " vendor=" +
                    System.getProperty("java.vendor") +
                    " runtime=" +
                    System.getProperty("java.runtime.version")
            );
            out.line("JVM maxHeapMiB=" + Runtime.getRuntime().maxMemory() / (1 << 20));
            StringBuilder ps = new StringBuilder();
            for (Map.Entry<String, String> e : new TreeMap<>(o).entrySet())
                ps.append(ps.length() == 0 ? "" : " ")
                    .append(e.getKey())
                    .append('=')
                    .append(e.getValue());
            out.line("PARAMS " + ps);
            CRC32 c = new CRC32();
            for (float[] x : rows) for (float v : x) MergeGenerations.crc(c, Float.floatToIntBits(v));
            CRC32 cq = new CRC32();
            for (float[] x : qs) for (float v : x) MergeGenerations.crc(cq, Float.floatToIntBits(v));
            out.line(
                Bench.f(
                    "DATA rows=%d base=%d addPerGeneration=%d queries=%d dim=%d rowsCrc=%08x queriesCrc=%08x ",
                    rows.length,
                    base,
                    add,
                    nq,
                    dim,
                    c.getValue(),
                    cq.getValue()
                ) + source
            );
        }

        /** the exact top k of a query over the live rows: score, then lower id first */
        long[] exact(float[] q, int[] live, int liveCount) {
            float[] bs = new float[k];
            int[] bi = new int[k];
            int n = 0;
            for (int x = 0; x < liveCount; x++) {
                int id = live[x];
                float[] v = rows[id];
                float s = 0;
                for (int i = 0; i < dim; i++) s += q[i] * v[i];
                if (n == k && !(s > bs[k - 1] || (s == bs[k - 1] && id < bi[k - 1]))) continue;
                int p = n == k ? k - 1 : n++;
                while (p > 0 && (s > bs[p - 1] || (s == bs[p - 1] && id < bi[p - 1]))) {
                    bs[p] = bs[p - 1];
                    bi[p] = bi[p - 1];
                    p--;
                }
                bs[p] = s;
                bi[p] = id;
            }
            long[] t = new long[n];
            for (int i = 0; i < n; i++) t[i] = bi[i];
            return t;
        }

        void checkpoint(
            Arm arm,
            int g,
            int[] live,
            int liveCount,
            int deletes,
            int added,
            long[] seal,
            long[] merge,
            long[] persist,
            long sealNs,
            long mergeNs,
            long persistNs,
            long[] rowsAndBytes
        ) throws Exception {
            int[] liveNow = Arrays.copyOf(live, liveCount);
            long[][] truth = scanPool
                .submit(() ->
                    IntStream.range(0, nq)
                        .parallel()
                        .mapToObj(q -> exact(qs[q], liveNow, liveCount))
                        .toArray(long[][]::new)
                )
                .get();
            double sum = 0,
                min = 1;
            int below = 0,
                bad = 0;
            long[] w0 = work();
            for (int q = 0; q < nq; q++) {
                long[] h = arm.search(qs[q], k, ef);
                bad += badAnswers(h, Math.min(k, liveCount));
                long[] t = truth[q];
                long hit = Arrays.stream(h)
                    .filter(id -> Arrays.stream(t).anyMatch(x -> x == id))
                    .count();
                double rec = t.length == 0 ? 1 : hit / (double) t.length;
                sum += rec;
                min = Math.min(min, rec);
                if (rec < 0.9) below++;
            }
            long[] w1 = work();
            int[] pick = liveNow.clone();
            SplittableRandom r = new SplittableRandom(Bench.mix(seed + 7) + g);
            int sample = Math.min(selfSample, liveCount);
            for (int i = 0; i < sample; i++) MergeGenerations.swap(pick, i, i + r.nextInt(liveCount - i));
            int selfMiss = 0;
            for (int i = 0; i < sample; i++) {
                int id = pick[i];
                long[] h = arm.search(rows[id], k, ef);
                bad += badAnswers(h, Math.min(k, liveCount));
                if (Arrays.stream(h).noneMatch(x -> x == id)) selfMiss++;
            }
            StringBuilder more = new StringBuilder();
            for (int e : efMore) {
                double es = 0,
                    emin = 1;
                int ebelow = 0;
                for (int q = 0; q < nq; q++) {
                    long[] h = arm.search(qs[q], k, e);
                    bad += badAnswers(h, Math.min(k, liveCount));
                    long[] t = truth[q];
                    long hit = Arrays.stream(h)
                        .filter(id -> Arrays.stream(t).anyMatch(x -> x == id))
                        .count();
                    double rec = t.length == 0 ? 1 : hit / (double) t.length;
                    es += rec;
                    emin = Math.min(emin, rec);
                    if (rec < 0.9) ebelow++;
                }
                more.append(Bench.f(" recallEf%d=%.5f recallMinEf%d=%.2f below09Ef%d=%d", e, es / nq, e, emin, e, ebelow));
            }
            int[] pick2 = liveNow.clone();
            SplittableRandom r2 = new SplittableRandom(Bench.mix(seed + 11) + g);
            int selfQ = Math.min(selfQueries, liveCount);
            if (selfQ < liveCount) for (int i = 0; i < selfQ; i++) MergeGenerations.swap(pick2, i, i + r2.nextInt(liveCount - i));
            int lost = 0,
                ties = 0;
            // #283: the in-degree of the rows of a tiervec arm by the generation that added them, and what each lost row is
            int[][] deg = arm instanceof TierArm t ? t.degrees() : null;
            int[][] selfHist = deg == null ? null : new int[g + 1][HIST];
            List<String> lostRows = new ArrayList<>();
            for (int i = 0; i < selfQ; i++) {
                int id = pick2[i];
                float[] v = rows[id];
                if (deg != null) selfHist[origin(id)][Math.min(HIST - 1, deg[0][id])]++;
                long[] h = arm.search(v, k, ef);
                bad += badAnswers(h, Math.min(k, liveCount));
                if (Arrays.stream(h).anyMatch(x -> x == id)) continue;
                float own = dot(v, v);
                boolean tie = h.length >= Math.min(k, liveCount);
                for (long x : h) if (x < 0 || x >= rows.length || dot(v, rows[(int) x]) < own) tie = false;
                if (tie) ties++;
                else {
                    lost++;
                    if (deg != null) {
                        long[] h20 = arm.search(v, k, 20);
                        long[] h100 = arm.search(v, k, 100);
                        lostRows.add(
                            Bench.f(
                                "SELFLOST g=%d id=%d from=%d indeg=%d level=%d ef20=%d ef100=%d",
                                g,
                                id,
                                origin(id),
                                deg[0][id],
                                deg[1][id],
                                Arrays.stream(h20).anyMatch(x -> x == id) ? 1 : 0,
                                Arrays.stream(h100).anyMatch(x -> x == id) ? 1 : 0
                            )
                        );
                    }
                }
            }
            if (deg != null) {
                int[][] hist = new int[g + 1][HIST];
                for (int x = 0; x < liveCount; x++) {
                    int id = liveNow[x];
                    if (deg[0][id] < 0) throw new IllegalStateException("generation " + g + ": the live row " + id + " is not in the segment");
                    hist[origin(id)][Math.min(HIST - 1, deg[0][id])]++;
                }
                for (int f = 0; f <= g; f++) {
                    out.line(Bench.f("INDEG g=%d from=%d ", g, f) + histText(hist[f]));
                    out.line(Bench.f("SELFHIST g=%d from=%d ", g, f) + histText(selfHist[f]));
                }
                for (String line : lostRows) out.line(line);
            }
            more.append(Bench.f(" selfQueries=%d selfLost=%d selfTies=%d", selfQ, lost, ties));
            long[] shape = arm.shape();
            if (bad > 0) fail("generation " + g + ": " + bad + " bad answers (a deleted or unknown id, a repeated id, or fewer than k ids)");
            StringBuilder b = new StringBuilder(Bench.f("GEN g=%d deleted=%d added=%d live=%d", g, deletes, added, liveCount));
            if (g > 0) {
                b.append(
                    Bench.f(
                        " sealFull=%d sealSubEq=%.0f sealCodes=%d sealSeconds=%.3f sealBytes=%d",
                        seal[0],
                        seal[1] / (double) dim,
                        seal[2],
                        sealNs / 1e9,
                        sealBytes
                    )
                );
                b.append(
                    Bench.f(
                        " mergeFull=%d mergeSubEq=%.0f mergeCodes=%d mergeSeconds=%.3f persistFull=%d persistSeconds=%.3f",
                        merge[0],
                        merge[1] / (double) dim,
                        merge[2],
                        mergeNs / 1e9,
                        persist[0],
                        persistNs / 1e9
                    )
                );
                b.append(
                    Bench.f(
                        " rowsWritten=%d rowsBuilt=%d rowsRelinked=%d outBytes=%d ioWriteBytes=%d ioWchar=%d",
                        rowsAndBytes[0],
                        rowsAndBytes[1],
                        rowsAndBytes[2],
                        rowsAndBytes[3],
                        rowsAndBytes[4],
                        rowsAndBytes[5]
                    )
                );
            }
            b.append(
                Bench.f(
                    " graphLive=%d deletedLeft=%d missing=%d unreached=%d recall=%.5f recallMin=%.2f below09=%d selfSample=%d selfMiss=%d searchFullPerQuery=%.1f bad=%d",
                    shape[0],
                    shape[1],
                    liveCount - shape[0],
                    shape[2],
                    sum / nq,
                    min,
                    below,
                    sample,
                    selfMiss,
                    (w1[0] - w0[0]) / (double) nq,
                    bad
                )
            );
            out.line(b.append(more).toString());
        }

        /** in-degrees 0 to HIST - 2 one by one, the last bucket all above */
        static final int HIST = 66;

        /** the generation that added a row: 0 for the base build */
        int origin(int id) {
            return id < base ? 0 : 1 + (id - base) / add;
        }

        /** rows=, mean= (of the in-degrees, the last bucket counted at its lower bound) and hist= (the counts per in-degree, comma separated) */
        static String histText(int[] h) {
            long n = 0,
                sum = 0;
            for (int d = 0; d < h.length; d++) {
                n += h[d];
                sum += (long) d * h[d];
            }
            StringBuilder b = new StringBuilder(Bench.f("rows=%d mean=%.3f hist=", n, n == 0 ? 0.0 : sum / (double) n));
            for (int d = 0; d < h.length; d++) b.append(d == 0 ? "" : ",").append(h[d]);
            return b.toString();
        }

        /** a deleted or unknown id, a repeated id, or fewer ids than expected */
        int badAnswers(long[] h, int expected) {
            int bad = h.length < expected ? 1 : 0;
            for (int i = 0; i < h.length; i++) {
                if (h[i] < 0 || h[i] >= alive.length || !alive[(int) h[i]]) bad++;
                for (int j = 0; j < i; j++) if (h[j] == h[i]) bad++;
            }
            return bad;
        }
    }
}
