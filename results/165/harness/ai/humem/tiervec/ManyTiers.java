package ai.humem.tiervec;

import java.io.IOException;
import java.lang.foreign.Arena;
import java.lang.foreign.FunctionDescriptor;
import java.lang.foreign.Linker;
import java.lang.foreign.MemorySegment;
import java.lang.foreign.ValueLayout;
import java.lang.invoke.MethodHandle;
import java.lang.management.ManagementFactory;
import java.nio.channels.FileChannel;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.StandardCopyOption;
import java.nio.file.StandardOpenOption;
import java.nio.ByteBuffer;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.Comparator;
import java.util.HashSet;
import java.util.Iterator;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Random;
import java.util.SplittableRandom;
import java.util.TreeMap;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executor;
import java.util.concurrent.Executors;
import java.util.concurrent.Future;
import java.util.concurrent.LinkedBlockingQueue;
import java.util.concurrent.ScheduledExecutorService;
import java.util.concurrent.ScheduledThreadPoolExecutor;
import java.util.concurrent.ThreadFactory;
import java.util.concurrent.ThreadPoolExecutor;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicInteger;
import java.util.concurrent.atomic.AtomicLong;
import java.util.function.LongPredicate;
import java.util.stream.Stream;

/**
 * tiervec#165, many small collections: what one tier costs, the same rows in one shared tier behind an allowed-id filter, and how fast a
 * closed tier comes back. Public API of the library only. Every mode writes one JSON file and exits non-zero when a check fails.
 *
 * <pre>
 *   build        SHAPE per|shared DATADIR THREADS OUT       build, checkpoint, reopen and compare, exact truth
 *   foot         SHAPE per|shared open|tail|empty|standalone DATADIR OUT   heap, resident bytes, threads, files, permits
 *   search       SHAPE per|shared DATADIR WARM_S TIMED_S OUT              single-thread latency and recall
 *   reopen-build ROWS TIERS DATADIR THREADS OUT
 *   reopen       ROWS TIERS WARMUPS DATADIR SCRATCHDIR OUT  checkpoint, close, open and first search, cold and warm file cache
 * </pre>
 */
public final class ManyTiers {
    static final int DIM = 384, K = 10, TOPICS = 256, PER_COLLECTION = 8, LATENT = 32, ID_BITS = 20;
    static final long SEED = 165L;
    static final double NOISE = 0.7;
    static final int WARM_QUERIES = 2000, TIMED_QUERIES = 2000, VERIFY_QUERIES = 200, REOPEN_WARM_SET = 20, MAX_PASSES = 50;
    static final int HOST_THREADS = 4;

    static final float[][] CENTERS = new float[TOPICS][];
    static final float[][][] BASIS = new float[TOPICS][LATENT][];

    static {
        SplittableRandom r = new SplittableRandom(mix(-1, 0, 0));
        for (int t = 0; t < TOPICS; t++) {
            CENTERS[t] = unit(r);
            for (int j = 0; j < LATENT; j++) BASIS[t][j] = unit(r);
        }
    }

    // ---------------------------------------------------------------- data

    static long mix(long a, long b, long c) {
        long z = SEED * 0x9E3779B97F4A7C15L + a;
        z = (z ^ (z >>> 30)) * 0xBF58476D1CE4E5B9L + b;
        z = (z ^ (z >>> 27)) * 0x94D049BB133111EBL + c;
        return z ^ (z >>> 31);
    }

    static float[] unit(SplittableRandom r) {
        float[] v = new float[DIM];
        for (int d = 0; d < DIM; d++) v[d] = (float) r.nextGaussian();
        normalize(v);
        return v;
    }

    static void normalize(float[] v) {
        double s = 0;
        for (float x : v) s += (double) x * x;
        float inv = (float) (1.0 / Math.sqrt(s));
        for (int d = 0; d < v.length; d++) v[d] *= inv;
    }

    static float[] point(int topic, SplittableRandom r) {
        float[] v = CENTERS[topic].clone();
        double s = NOISE / Math.sqrt(LATENT);
        for (int j = 0; j < LATENT; j++) {
            float z = (float) (r.nextGaussian() * s);
            float[] b = BASIS[topic][j];
            for (int d = 0; d < DIM; d++) v[d] += z * b[d];
        }
        normalize(v);
        return v;
    }

    static int topicOf(int c, int slot) {
        return (int) Math.floorMod(mix(c, slot, -2), (long) TOPICS);
    }

    static float[] row(int c, int i) {
        SplittableRandom r = new SplittableRandom(mix(c, i, 1));
        return point(topicOf(c, r.nextInt(PER_COLLECTION)), r);
    }

    /** a new point from the topic of a random row of collection c */
    static float[] queryFor(int c, int rows, SplittableRandom r) {
        int i = r.nextInt(Math.max(1, rows));
        int slot = new SplittableRandom(mix(c, i, 1)).nextInt(PER_COLLECTION);
        return point(topicOf(c, slot), r);
    }

    record Query(int c, float[] v) {}

    static Query query(int qi, int[] rows) {
        SplittableRandom r = new SplittableRandom(mix(-3, qi, 0));
        int c = r.nextInt(rows.length);
        return new Query(c, queryFor(c, rows[c], r));
    }

    static long id(int c, int i) {
        return ((long) c << ID_BITS) | i;
    }

    /** nNrR: N collections of R rows. skew: 800 x 20, 150 x 200, 45 x 2000, 5 x 20000, in a seeded order. skewsmoke: 8 x 20, 1 x 200, 1 x 2000. */
    static int[] shape(String name) {
        if (name.startsWith("skew")) {
            int[][] mix = name.equals("skew") ? new int[][] {{800, 20}, {150, 200}, {45, 2000}, {5, 20000}}
                    : new int[][] {{8, 20}, {1, 200}, {1, 2000}};
            List<Integer> l = new ArrayList<>();
            for (int[] m : mix) for (int i = 0; i < m[0]; i++) l.add(m[1]);
            java.util.Collections.shuffle(l, new Random(SEED));
            return l.stream().mapToInt(Integer::intValue).toArray();
        }
        int at = name.indexOf('r');
        int[] rows = new int[Integer.parseInt(name.substring(1, at))];
        Arrays.fill(rows, Integer.parseInt(name.substring(at + 1)));
        return rows;
    }

    // ---------------------------------------------------------------- the host

    static final class Env implements HostEnv, AutoCloseable {
        final ThreadPoolExecutor pool;
        final ScheduledExecutorService timer;
        final boolean timers;
        final Map<BuildKind, AtomicLong> permits = new java.util.EnumMap<>(BuildKind.class);
        final AtomicInteger held = new AtomicInteger(), maxHeld = new AtomicInteger();

        Env(int threads, boolean timers) {
            ThreadFactory f = r -> {
                Thread t = new Thread(r, "host");
                t.setDaemon(true);
                return t;
            };
            pool = new ThreadPoolExecutor(threads, threads, 0, TimeUnit.SECONDS, new LinkedBlockingQueue<>(), f);
            pool.prestartAllCoreThreads();
            ScheduledThreadPoolExecutor s = new ScheduledThreadPoolExecutor(1, f);
            s.prestartAllCoreThreads();
            s.setRemoveOnCancelPolicy(true);
            timer = s;
            this.timers = timers;
            for (BuildKind k : BuildKind.values()) permits.put(k, new AtomicLong());
        }

        @Override
        public Executor executor() {
            return pool;
        }

        @Override
        public Permit acquireBuild(BuildKind kind, long estimatedPeakBytes) {
            permits.get(kind).incrementAndGet();
            maxHeld.accumulateAndGet(held.incrementAndGet(), Math::max);
            return () -> held.decrementAndGet();
        }

        @Override
        public boolean schedule(Runnable task, long delayNanos) {
            if (!timers) return false;
            timer.schedule(task, delayNanos, TimeUnit.NANOSECONDS);
            return true;
        }

        Map<String, Object> permitCounts() {
            Map<String, Object> m = new LinkedHashMap<>();
            permits.forEach((k, v) -> m.put(k.name(), v.get()));
            m.put("maxHeld", maxHeld.get());
            return m;
        }

        @Override
        public void close() {
            timer.shutdownNow();
            pool.shutdownNow();
        }
    }

    static TieredIndex.Config config(int buildThreads) {
        return TieredIndex.Config.defaults().withBuildThreads(buildThreads);
    }

    static void check(boolean ok, String what) {
        if (!ok) throw new IllegalStateException("CHECK FAILED: " + what);
    }

    // ---------------------------------------------------------------- filling

    static Iterable<TieredIndex.IdVector> records(int cFrom, int cTo, int[] rows) {
        return () -> new Iterator<>() {
            int c = cFrom, i = 0;

            @Override
            public boolean hasNext() {
                while (c < cTo && i >= rows[c]) {
                    c++;
                    i = 0;
                }
                return c < cTo;
            }

            @Override
            public TieredIndex.IdVector next() {
                if (!hasNext()) throw new java.util.NoSuchElementException();
                TieredIndex.IdVector r = new TieredIndex.IdVector(id(c, i), row(c, i));
                i++;
                return r;
            }
        };
    }

    /** the settled state of a tier: one segment (a graph from smallLimit rows on, flat below) and an empty tail */
    static void fill(TieredIndex t, int cFrom, int cTo, int[] rows) {
        long total = 0;
        for (int c = cFrom; c < cTo; c++) total += rows[c];
        if (total >= t.config().smallLimit()) {
            t.rebuildFrom(records(cFrom, cTo, rows));
        } else {
            addAll(t, cFrom, cTo, rows);
            t.sealNow();
        }
        check(t.awaitIdle(600_000), "tier did not become idle");
        check(t.size() == total, "size " + t.size() + " != " + total);
        check(t.pendingTail() == 0, "tail not empty: " + t.pendingTail());
        check(t.segmentCount() == 1, "segments " + t.segmentCount() + " != 1");
    }

    static void addAll(TieredIndex t, int cFrom, int cTo, int[] rows) {
        List<TieredIndex.IdVector> adds = new ArrayList<>();
        records(cFrom, cTo, rows).forEach(adds::add);
        t.apply(new TieredIndex.Batch(adds, List.of()));
    }

    static Path tierDir(Path layoutDir, int c) {
        return layoutDir.resolve(String.format("t%05d", c));
    }

    static TieredIndex[] openAll(Path layoutDir, int n, Env env) throws IOException {
        TieredIndex[] t = new TieredIndex[n];
        for (int c = 0; c < n; c++) t[c] = TieredIndex.open(tierDir(layoutDir, c), config(1), env);
        for (TieredIndex x : t) check(x.awaitIdle(600_000), "opened tier did not become idle");
        return t;
    }

    static LongPredicate sized(int c, int rows) {
        return new SizedIdFilter() {
            @Override
            public boolean test(long x) {
                return (x >>> ID_BITS) == c;
            }

            @Override
            public long allowedCount() {
                return rows;
            }
        };
    }

    static LongPredicate plain(int c) {
        return x -> (x >>> ID_BITS) == c;
    }

    static long[] ids(Hit[] h) {
        long[] a = new long[h.length];
        for (int i = 0; i < h.length; i++) a[i] = h[i].id();
        return a;
    }

    // ---------------------------------------------------------------- truth

    static double dot(float[] a, float[] b) {
        double s = 0;
        for (int d = 0; d < DIM; d++) s += (double) a[d] * b[d];
        return s;
    }

    /** the score of the K-th best row of its collection, per timed query */
    static double[] truth(int[] rows, int threads) throws Exception {
        Map<Integer, List<Integer>> byC = new TreeMap<>();
        Query[] q = new Query[TIMED_QUERIES];
        for (int j = 0; j < TIMED_QUERIES; j++) {
            q[j] = query(WARM_QUERIES + j, rows);
            byC.computeIfAbsent(q[j].c(), x -> new ArrayList<>()).add(j);
        }
        double[] kth = new double[TIMED_QUERIES];
        ExecutorService ex = Executors.newFixedThreadPool(threads);
        List<Future<?>> fs = new ArrayList<>();
        for (Map.Entry<Integer, List<Integer>> e : byC.entrySet()) {
            fs.add(ex.submit(() -> {
                int c = e.getKey(), n = rows[c];
                float[][] data = new float[n][];
                for (int i = 0; i < n; i++) data[i] = row(c, i);
                double[] s = new double[n];
                for (int j : e.getValue()) {
                    for (int i = 0; i < n; i++) s[i] = dot(q[j].v(), data[i]);
                    Arrays.sort(s);
                    kth[j] = s[n - Math.min(K, n)];
                }
            }));
        }
        for (Future<?> f : fs) f.get();
        ex.shutdown();
        return kth;
    }

    // ---------------------------------------------------------------- build

    static void build(String shapeName, String layout, Path data, int threads, Map<String, Object> out) throws Exception {
        int[] rows = shape(shapeName);
        int n = rows.length;
        Path dir = data.resolve(layout);
        Files.createDirectories(dir);
        long total = Arrays.stream(rows).asLongStream().sum();
        long t0 = System.nanoTime();
        Env env = new Env(threads, true);
        boolean per = layout.equals("per");
        TieredIndex[] tiers = new TieredIndex[per ? n : 1];
        if (per) {
            ExecutorService ex = Executors.newFixedThreadPool(threads);
            List<Future<?>> fs = new ArrayList<>();
            for (int c = 0; c < n; c++) {
                int k = c;
                fs.add(ex.submit(() -> {
                    TieredIndex t = new TieredIndex(DIM, Metric.COSINE, config(1), env);
                    fill(t, k, k + 1, rows);
                    tiers[k] = t;
                }));
            }
            for (Future<?> f : fs) f.get();
            ex.shutdown();
        } else {
            tiers[0] = new TieredIndex(DIM, Metric.COSINE, config(threads), env);
            fill(tiers[0], 0, n, rows);
        }
        long t1 = System.nanoTime();
        long[][] before = verifyResults(tiers, rows, per);
        long t2 = System.nanoTime();
        for (int c = 0; c < tiers.length; c++) tiers[c].checkpoint(tierDir(dir, c));
        long t3 = System.nanoTime();
        for (TieredIndex t : tiers) t.close();
        Arrays.fill(tiers, null);
        TieredIndex[] again = openAll(dir, per ? n : 1, env);
        long[][] after = verifyResults(again, rows, per);
        for (int j = 0; j < before.length; j++) check(Arrays.equals(before[j], after[j]), "reopened index answers query " + j + " differently");
        long size = 0;
        for (TieredIndex t : again) {
            size += t.size();
            t.close();
        }
        check(size == total, "reopened size " + size + " != " + total);
        double[] kth = truth(rows, threads);
        ByteBuffer b = ByteBuffer.allocate(8 * kth.length);
        for (double d : kth) b.putDouble(d);
        Path truthFile = data.resolve("truth.bin");
        if (Files.exists(truthFile)) check(Arrays.equals(Files.readAllBytes(truthFile), b.array()), "the truth differs between the two builds");
        else Files.write(truthFile, b.array());
        out.put("collections", n);
        out.put("rows", total);
        out.put("buildSeconds", (t1 - t0) / 1e9);
        out.put("checkpointSeconds", (t3 - t2) / 1e9);
        out.put("verifiedQueries", before.length);
        out.put("permits", env.permitCounts());
        files(dir, out);
        env.close();
    }

    static long[][] verifyResults(TieredIndex[] tiers, int[] rows, boolean per) {
        long[][] r = new long[VERIFY_QUERIES][];
        for (int j = 0; j < VERIFY_QUERIES; j++) {
            Query q = query(WARM_QUERIES + j, rows);
            TieredIndex t = tiers[per ? q.c() : 0];
            r[j] = ids(t.search(q.v(), K, per ? null : sized(q.c(), rows[q.c()])));
            check(r[j].length == Math.min(K, rows[q.c()]), "hit count " + r[j].length);
            for (long x : r[j]) check((x >>> ID_BITS) == q.c(), "a hit of another collection");
        }
        return r;
    }

    static List<Path> regularFiles(Path dir) throws IOException {
        try (Stream<Path> s = Files.walk(dir)) {
            return s.filter(Files::isRegularFile).sorted().toList();
        }
    }

    static void files(Path dir, Map<String, Object> out) throws IOException {
        long count = 0, bytes = 0;
        for (Path p : regularFiles(dir)) {
            count++;
            bytes += Files.size(p);
        }
        out.put("files", count);
        out.put("fileBytes", bytes);
    }

    static void deleteTree(Path dir) throws IOException {
        if (!Files.exists(dir)) return;
        try (Stream<Path> s = Files.walk(dir)) {
            for (Path p : s.sorted(Comparator.reverseOrder()).toList()) Files.delete(p);
        }
    }

    // ---------------------------------------------------------------- footprint

    static long procStatus(String key) throws IOException {
        for (String l : Files.readAllLines(Path.of("/proc/self/status"))) {
            if (l.startsWith(key + ":")) return Long.parseLong(l.substring(key.length() + 1).trim().split("\\s+")[0]);
        }
        return -1;
    }

    static Map<String, Long> memory() throws Exception {
        for (int i = 0; i < 4; i++) {
            System.gc();
            Thread.sleep(250);
        }
        Map<String, Long> m = new LinkedHashMap<>();
        m.put("heapBytes", ManagementFactory.getMemoryMXBean().getHeapMemoryUsage().getUsed());
        m.put("rssBytes", procStatus("VmRSS") * 1024);
        m.put("javaThreads", (long) ManagementFactory.getThreadMXBean().getThreadCount());
        m.put("osThreads", procStatus("Threads"));
        return m;
    }

    /** loads the classes of every path that a footprint run takes, so that the baseline holds them */
    static void loadClasses(Env env, Path tmp) throws Exception {
        for (int n : new int[] {30, 1200}) {
            int[] rows = {n};
            TieredIndex t = new TieredIndex(DIM, Metric.COSINE, config(1), env);
            fill(t, 0, 1, rows);
            t.search(row(0, 1), K, null);
            t.search(row(0, 1), K, sized(0, n));
            Path d = tmp.resolve("load" + n);
            t.checkpoint(d);
            t.close();
            TieredIndex o = TieredIndex.open(d, config(1), env);
            o.search(row(0, 2), K, plain(0));
            o.close();
            deleteTree(d);
        }
        TieredIndex s = new TieredIndex(DIM, Metric.COSINE, config(1));
        s.add(id(0, 0), row(0, 0));
        s.search(row(0, 0), K, null);
        s.close();
        s = null;
    }

    static void foot(String shapeName, String layout, String state, Path data, Map<String, Object> out) throws Exception {
        int[] rows = shape(shapeName);
        boolean per = layout.equals("per");
        check(per || state.equals("open"), "the shared layout has the state open only");
        int n = per ? rows.length : 1;
        Env env = new Env(HOST_THREADS, !state.equals("tail"));
        Path tmp = Files.createTempDirectory(data, "foot");
        loadClasses(env, tmp);
        deleteTree(tmp);
        Map<String, Long> base = memory();
        TieredIndex[] t = new TieredIndex[n];
        long total = state.equals("empty") ? 0 : Arrays.stream(rows).asLongStream().sum();
        switch (state) {
            case "open" -> t = openAll(data.resolve(layout), n, env);
            case "tail", "standalone", "empty" -> {
                for (int c = 0; c < n; c++) {
                    t[c] = state.equals("standalone") ? new TieredIndex(DIM, Metric.COSINE, config(1))
                            : new TieredIndex(DIM, Metric.COSINE, config(1), env);
                    if (!state.equals("empty")) addAll(t[c], c, c + 1, rows);
                }
                for (TieredIndex x : t) check(x.awaitIdle(600_000), "tier did not become idle");
            }
            default -> throw new IllegalArgumentException(state);
        }
        Map<String, Long> held = memory();
        if (total > 0) {
            SplittableRandom r = new SplittableRandom(mix(-5, 0, 0));
            for (int c = 0; c < rows.length; c++) {
                Hit[] h = t[per ? c : 0].search(queryFor(c, rows[c], r), K, per ? null : sized(c, rows[c]));
                check(h.length == Math.min(K, rows[c]), "hit count " + h.length);
            }
        }
        Map<String, Long> searched = memory();
        long size = 0, bytesHeld = 0, segments = 0, pending = 0;
        for (TieredIndex x : t) {
            size += x.size();
            bytesHeld += x.bytesHeld();
            segments += x.segmentCount();
            pending += x.pendingTail();
        }
        check(size == total, "size " + size + " != " + total);
        out.put("state", state);
        out.put("collections", rows.length);
        out.put("tiers", n);
        out.put("rows", total);
        out.put("baseline", base);
        out.put("held", held);
        out.put("afterSearch", searched);
        out.put("bytesHeldReported", bytesHeld);
        out.put("segments", segments);
        out.put("pendingTail", pending);
        out.put("permits", env.permitCounts());
        if (state.equals("open")) files(data.resolve(layout), out);
        for (TieredIndex x : t) x.close();
        env.close();
    }

    // ---------------------------------------------------------------- timing helpers

    static int[] cpus() {
        String s = System.getenv().getOrDefault("TVQ_CPUS", "6,7");
        return Arrays.stream(s.split(",")).mapToInt(Integer::parseInt).toArray();
    }

    static long[] throttle() {
        long core = 0, pkg = -1;
        try {
            for (int c : cpus()) {
                Path d = Path.of("/sys/devices/system/cpu/cpu" + c + "/thermal_throttle");
                core += Long.parseLong(Files.readString(d.resolve("core_throttle_total_time_ms")).trim());
                pkg = Long.parseLong(Files.readString(d.resolve("package_throttle_total_time_ms")).trim());
            }
        } catch (IOException | NumberFormatException e) {
            return new long[] {-1, -1};
        }
        return new long[] {core, pkg};
    }

    static final class Region {
        final double start = System.currentTimeMillis() / 1000.0;
        final long[] thr = throttle();
        final long ns = System.nanoTime();

        void end(Map<String, Object> out) {
            long[] now = throttle();
            Map<String, Object> m = new LinkedHashMap<>();
            m.put("start", start);
            m.put("end", System.currentTimeMillis() / 1000.0);
            m.put("seconds", (System.nanoTime() - ns) / 1e9);
            m.put("coreThrottleMs", thr[0] < 0 || now[0] < 0 ? -1 : now[0] - thr[0]);
            m.put("packageThrottleMs", thr[1] < 0 || now[1] < 0 ? -1 : now[1] - thr[1]);
            out.put("timed", m);
        }
    }

    /** microseconds */
    static Map<String, Object> dist(long[] ns, int n) {
        long[] a = Arrays.copyOf(ns, n);
        Arrays.sort(a);
        double sum = 0;
        for (long x : a) sum += x;
        Map<String, Object> m = new LinkedHashMap<>();
        m.put("count", n);
        m.put("p50us", a[(n - 1) / 2] / 1e3);
        m.put("p90us", a[(int) ((n - 1) * 0.90)] / 1e3);
        m.put("p99us", a[(int) ((n - 1) * 0.99)] / 1e3);
        m.put("maxus", a[n - 1] / 1e3);
        m.put("meanus", sum / n / 1e3);
        return m;
    }

    // ---------------------------------------------------------------- search

    static volatile long sink;

    static void search(String shapeName, String layout, Path data, double warmS, double timedS, Map<String, Object> out) throws Exception {
        int[] rows = shape(shapeName);
        boolean per = layout.equals("per");
        Env env = new Env(HOST_THREADS, true);
        TieredIndex[] t = openAll(data.resolve(layout), per ? rows.length : 1, env);
        ByteBuffer b = ByteBuffer.wrap(Files.readAllBytes(data.resolve("truth.bin")));
        double[] kth = new double[TIMED_QUERIES];
        for (int j = 0; j < kth.length; j++) kth[j] = b.getDouble();
        Query[] warm = new Query[WARM_QUERIES], timed = new Query[TIMED_QUERIES];
        for (int j = 0; j < WARM_QUERIES; j++) warm[j] = query(j, rows);
        for (int j = 0; j < TIMED_QUERIES; j++) timed[j] = query(WARM_QUERIES + j, rows);
        int ef = config(1).graph().efSearch(), small = config(1).smallLimit();
        boolean anyTiny = Arrays.stream(rows).anyMatch(r -> r <= ef);
        String[] modes = per ? new String[] {"own"} : anyTiny ? new String[] {"sized", "plain"} : new String[] {"sized"};
        LongPredicate[][] filters = new LongPredicate[2][rows.length];
        for (int c = 0; c < rows.length; c++) {
            filters[0][c] = sized(c, rows[c]);
            filters[1][c] = plain(c);
        }
        Map<String, Object> results = new LinkedHashMap<>();
        Region region = null;
        Map<String, Object> regions = new LinkedHashMap<>();
        for (String mode : modes) {
            LongPredicate[] f = per ? null : filters[mode.equals("sized") ? 0 : 1];
            long w0 = System.nanoTime();
            int done = 0;
            while (done < 20_000 && (done < 500 || System.nanoTime() - w0 < warmS * 1e9)) {
                Query q = warm[done++ % WARM_QUERIES];
                sink += t[per ? q.c() : 0].search(q.v(), K, per ? null : f[q.c()], TieredIndex.Freshness.FRESH).hits().length;
            }
            long[] ns = new long[MAX_PASSES * TIMED_QUERIES];
            TieredIndex.SearchResult[] first = new TieredIndex.SearchResult[TIMED_QUERIES];
            int n = 0, passes = 0;
            region = new Region();
            long start = System.nanoTime();
            do {
                for (int j = 0; j < TIMED_QUERIES; j++) {
                    Query q = timed[j];
                    TieredIndex tier = t[per ? q.c() : 0];
                    LongPredicate allow = per ? null : f[q.c()];
                    long a = System.nanoTime();
                    TieredIndex.SearchResult r = tier.search(q.v(), K, allow, TieredIndex.Freshness.FRESH);
                    ns[n++] = System.nanoTime() - a;
                    if (passes == 0) first[j] = r;
                    else sink += r.hits().length;
                }
                passes++;
            } while (passes < MAX_PASSES && System.nanoTime() - start < timedS * 1e9);
            Map<String, Object> rt = new LinkedHashMap<>();
            region.end(rt);
            regions.put(mode, rt.get("timed"));
            // checks and recall, from the first timed pass
            Map<Integer, double[]> cls = new TreeMap<>(); // rows -> {queries, recall sum, min recall, exact answers}
            double recall = 0, min = 1;
            long exact = 0;
            for (int j = 0; j < TIMED_QUERIES; j++) {
                Query q = timed[j];
                int c = q.c(), want = Math.min(K, rows[c]);
                Hit[] h = first[j].hits();
                check(h.length == want, mode + " query " + j + ": " + h.length + " hits, want " + want);
                HashSet<Long> seen = new HashSet<>();
                int good = 0;
                for (Hit x : h) {
                    check((x.id() >>> ID_BITS) == c, mode + " query " + j + ": a hit of another collection");
                    check(seen.add(x.id()), mode + " query " + j + ": an id twice");
                    if (dot(q.v(), row(c, (int) (x.id() & ((1 << ID_BITS) - 1)))) >= kth[j] - 1e-6) good++;
                }
                double rec = (double) good / want;
                boolean mustBeExact = per ? rows[c] < small : mode.equals("sized") && rows[c] <= ef;
                check(!mustBeExact || rec == 1.0, mode + " query " + j + ": recall " + rec + " where the scan is exact (" + rows[c] + " rows)");
                recall += rec;
                min = Math.min(min, rec);
                if (first[j].exact()) exact++;
                double[] a = cls.computeIfAbsent(rows[c], x -> new double[] {0, 0, 1, 0});
                a[0]++;
                a[1] += rec;
                a[2] = Math.min(a[2], rec);
                if (first[j].exact()) a[3]++;
            }
            Map<String, Object> m = dist(ns, n);
            m.put("passes", passes);
            m.put("warmupQueries", done);
            m.put("recall", recall / TIMED_QUERIES);
            m.put("minRecall", min);
            m.put("exactShare", (double) exact / TIMED_QUERIES);
            Map<String, Object> byClass = new LinkedHashMap<>();
            for (Map.Entry<Integer, double[]> e : cls.entrySet()) {
                long[] part = new long[n];
                int k = 0;
                for (int i = 0; i < n; i++) if (rows[timed[i % TIMED_QUERIES].c()] == e.getKey()) part[k++] = ns[i];
                Map<String, Object> d = dist(part, k);
                d.put("recall", e.getValue()[1] / e.getValue()[0]);
                d.put("minRecall", e.getValue()[2]);
                d.put("exactShare", e.getValue()[3] / e.getValue()[0]);
                byClass.put(Integer.toString(e.getKey()), d);
            }
            m.put("byRows", byClass);
            results.put(mode, m);
        }
        out.put("collections", rows.length);
        out.put("modes", results);
        out.put("regions", regions);
        for (TieredIndex x : t) x.close();
        env.close();
    }

    // ---------------------------------------------------------------- reopen

    static final Linker LINKER = Linker.nativeLinker();

    static MethodHandle libc(String name, FunctionDescriptor fd, Linker.Option... o) {
        return LINKER.downcallHandle(LINKER.defaultLookup().find(name).orElseThrow(), fd, o);
    }

    static final class Cache {
        static final MethodHandle OPEN = libc("open", FunctionDescriptor.of(ValueLayout.JAVA_INT, ValueLayout.ADDRESS, ValueLayout.JAVA_INT,
                ValueLayout.JAVA_INT), Linker.Option.firstVariadicArg(2));
        static final MethodHandle CLOSE = libc("close", FunctionDescriptor.of(ValueLayout.JAVA_INT, ValueLayout.JAVA_INT));
        static final MethodHandle FSYNC = libc("fsync", FunctionDescriptor.of(ValueLayout.JAVA_INT, ValueLayout.JAVA_INT));
        static final MethodHandle FADVISE = libc("posix_fadvise", FunctionDescriptor.of(ValueLayout.JAVA_INT, ValueLayout.JAVA_INT,
                ValueLayout.JAVA_LONG, ValueLayout.JAVA_LONG, ValueLayout.JAVA_INT));
        static final MethodHandle MINCORE = libc("mincore", FunctionDescriptor.of(ValueLayout.JAVA_INT, ValueLayout.ADDRESS,
                ValueLayout.JAVA_LONG, ValueLayout.ADDRESS));

        /** asks the kernel to drop the page cache of one file (POSIX_FADV_DONTNEED) */
        static void drop(Path p) throws Throwable {
            try (Arena a = Arena.ofConfined()) {
                int fd = (int) OPEN.invoke(a.allocateFrom(p.toString()), 0, 0);
                check(fd >= 0, "open " + p);
                try {
                    check((int) FSYNC.invoke(fd) == 0, "fsync " + p);
                    check((int) FADVISE.invoke(fd, 0L, 0L, 4) == 0, "posix_fadvise " + p);
                } finally {
                    int ignored = (int) CLOSE.invoke(fd);
                }
            }
        }

        /** resident pages of a file; mapping it does not read it */
        static long resident(Path p) throws Throwable {
            try (FileChannel ch = FileChannel.open(p, StandardOpenOption.READ); Arena a = Arena.ofConfined()) {
                long size = ch.size();
                if (size == 0) return 0;
                MemorySegment m = ch.map(FileChannel.MapMode.READ_ONLY, 0, size, a);
                long pages = (size + 4095) / 4096;
                MemorySegment vec = a.allocate(pages);
                check((int) MINCORE.invoke(m, size, vec) == 0, "mincore " + p);
                long n = 0;
                for (long i = 0; i < pages; i++) n += vec.get(ValueLayout.JAVA_BYTE, i) & 1;
                return n;
            }
        }
    }

    static float[] reopenQuery(int c, int rows, int k) {
        return queryFor(c, rows, new SplittableRandom(mix(-4, c, k)));
    }

    static void reopenBuild(int r, int m, Path data, int threads, Map<String, Object> out) throws Exception {
        int[] rows = new int[m + REOPEN_WARM_SET];
        Arrays.fill(rows, r);
        Files.createDirectories(data);
        Env env = new Env(threads, true);
        String[] expected = new String[rows.length];
        ExecutorService ex = Executors.newFixedThreadPool(threads);
        List<Future<?>> fs = new ArrayList<>();
        for (int c = 0; c < rows.length; c++) {
            int k = c;
            fs.add(ex.submit(() -> {
                TieredIndex t = new TieredIndex(DIM, Metric.COSINE, config(1), env);
                fill(t, k, k + 1, rows);
                expected[k] = Arrays.toString(ids(t.search(reopenQuery(k, r, 0), K, null)));
                t.checkpoint(tierDir(data, k));
                t.close();
                return null;
            }));
        }
        for (Future<?> f : fs) f.get();
        ex.shutdown();
        env.close();
        files(data, out);
        Files.write(data.resolve("expected.txt"), Arrays.asList(expected));
        out.put("rows", r);
        out.put("tiers", rows.length);
    }

    static void reopen(int r, int m, int warmups, Path data, Path scratch, Map<String, Object> out) throws Throwable {
        List<String> expected = Files.readAllLines(data.resolve("expected.txt"));
        check(expected.size() == m + REOPEN_WARM_SET, "expected.txt has " + expected.size() + " lines");
        Env env = new Env(HOST_THREADS, true);
        TieredIndex.Config cfg = config(1);
        Files.createDirectories(scratch);
        for (int i = 0; i < warmups; i++) {
            int c = m + i % REOPEN_WARM_SET;
            Path s = scratch.resolve("w");
            deleteTree(s);
            for (Path p : regularFiles(tierDir(data, c))) {
                Cache.drop(p);
                sink += Cache.resident(p);
            }
            TieredIndex t = TieredIndex.open(tierDir(data, c), cfg, env);
            sink += t.search(reopenQuery(c, r, 0), K, null).length;
            sink += t.search(reopenQuery(c, r, 1), K, null).length;
            t.checkpoint(s);
            t.add(id(c, r), reopenQuery(c, r, 2));
            t.checkpoint(s);
            t.checkpoint(s);
            t.close();
            deleteTree(s);
        }
        String[] names = {"coldOpen", "coldFirstSearch", "coldOpenAndFirstSearch", "secondSearch", "checkpointNewDirectory",
                "checkpointAfterOneAdd", "checkpointUnchanged", "closeAfterCheckpoint", "warmOpen", "warmFirstSearch",
                "warmOpenAndFirstSearch", "closeWithoutCheckpoint"};
        long[][] ns = new long[names.length][m];
        long notCold = 0, residentBefore = 0, filesTotal = 0;
        Region region = new Region();
        for (int c = 0; c < m; c++) {
            Path d = tierDir(data, c), s = scratch.resolve("s" + c);
            deleteTree(s);
            float[] q0 = reopenQuery(c, r, 0), q1 = reopenQuery(c, r, 1), add = reopenQuery(c, r, 2);
            List<Path> fl = regularFiles(d);
            filesTotal += fl.size();
            long res = 0;
            for (Path p : fl) Cache.drop(p);
            for (Path p : fl) res += Cache.resident(p);
            residentBefore += res;
            if (res > 0) notCold++;
            long a0 = System.nanoTime();
            TieredIndex t = TieredIndex.open(d, cfg, env);
            long a1 = System.nanoTime();
            Hit[] h = t.search(q0, K, null);
            long a2 = System.nanoTime();
            Hit[] h1 = t.search(q1, K, null);
            long a3 = System.nanoTime();
            t.checkpoint(s);
            long a4 = System.nanoTime();
            t.add(id(c, r), add);
            long a5 = System.nanoTime();
            t.checkpoint(s);
            long a6 = System.nanoTime();
            t.checkpoint(s);
            long a7 = System.nanoTime();
            t.close();
            long a8 = System.nanoTime();
            check(Arrays.toString(ids(h)).equals(expected.get(c)), "cold open of tier " + c + " answers differently");
            check(h1.length == Math.min(K, r), "hit count");
            long w0 = System.nanoTime();
            TieredIndex w = TieredIndex.open(d, cfg, env);
            long w1 = System.nanoTime();
            Hit[] wh = w.search(q0, K, null);
            long w2 = System.nanoTime();
            w.close();
            long w3 = System.nanoTime();
            check(Arrays.toString(ids(wh)).equals(expected.get(c)), "warm open of tier " + c + " answers differently");
            check(w.size() == r, "size after reopen");
            long[] v = {a1 - a0, a2 - a1, a2 - a0, a3 - a2, a4 - a3, a6 - a5, a7 - a6, a8 - a7, w1 - w0, w2 - w1, w2 - w0, w3 - w2};
            for (int k = 0; k < v.length; k++) ns[k][c] = v[k];
            if (c == 0) {
                Map<String, Object> f = new LinkedHashMap<>();
                files(d, f);
                out.put("oneTier", f);
            }
            deleteTree(s);
        }
        region.end(out);
        Map<String, Object> times = new LinkedHashMap<>();
        for (int k = 0; k < names.length; k++) times.put(names[k], dist(ns[k], m));
        out.put("rows", r);
        out.put("tiers", m);
        out.put("warmups", warmups);
        out.put("tiersNotCold", notCold);
        out.put("residentPagesBeforeColdOpens", residentBefore);
        out.put("filesRead", filesTotal);
        out.put("times", times);
        env.close();
        check(notCold == 0, notCold + " tiers still had resident pages before the cold open");
    }

    // ---------------------------------------------------------------- main

    static String json(Object o) {
        if (o instanceof Map<?, ?> m) {
            StringBuilder b = new StringBuilder("{");
            for (Map.Entry<?, ?> e : m.entrySet()) {
                if (b.length() > 1) b.append(',');
                b.append(json(String.valueOf(e.getKey()))).append(':').append(json(e.getValue()));
            }
            return b.append('}').toString();
        }
        if (o instanceof String s) return "\"" + s.replace("\\", "\\\\").replace("\"", "\\\"") + "\"";
        return String.valueOf(o);
    }

    public static void main(String[] a) throws Throwable {
        Map<String, Object> out = new LinkedHashMap<>();
        out.put("mode", a[0]);
        out.put("args", String.join(" ", a));
        out.put("jdk", Runtime.version().toString());
        out.put("vmFlags", String.join(" ", ManagementFactory.getRuntimeMXBean().getInputArguments()));
        out.put("cpusAllowed", Files.readAllLines(Path.of("/proc/self/status")).stream().filter(l -> l.startsWith("Cpus_allowed_list"))
                .map(l -> l.substring(l.indexOf(':') + 1).trim()).findFirst().orElse("?"));
        Path file = Path.of(a[a.length - 1]);
        switch (a[0]) {
            case "build" -> build(a[1], a[2], Path.of(a[3]), Integer.parseInt(a[4]), out);
            case "foot" -> foot(a[1], a[2], a[3], Path.of(a[4]), out);
            case "search" -> search(a[1], a[2], Path.of(a[3]), Double.parseDouble(a[4]), Double.parseDouble(a[5]), out);
            case "reopen-build" -> reopenBuild(Integer.parseInt(a[1]), Integer.parseInt(a[2]), Path.of(a[3]), Integer.parseInt(a[4]), out);
            case "reopen" -> reopen(Integer.parseInt(a[1]), Integer.parseInt(a[2]), Integer.parseInt(a[3]), Path.of(a[4]), Path.of(a[5]), out);
            default -> throw new IllegalArgumentException(a[0]);
        }
        out.put("ok", true);
        Path tmp = file.resolveSibling(file.getFileName() + ".tmp");
        Files.writeString(tmp, json(out) + "\n");
        Files.move(tmp, file, StandardCopyOption.ATOMIC_MOVE, StandardCopyOption.REPLACE_EXISTING);
        System.out.println("END ok " + a[0]);
        System.exit(0);
    }
}
