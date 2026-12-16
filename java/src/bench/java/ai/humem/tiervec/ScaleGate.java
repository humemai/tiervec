package ai.humem.tiervec;

import java.io.BufferedReader;
import java.io.IOException;
import java.io.InputStreamReader;
import java.io.Reader;
import java.lang.management.ManagementFactory;
import java.lang.reflect.Method;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.nio.channels.FileChannel;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.StandardCopyOption;
import java.nio.file.StandardOpenOption;
import java.security.MessageDigest;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.HexFormat;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Properties;
import java.util.SplittableRandom;
import java.util.TreeMap;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.LinkedBlockingQueue;
import java.util.concurrent.ScheduledExecutorService;
import java.util.concurrent.ThreadFactory;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicReference;
import java.util.concurrent.locks.LockSupport;
import java.util.function.BooleanSupplier;
import java.util.function.IntFunction;
import java.util.function.LongPredicate;
import java.util.stream.Stream;

/**
 * The release gates of issue #321 (docs/BENCHMARKS.md, "The release gates"): one program that loads a vector set from files that stay outside
 * the heap and the page cache ({@link InputVectors}) into a hosted {@link TieredIndex} and measures ingest, memory, recall,
 * filtered search, latency, behaviour under writes, restart, and survival of SIGKILLs, each against the pass values of a gates file
 * ({@value #POSTED}). Maven does not compile it: it is compiled with the library sources, like {@link Bench}.
 *
 * <p>Commands: {@code gen} writes a generated set; {@code gate} runs the gates on the library's defaults, with only the memory budget and the
 * thread count given as a host gives them (every other setting is refused); {@code study} is the same with {@code --set key=value} overrides
 * of the configuration, and its result says {@code mode=study}. The commands {@code run}, {@code reopen}, {@code writer}, and {@code verify}
 * are the fresh JVMs that {@code gate} and {@code study} start, with the JVM flags of the starting JVM.
 *
 * <p>The result is {@code result.txt} (tagged lines of {@code key=value} pairs, with every setting in effect) and {@code gates.tsv} (one row
 * per check and run) in {@code --dir}. Exit code 0: every gate passed in every run; 1: a check failed or was not measured; 2: a wrong option.
 */
public final class ScaleGate {

    private ScaleGate() {}

    static final String POSTED = "results/321/gates.properties";
    static final List<String> GATES = List.of("ingest", "memory", "recall", "filtered", "latency", "writes", "restart", "crash");
    /** the keys that every gates file holds; beside them {@code memory.heldGB.<dim>}, the estimate of the held bytes at {@code memory.heldRows} rows */
    static final List<String> GATE_KEYS = List.of(
        "runs",
        "k",
        "queries",
        "recall.min",
        "filtered.shares",
        "filtered.recallMin",
        "filtered.p99MaxMs",
        "latency.passes",
        "latency.p50MaxMs",
        "latency.p99MaxMs",
        "churn.replaceShare",
        "churn.deleteShare",
        "writes.seconds",
        "writes.idleSeconds",
        "writes.addsPerSecond",
        "writes.deletesPerSecond",
        "writes.searchesPerSecond",
        "writes.p99MaxRatio",
        "writes.addMaxMs",
        "writes.minPaceShare",
        "ingest.maxHours",
        "ingest.abortHours",
        "memory.peakAnonMaxGiB",
        "memory.heldRows",
        "memory.heldMaxFactor",
        "memory.maxInputCachedShare",
        "restart.maxSeconds",
        "restart.maxResidentShare",
        "crash.minKills",
        "crash.minPerPhase",
        "crash.maxAttempts",
        "crash.batchRows",
        "crash.changeRows",
        "crash.phaseWaitSeconds"
    );
    private static final String HELD = "memory.heldGB.";
    private static final long SEED = 42,
        FILTER_SEED = SEED ^ 0x7A11E5L;
    /** ids per exact search of the check of the whole index */
    private static final int SCAN = 1 << 16;
    private static final String[] PHASES = { "seal", "merge", "checkpoint" };

    static Map<String, String> defaults() {
        Map<String, String> d = new LinkedHashMap<>();
        d.put("data", ""); // the parts of the rows, see InputVectors: files, part@rowsToSkip, separated by commas
        d.put("queries", ""); // the query vectors (InputVectors): the first are measured, the next warm up; empty: those of a prepared set
        d.put("truth", ""); // published answers of the first --n rows (big-ann-benchmarks: queries x k uint32 ids best first, then float32 scores; k=100, 5,000 queries at 768, 89,812 at 1,536); empty: computed here only
        d.put("n", "0"); // rows to load; the new vectors of the churn and the writes are the rows after them while they last, then the replaced and deleted rows under new ids
        d.put("metric", ""); // dot (default), cosine, or l2; a single prepared set says its own
        d.put("dir", ""); // an empty or new directory for the results and the index
        d.put("memory-budget-gb", "0"); // HostEnv.memoryBudgetBytes in GiB; required by gate
        d.put("threads", "0"); // threads of the host's executor and buildThreads; 0 is the library's default
        d.put("gates", ""); // a gates file; empty is the posted one under --repo
        d.put("repo", ".");
        d.put("host-label", "");
        d.put("out", ""); // gen: the .fbin file of the rows
        d.put("rows", "0"); // gen
        d.put("dim", "0"); // gen
        d.put("query-rows", "100"); // gen: rows of the --queries file
        d.put("truth-rows", "0"); // gen: with --truth, the exact answers of the queries over this many rows
        d.put("mode", "gate"); // the children: gate or study
        d.put("run-dir", ""); // the children
        d.put("attempt", "0"); // writer
        d.put("only-run", "0"); // gate, study: 0 runs every run of the gates file; N runs the Nth alone (a claim per run), see docs/BENCHMARKS.md
        d.put("in-flight", "false"); // verify: a checkpoint had begun and not returned when the writer was killed
        return d;
    }

    public static void main(String[] args) {
        int code;
        String command = args.length == 0 ? "" : args[0];
        try {
            Map<String, String> o = defaults();
            Map<String, String> sets = new LinkedHashMap<>();
            for (int i = 1; i < args.length; i += 2) {
                if (
                    i + 1 >= args.length || !args[i].startsWith("--") || !(args[i].equals("--set") || o.containsKey(args[i].substring(2)))
                ) throw new IllegalArgumentException(
                    "bad option " + args[i] + " (options are --key value pairs: " + o.keySet() + ", and --set key=value in study)"
                );
                if (args[i].equals("--set")) {
                    int eq = args[i + 1].indexOf('=');
                    if (eq < 1) throw new IllegalArgumentException("--set takes key=value, not " + args[i + 1]);
                    sets.put(args[i + 1].substring(0, eq), args[i + 1].substring(eq + 1));
                } else {
                    o.put(args[i].substring(2), args[i + 1]);
                }
            }
            code = switch (command) {
                case "gen" -> gen(o);
                case "gate", "study" -> {
                    o.put("mode", command);
                    yield new Driver(new Setup(o, sets), Arrays.copyOfRange(args, 1, args.length)).drive();
                }
                case "run" -> new Setup(o, sets).run();
                case "reopen" -> new Setup(o, sets).reopen();
                case "writer" -> new Setup(o, sets).writer();
                case "verify" -> new Setup(o, sets).verify();
                default -> throw new IllegalArgumentException("the first argument is gen, gate, or study, not '" + command + "'");
            };
        } catch (IllegalArgumentException e) {
            System.err.println(e.getMessage());
            code = 2;
        } catch (Throwable e) {
            say("FAIL " + e);
            e.printStackTrace(System.out);
            for (Throwable c = e; c != null && command.equals("run"); c = c.getCause()) if (c instanceof OutOfMemoryError) {
                gate("memory", "outOfMemory", 1, "<=", 0);
                break;
            }
            code = 3;
        }
        System.out.flush();
        System.exit(code);
    }

    /** a line that the starting JVM can read as soon as this returns: a kill takes what is still in the buffer of the stream */
    /** the last phase that a PHASE line named, for the MEM lines of {@link Mem} */
    static volatile String phase = "start";

    static synchronized void say(String line) {
        if (line.startsWith("PHASE ")) phase = line.substring(6);
        System.out.println(line);
        System.out.flush();
    }

    static String f(String fmt, Object... a) {
        return Bench.f(fmt, a);
    }

    static String num(double v) {
        return Double.isNaN(v) ? "NaN" : v == Math.rint(v) && Math.abs(v) < 1e15 ? Long.toString((long) v) : f("%.6f", v);
    }

    static String pairs(Map<String, ?> m) {
        StringBuilder sb = new StringBuilder();
        for (Map.Entry<String, ?> e : m.entrySet())
            sb.append(sb.length() == 0 ? "" : " ")
                .append(e.getKey())
                .append('=')
                .append(e.getValue());
        return sb.toString();
    }

    /** one check of one gate: it passes when the value is at most ({@code <=}) or at least ({@code >=}) the bar; NaN never passes */
    static void gate(String gate, String check, double value, String op, double bar) {
        boolean ok = op.equals("<=") ? value <= bar : value >= bar;
        say("GATE gate=" + gate + " check=" + check + " value=" + num(value) + " op=" + op + " bar=" + num(bar) + " status=" + (ok ? "PASS" : "FAIL"));
    }

    static void notMeasured(String gate, String check) {
        say("GATE gate=" + gate + " check=" + check + " value=NaN op=none bar=NaN status=NOT_MEASURED");
    }

    // ------------------------------------------------------------------------------------------------ generated data

    /** a clustered Gaussian set in the fbin layout ({@link Bench.Gen}), its queries, and with --truth their exact answers by the dot product */
    static int gen(Map<String, String> o) throws Exception {
        int rows = Integer.parseInt(o.get("rows")),
            dim = Integer.parseInt(o.get("dim")),
            nq = Integer.parseInt(o.get("query-rows"));
        if (o.get("out").isEmpty() || o.get("queries").isEmpty() || rows < 1 || dim < 1 || nq < 1) throw new IllegalArgumentException(
            "gen needs --out, --queries, --rows, and --dim"
        );
        Bench.Gen g = new Bench.Gen(dim, SEED, 100, 0.4f);
        fbin(Path.of(o.get("out")), rows, dim, g::vec);
        fbin(Path.of(o.get("queries")), nq, dim, i -> g.vec(Bench.QUERY_BASE + i));
        if (!o.get("truth").isEmpty()) {
            int n = Integer.parseInt(o.get("truth-rows")),
                k = 10;
            if (n < k || n > rows) throw new IllegalArgumentException("--truth-rows is " + k + " to --rows");
            InputVectors base = InputVectors.open(o.get("out"));
            InputVectors qs = InputVectors.open(o.get("queries"));
            float[][] q = new float[nq][];
            for (int i = 0; i < nq; i++) q[i] = qs.get(i, new float[dim]);
            long[][] t = Bench.exact(base::get, Metric.DOT, dim, null, n, q, k, new double[0], FILTER_SEED, Runtime.getRuntime().availableProcessors())[0];
            ByteBuffer b = ByteBuffer.allocate(8 + nq * k * 8).order(ByteOrder.LITTLE_ENDIAN);
            b.putInt(nq).putInt(k);
            for (long[] row : t) for (long id : row) b.putInt((int) id);
            for (int i = 0; i < nq; i++) for (long id : t[i]) b.putFloat(Bench.dot(q[i], base.get((int) id, new float[dim]), dim));
            Files.write(Path.of(o.get("truth")), b.array());
        }
        say(f("GEN rows=%d dim=%d queries=%d", rows, dim, nq));
        return 0;
    }

    private static void fbin(Path file, int rows, int dim, IntFunction<float[]> row) throws IOException {
        if (file.getParent() != null) Files.createDirectories(file.getParent());
        ByteBuffer b = ByteBuffer.allocateDirect(Math.max(1 << 22, dim * 4 + 8)).order(ByteOrder.LITTLE_ENDIAN);
        try (FileChannel ch = FileChannel.open(file, StandardOpenOption.CREATE, StandardOpenOption.TRUNCATE_EXISTING, StandardOpenOption.WRITE)) {
            b.putInt(rows).putInt(dim);
            for (int i = 0; i < rows; i++) {
                if (b.remaining() < dim * 4) {
                    b.flip();
                    while (b.hasRemaining()) ch.write(b);
                    b.clear();
                }
                for (float x : row.apply(i)) b.putFloat(x);
            }
            b.flip();
            while (b.hasRemaining()) ch.write(b);
        }
    }

    // ------------------------------------------------------------------------------------------------ the host, memory, and the state

    /** the host of the tier: a fixed pool of threads, a timer, a memory budget, and every build permitted except while it holds builds back */
    static final class Host implements HostEnv {

        final long budget;
        final int threads;
        /** true while the answers before and after a restart are taken: a seal or a merge between two of them would change them */
        volatile boolean hold;
        private final ExecutorService pool;
        private final ScheduledExecutorService timer;

        Host(long budget, int threads) {
            this.budget = budget;
            this.threads = threads;
            ThreadFactory daemons = task -> {
                Thread t = new Thread(task, "gate-host");
                t.setDaemon(true);
                return t;
            };
            pool = Executors.newFixedThreadPool(threads, daemons);
            timer = Executors.newSingleThreadScheduledExecutor(daemons);
        }

        @Override
        public java.util.concurrent.Executor executor() {
            return pool;
        }

        @Override
        public Permit acquireBuild(BuildKind kind, long estimatedPeakBytes) {
            return hold ? null : () -> {};
        }

        @Override
        public long memoryBudgetBytes() {
            return budget;
        }

        @Override
        public boolean schedule(Runnable task, long delayNanos) {
            timer.schedule(task, delayNanos, TimeUnit.NANOSECONDS);
            return true;
        }
    }

    static List<Path> filesIn(Path dir) throws IOException {
        try (Stream<Path> list = Files.list(dir)) {
            return list.filter(Files::isRegularFile).toList();
        }
    }

    /** asks the kernel to drop the cached pages of whole files: sync first (a dirty page stays), then GNU dd with nocache and no block */
    static void evict(List<Path> files) {
        for (Path file : files) {
            Bench.sh("sync", file.toString());
            Bench.sh("dd", "if=" + file, "iflag=nocache", "count=0", "status=none");
        }
    }

    /** {bytes of the files, bytes of them in the page cache as fincore (util-linux) says, or -1 when it cannot say} */
    static long[] residency(List<Path> files) throws IOException {
        long bytes = 0,
            resident = 0;
        for (Path file : files) {
            bytes += Files.size(file);
            String res = Bench.sh("fincore", "--bytes", "--noheadings", "--output", "RES", file.toString());
            if (res == null || resident < 0) resident = -1;
            else resident += Long.parseLong(res.trim());
        }
        return new long[] { bytes, resident };
    }

    static String share(long[] residency) {
        return residency[0] == 0 || residency[1] < 0 ? "unknown" : f("%.4f", (double) residency[1] / residency[0]);
    }

    /** the bytes that this process has had fetched from storage (/proc/self/io), or -1 */
    static long storageBytesRead() {
        for (String l : Bench.readLines("/proc/self/io")) if (l.startsWith("read_bytes:")) return Long.parseLong(l.substring(11).trim());
        return -1;
    }

    /** the major page faults of this process (/proc/self/stat), or -1 */
    static long majorFaults() {
        String stat = Bench.firstLine("/proc/self/stat");
        int name = stat.lastIndexOf(')');
        return name < 0 ? -1 : Long.parseLong(stat.substring(name + 2).split(" ")[9]);
    }

    /** the memory limit of the control group of this process (cgroup v2), "max" without one */
    static String cgroupMemoryMax() {
        for (String l : Bench.readLines("/proc/self/cgroup"))
            if (l.startsWith("0::")) return Bench.firstLine("/sys/fs/cgroup" + l.substring(3) + "/memory.max");
        return "unknown";
    }

    /** the peak of the anonymous resident memory and swap of this process, sampled every 100 ms; -1 where /proc does not say */
    static final class Mem {

        private volatile long peakKb = -1;

        Mem() {
            Thread t = new Thread(() -> {
                long lastLine = System.nanoTime();
                while (true) {
                    sample();
                    LockSupport.parkNanos(100_000_000L);
                    if (System.nanoTime() - lastLine >= 60_000_000_000L) {
                        lastLine = System.nanoTime();
                        say(line());
                    }
                }
            }, "gate-memory");
            t.setDaemon(true);
            t.start();
        }

        /**
         * where the anonymous memory is (issue #321, the peak of 48.95 GiB at a heap of 48 GiB): the resident anonymous bytes and the swap of the
         * process beside the heap that the JVM has used and committed, the non-heap pools, and the direct buffers; the difference between the
         * resident anonymous bytes and the committed heap is what the JVM holds outside its heap
         */
        static String line() {
            java.lang.management.MemoryMXBean mx = java.lang.management.ManagementFactory.getMemoryMXBean();
            long direct = 0;
            for (java.lang.management.BufferPoolMXBean b : java.lang.management.ManagementFactory.getPlatformMXBeans(
                java.lang.management.BufferPoolMXBean.class
            ))
                direct += b.getMemoryUsed();
            double gib = 1024.0 * 1024 * 1024;
            return f(
                "MEM phase=%s rssAnonGiB=%.2f swapGiB=%.2f heapUsedGiB=%.2f heapCommittedGiB=%.2f heapMaxGiB=%.2f nonHeapUsedGiB=%.2f directGiB=%.2f",
                phase,
                Bench.statusKb("RssAnon") / 1048576.0,
                Math.max(0, Bench.statusKb("VmSwap")) / 1048576.0,
                mx.getHeapMemoryUsage().getUsed() / gib,
                mx.getHeapMemoryUsage().getCommitted() / gib,
                mx.getHeapMemoryUsage().getMax() / gib,
                mx.getNonHeapMemoryUsage().getUsed() / gib,
                direct / gib
            );
        }

        private synchronized void sample() {
            long anon = Bench.statusKb("RssAnon");
            if (anon >= 0) peakKb = Math.max(peakKb, anon + Math.max(0, Bench.statusKb("VmSwap")));
        }

        void gate(String check, double maxGiB) {
            sample();
            if (peakKb < 0) notMeasured("memory", check);
            else ScaleGate.gate("memory", check, peakKb / 1048576.0, "<=", maxGiB);
        }
    }

    /** which row of the data file each id holds, -1 for an id that is not live: what the index must serve */
    static final class State {

        int[] row;
        int ids;

        State(int capacity) {
            row = new int[capacity];
            Arrays.fill(row, -1);
        }

        void put(int id, int r) {
            if (id >= row.length) {
                int old = row.length;
                row = Arrays.copyOf(row, Math.max(id + 1, old + old / 2));
                Arrays.fill(row, old, row.length, -1);
            }
            row[id] = r;
            if (id >= ids) ids = id + 1;
        }

        int rowOf(long id) {
            return id >= 0 && id < ids ? row[(int) id] : -1;
        }

        long[] liveIds() {
            return java.util.stream.IntStream.range(0, ids)
                .filter(i -> row[i] >= 0)
                .asLongStream()
                .toArray();
        }

        void save(Path file) throws IOException {
            ByteBuffer b = ByteBuffer.allocate(4 + 4 * ids).order(ByteOrder.LITTLE_ENDIAN);
            b.putInt(ids);
            for (int i = 0; i < ids; i++) b.putInt(row[i]);
            Path tmp = file.resolveSibling(file.getFileName() + ".tmp");
            Files.write(tmp, b.array());
            Files.move(tmp, file, StandardCopyOption.ATOMIC_MOVE);
        }

        static State load(Path file) throws IOException {
            ByteBuffer b = ByteBuffer.wrap(Files.readAllBytes(file)).order(ByteOrder.LITTLE_ENDIAN);
            int ids = b.getInt();
            State s = new State(Math.max(1, ids));
            for (int i = 0; i < ids; i++) s.row[i] = b.getInt();
            s.ids = ids;
            return s;
        }
    }

    // ------------------------------------------------------------------------------------------------ the options and the data, and the children

    static final class Setup {

        final Map<String, String> o, sets;
        final Map<String, String> gates = new TreeMap<>();
        final Path gatesFile;
        final RealData real;
        final InputVectors base;
        final float[][] qs, warm;
        final long[][] published;
        final Metric metric;
        final int n, dim, k, threads, replaced, deleted, writeAdds, writeDeletes;
        final long budget;
        final TieredIndex.Config config;

        Setup(Map<String, String> o, Map<String, String> sets) throws IOException {
            this.o = o;
            this.sets = sets;
            String mode = o.get("mode");
            if (!mode.equals("gate") && !mode.equals("study")) throw new IllegalArgumentException("--mode is gate or study");
            double gb = Double.parseDouble(o.get("memory-budget-gb"));
            if (mode.equals("gate")) {
                if (!sets.isEmpty()) throw new IllegalArgumentException(
                    "gate runs on the library's defaults and takes no --set " + sets.keySet() + " (study does)"
                );
                for (String p : System.getProperties().stringPropertyNames())
                    if (p.startsWith("ai.humem.")) throw new IllegalArgumentException(
                        "gate runs on the library's defaults and takes no -D" + p + " (study does)"
                    );
                if (!(gb > 0)) throw new IllegalArgumentException("gate needs --memory-budget-gb, the budget that the host gives the library");
            }
            budget = gb > 0 ? (long) (gb * (1L << 30)) : Long.MAX_VALUE;

            gatesFile = Path.of(o.get("gates").isEmpty() ? o.get("repo") + "/" + POSTED : o.get("gates"));
            Properties p = new Properties();
            try (Reader r = Files.newBufferedReader(gatesFile, StandardCharsets.UTF_8)) {
                p.load(r);
            }
            for (String key : p.stringPropertyNames()) gates.put(key, p.getProperty(key).trim());
            List<String> named = gates
                .keySet()
                .stream()
                .filter(key -> !key.startsWith(HELD))
                .toList();
            if (!new java.util.TreeSet<>(named).equals(new java.util.TreeSet<>(GATE_KEYS))) throw new IllegalArgumentException(
                gatesFile + " must hold the keys " + GATE_KEYS + " and " + HELD + "<dim>, and no other; it holds " + gates.keySet()
            );
            for (String key : gates.keySet()) if (!key.equals("filtered.shares")) g(key);
            shares();

            if (o.get("data").isEmpty()) throw new IllegalArgumentException("--data is required");
            Path data = Path.of(o.get("data"));
            n = Integer.parseInt(o.get("n"));
            k = (int) g("k");
            String m = o.get("metric");
            real = Files.isDirectory(data) ? RealData.open(data) : null;
            if (real != null && !m.isEmpty() && !m.equals(real.metric().name().toLowerCase(java.util.Locale.ROOT))) throw new IllegalArgumentException(
                "--metric " + m + " does not match the prepared set, which is " + real.metric()
            );
            metric =
                real != null
                    ? real.metric()
                    : switch (m) {
                          case "", "dot" -> Metric.DOT;
                          case "cosine" -> Metric.COSINE;
                          case "l2" -> Metric.L2;
                          default -> throw new IllegalArgumentException("--metric is dot, cosine, or l2");
                      };
            base = InputVectors.open(o.get("data"));
            // the first queries are measured; the ones after them warm up before a latency series and are never judged
            float[][] all;
            if (!o.get("queries").isEmpty()) {
                InputVectors q = InputVectors.open(o.get("queries"));
                if (q.dim != base.dim) throw new IllegalArgumentException("the queries have dimension " + q.dim + ", the data " + base.dim);
                all = new float[Math.min(2 * (int) g("queries"), q.rows)][];
                for (int i = 0; i < all.length; i++) all[i] = q.get(i, new float[q.dim]);
            } else if (real != null) {
                all = real.readQueries(Math.min(2 * (int) g("queries"), real.queries));
            } else {
                throw new IllegalArgumentException("--queries is required unless --data is one prepared set");
            }
            if (all.length < 2) throw new IllegalArgumentException("the run needs at least 2 queries: one to measure, one to warm up");
            int measured = Math.min((int) g("queries"), all.length / 2);
            qs = Arrays.copyOf(all, measured);
            warm = Arrays.copyOfRange(all, measured, all.length);
            if (metric == Metric.COSINE) {
                for (int i = 0; i < Math.min(1000, base.rows); i++) RealData.check(data, i, base.get(i, new float[base.dim]), true);
                for (int i = 0; i < all.length; i++) RealData.check(data, i, all[i], true);
            }
            published = o.get("truth").isEmpty() ? null : InputVectors.truth(Path.of(o.get("truth")), qs.length, k, n);
            dim = base.dim;
            replaced = (int) Math.round(n * g("churn.replaceShare"));
            deleted = (int) Math.round(n * g("churn.deleteShare"));
            writeAdds = (int) Math.round(g("writes.addsPerSecond") * g("writes.seconds"));
            writeDeletes = (int) Math.round(g("writes.deletesPerSecond") * g("writes.seconds"));
            long fresh = (long) replaced + writeAdds;
            if (n < k || n > base.rows) throw new IllegalArgumentException("--n " + n + " is " + k + " to the " + base.rows + " rows that " + data + " holds");
            // the new vectors of the churn and the writes are the rows after the loaded ones while they last, then the vectors of the replaced and
            // deleted rows under new ids (issue #321: the whole Caselaw set is the gate, so no row follows it)
            if (fresh > (long) (base.rows - n) + replaced + deleted) throw new IllegalArgumentException(
                "--n " +
                    n +
                    " needs " +
                    fresh +
                    " new vectors for the churn and the writes; " +
                    data +
                    " holds " +
                    (base.rows - n) +
                    " rows after it and the churn replaces and deletes " +
                    ((long) replaced + deleted)
            );
            if ((long) replaced + deleted + writeDeletes > n) throw new IllegalArgumentException(
                "--n " + n + " is below the " + ((long) replaced + deleted + writeDeletes) + " rows that the churn and the writes replace or delete"
            );

            int t = Integer.parseInt(o.get("threads"));
            Map<String, String> cfg = new LinkedHashMap<>(sets);
            if (t > 0) cfg.putIfAbsent("buildThreads", Integer.toString(t));
            config = TieredIndex.Config.fromMap(cfg);
            threads = t > 0 ? t : config.buildThreads();
        }

        /** the order in which the churn picks ids: a seeded permutation, the same in every JVM of a run */
        int[] order() {
            int[] order = new int[n];
            for (int i = 0; i < n; i++) order[i] = i;
            SplittableRandom r = new SplittableRandom(SEED);
            for (int i = n - 1; i > 0; i--) {
                int j = r.nextInt(i + 1),
                    x = order[i];
                order[i] = order[j];
                order[j] = x;
            }
            return order;
        }

        /** how many different new vectors there are: the rows after the loaded ones, then those of the replaced and the deleted rows */
        long freshPool() {
            return (long) (base.rows - n) + replaced + deleted;
        }

        /**
         * The row of the {@code j}-th new vector (j at least 0; at freshPool() it starts again): the rows after the loaded ones while they last,
         * then the row of the replaced or deleted id {@code order[j - rows after]}, whose old vector leaves the index in the churn, so that
         * a vector comes back under another id.
         */
        int freshRow(long j, int[] order) {
            long after = base.rows - n;
            j %= freshPool();
            return j < after ? (int) (n + j) : order[(int) (j - after)];
        }

        double g(String key) {
            try {
                return Double.parseDouble(gates.get(key));
            } catch (NumberFormatException e) {
                throw new IllegalArgumentException(gatesFile + ": " + key + "=" + gates.get(key) + " is not a number");
            }
        }

        double[] shares() {
            return Arrays.stream(gates.get("filtered.shares").split(","))
                .mapToDouble(s -> Double.parseDouble(s.trim()))
                .toArray();
        }

        Path dir() {
            return Path.of(o.get("run-dir"));
        }

        /** every setting that is in effect, as the index and its host report it */
        void settings(TieredIndex t, Host h) {
            say(
                "HOST memoryBudgetBytes=" +
                    (h.budget == Long.MAX_VALUE ? "none" : Long.toString(h.budget)) +
                    " threads=" +
                    h.threads +
                    " executor=fixed-pool timer=true buildPermits=always-but-during-the-restart-answers"
            );
            say("CONFIG " + pairs(t.config().toMap()));
            say(
                "EFFECTIVE filterScanBelow=" +
                    t.filterScanBelow() +
                    " walkFirst=" +
                    FilterPlan.walkFirst +
                    " tailLimit=" +
                    t.effectiveTailLimit() +
                    " segmentRowCap=" +
                    packageValue(t, "segmentRowCap") +
                    " sealRatePerSec=" +
                    t.sealRatePerSec() +
                    " maxHeapBytes=" +
                    Runtime.getRuntime().maxMemory() +
                    " cgroupMemoryMax=" +
                    cgroupMemoryMax() +
                    " jvmArgs=" +
                    ManagementFactory.getRuntimeMXBean().getInputArguments()
            );
        }

        /** the value of a package method that a version of the library may or may not have: "none" when it does not */
        private static String packageValue(TieredIndex t, String name) {
            try {
                Method method = TieredIndex.class.getDeclaredMethod(name);
                method.setAccessible(true);
                return String.valueOf(method.invoke(t));
            } catch (NoSuchMethodException e) {
                return "none";
            } catch (ReflectiveOperationException e) {
                return "unreadable";
            }
        }

        /** the exact answers over the live ids of the state: group 0 unfiltered, group g the ids of share g - 1 */
        long[][][] exact(State s, double[] shares) throws Exception {
            long[] ids = s.liveIds();
            return Bench.exact(
                (i, into) -> base.get(s.row[(int) ids[i]], into),
                metric,
                dim,
                ids,
                ids.length,
                qs,
                k,
                shares,
                FILTER_SEED,
                Runtime.getRuntime().availableProcessors()
            );
        }

        /** true when the score of a hit is the score of the vector that its id holds */
        boolean scored(float[] q, Hit h, int row, float[] buf) {
            float want = PacedWrites.score(metric, q, base.get(row, buf));
            return Math.abs(h.score() - want) <= 1e-4f * (1 + Math.abs(want));
        }

        /**
         * Recall of one answer by score: a hit counts when it scores no worse, within the tolerance of {@link #scored}, than the last of the exact
         * answers. The published answers swap near-tied neighbours between sizes (issue #345), and a vector that comes back under another id ties
         * with its old row, so a match by id would cost recall that no index can earn. Hits that are not live, not allowed, or scored with another
         * vector are counted by {@link #wrong}.
         */
        double recallByScore(float[] q, Hit[] got, long[] truth, State s, float[] buf) {
            if (truth.length == 0) return 1;
            int row = s.rowOf(truth[truth.length - 1]);
            if (row < 0) return Bench.recall(got, truth);
            float bar = PacedWrites.score(metric, q, base.get(row, buf));
            float floor = bar - 1e-4f * (1 + Math.abs(bar));
            int hits = 0;
            for (Hit h : got) if (h.score() >= floor) hits++;
            return Math.min(1.0, (double) hits / truth.length);
        }

        /** hits that are malformed, not live, not allowed, or scored with another vector */
        int wrong(float[] q, Hit[] hits, State s, LongPredicate allow, float[] buf) {
            int bad = Bench.malformed(hits, k) == null ? 0 : 1;
            for (Hit h : hits) {
                int row = s.rowOf(h.id());
                if (row < 0 || (allow != null && !allow.test(h.id())) || !scored(q, h, row, buf)) bad++;
            }
            return bad;
        }

        /**
         * One pass of the other queries to warm up, then {@code latency.passes} timed passes of the measured queries. Recall and the checks of
         * the answers come from the first timed pass; the checks run after it, so that they read no input between two timed searches.
         */
        Cell cell(String kind, TieredIndex t, State s, long[][] truth, LongPredicate allow) {
            for (float[] q : warm) t.search(q, k, allow);
            Hit[][] first = new Hit[qs.length][];
            long[] lat = new long[Math.max(1, (int) g("latency.passes")) * qs.length];
            long read = storageBytesRead(),
                faults = majorFaults(),
                rowsBefore = t.metrics().get("tiervec.fp32RowsRead");
            for (int i = 0; i < lat.length; i++) {
                long a = System.nanoTime();
                Hit[] h = t.search(qs[i % qs.length], k, allow);
                lat[i] = System.nanoTime() - a;
                if (i < qs.length) first[i] = h;
            }
            reads(kind, lat.length, read, faults, t.metrics().get("tiervec.fp32RowsRead") - rowsBefore);
            float[] buf = new float[dim];
            double recall = 0;
            int wrong = 0;
            for (int q = 0; q < qs.length; q++) {
                recall += recallByScore(qs[q], first[q], truth[q], s, buf);
                wrong += wrong(qs[q], first[q], s, allow, buf);
            }
            Arrays.sort(lat);
            return new Cell(recall / qs.length, wrong, lat);
        }

        /** what the searches of a series read from storage: 4 KiB pages and major page faults of this process, per search */
        private static void reads(String kind, int searches, long bytesBefore, long faultsBefore, long fp32Rows) {
            long bytes = storageBytesRead(),
                faults = majorFaults();
            say(
                "READS kind=" +
                    kind +
                    " searches=" +
                    searches +
                    " storagePagesPerSearch=" +
                    (bytes < 0 ? "unknown" : f("%.2f", (bytes - bytesBefore) / 4096.0 / searches)) +
                    " majorFaultsPerSearch=" +
                    (faults < 0 ? "unknown" : f("%.3f", (double) (faults - faultsBefore) / searches)) +
                    " fp32RowsPerSearch=" +
                    f("%.2f", (double) fp32Rows / searches)
            );
        }

        List<String> answers(TieredIndex t) {
            List<String> lines = new ArrayList<>();
            double[] shares = shares();
            for (int group = 0; group <= shares.length; group++) {
                LongPredicate allow = group == 0 ? null : Bench.allow(shares[group - 1], FILTER_SEED);
                for (int q = 0; q < qs.length; q++) {
                    StringBuilder sb = new StringBuilder().append(group).append(' ').append(q);
                    for (Hit h : t.search(qs[q], k, allow)) sb.append(' ').append(h.id()).append(':').append(Float.floatToIntBits(h.score()));
                    lines.add(sb.toString());
                }
            }
            return lines;
        }

        /** waits until no seal or merge is due, and gives up when the maintenance keeps failing or the time is over */
        private void idle(TieredIndex t, long timeoutMs, String when) {
            long start = System.nanoTime(),
                line = start;
            while (!t.awaitIdle(1000)) {
                healthy(t, when);
                long now = System.nanoTime();
                if (now - start > timeoutMs * 1_000_000L) throw new IllegalStateException(
                    "the tier was not idle " + when + " within " + timeoutMs / 1000 + " s"
                );
                if (now - line > 60_000_000_000L) {
                    line = now;
                    say("WAIT " + Bench.stats(t.stats()));
                }
            }
            healthy(t, when);
        }

        private static void healthy(TieredIndex t, String when) {
            if (t.health() != TieredIndex.Health.OK) throw new IllegalStateException(
                "the maintenance is " + t.health() + " " + when + ": " + t.lastError(),
                t.lastError()
            );
        }

        // ---- run: load, search, churn, writes, checkpoint

        int run() throws Exception {
            // the inputs leave the page cache before the run; they are read with direct I/O, so they should still be out of it at the end
            evict(base.files);
            say("INPUT files=" + base.files.size() + " rows=" + base.rows + " directIo=" + base.direct);
            Mem mem = new Mem();
            long abortMs = (long) (g("ingest.abortHours") * 3_600_000);
            State s = new State(n + writeAdds);
            for (int i = 0; i < n; i++) s.put(i, i);
            double[] shares = shares();
            say("PHASE truth");
            long t0 = System.nanoTime();
            long[][][] truth = exact(s, shares);
            say(f("TRUTH rows=%d queries=%d computeSeconds=%.1f", n, qs.length, (System.nanoTime() - t0) / 1e9));
            if (published != null) {
                double overlap = 0;
                for (int q = 0; q < qs.length; q++) overlap += Bench.Run.overlap(truth[0][q], published[q]);
                overlap /= qs.length;
                say(f("TRUTH-CHECK publishedVsExactScanOverlap=%.4f", overlap));
                if (overlap < 0.98) throw new IllegalStateException("the published answers do not belong to these rows or this metric");
                truth[0] = published;
            }
            Host host = new Host(budget, threads);
            TieredIndex t = new TieredIndex(dim, metric, config, host);
            // a checkpoint of the empty tier gives it its directory, as a host that persists would have done before the first write
            Path index = dir().resolve("index");
            t.checkpoint(index);
            settings(t, host);

            say("PHASE load");
            float[] buf = new float[dim];
            t0 = System.nanoTime();
            long line = t0;
            for (int i = 0; i < n; i++) {
                t.add(i, base.get(i, buf));
                if ((i & 1023) == 0) {
                    long now = System.nanoTime();
                    if (now - t0 > abortMs * 1_000_000L) throw new IllegalStateException("the load passed ingest.abortHours after " + (i + 1) + " adds");
                    healthy(t, "during the load");
                    if (now - line > 60_000_000_000L) {
                        line = now;
                        say(f("LOAD added=%d seconds=%.0f %s", i + 1, (now - t0) / 1e9, Bench.stats(t.stats())));
                    }
                }
            }
            double addS = (System.nanoTime() - t0) / 1e9;
            idle(t, Math.max(1, abortMs - (long) (addS * 1000)), "after the load");
            double settledS = (System.nanoTime() - t0) / 1e9;
            say(f("LOADED rows=%d addSeconds=%.1f settledSeconds=%.1f %s", n, addS, settledS, Bench.stats(t.stats())));
            gate("ingest", "settleHours", settledS / 3600, "<=", g("ingest.maxHours"));
            Map<String, Long> metrics = t.metrics();
            say(
                "LAYOUT segments=" +
                    metrics.get("tiervec.segments") +
                    " segmentsMapped=" +
                    metrics.get("tiervec.segmentsMapped") +
                    " segmentsSq8=" +
                    metrics.get("tiervec.segmentsSq8") +
                    " segmentRowLimit=" +
                    metrics.get("tiervec.segmentRowLimit") +
                    " tailLimit=" +
                    metrics.get("tiervec.tailLimit") +
                    " perSegment(rows/hidden/mapped/sq8)=" +
                    t
                        .segmentLayouts()
                        .stream()
                        .map(l -> l.rows() + "/" + l.hidden() + "/" + (l.mapped() ? 1 : 0) + "/" + (l.sq8() ? 1 : 0))
                        .collect(java.util.stream.Collectors.joining(","))
            );
            if (gates.containsKey(HELD + dim)) {
                double expected = (g(HELD + dim) * 1e9 * n) / g("memory.heldRows");
                say("HELD bytesHeld=" + t.bytesHeld() + " expectedBytes=" + num(expected));
                gate("memory", "bytesHeldOverExpected", t.bytesHeld() / expected, "<=", g("memory.heldMaxFactor"));
            } else {
                say("HELD bytesHeld=" + t.bytesHeld() + " expectedBytes=none-for-dim-" + dim);
                notMeasured("memory", "bytesHeldOverExpected");
            }

            say("PHASE search");
            // the segment files that a search could read: none while every vector is on the heap and no checkpoint has written one
            List<Path> segments = filesIn(index)
                .stream()
                .filter(file -> file.toString().endsWith(".tvs"))
                .toList();
            long[] cached = residency(segments);
            say("VECTORFILES files=" + segments.size() + " bytes=" + cached[0] + " residentBytes=" + cached[1] + " cachedShare=" + share(cached));
            Cell c = cell("idle", t, s, truth[0], null);
            say("RECALL ef=" + t.config().graph().efSearch() + " queries=" + qs.length + " warmUpQueries=" + warm.length);
            gate("recall", "afterLoad", c.recall, ">=", g("recall.min"));
            gate("recall", "afterLoadWrongHits", c.wrong, "<=", 0);
            say("LATENCY kind=idle searchThreads=1 samples=" + c.lat.length + " p999Ms=" + num(Bench.pct(c.lat, .999) / 1e6));
            gate("latency", "p50Ms", Bench.pct(c.lat, .5) / 1e6, "<=", g("latency.p50MaxMs"));
            gate("latency", "p99Ms", Bench.pct(c.lat, .99) / 1e6, "<=", g("latency.p99MaxMs"));
            for (int i = 0; i < shares.length; i++) {
                long helpedBefore = t.metrics().get("tiervec.scanJobsOnHelpers"),
                    togetherBefore = t.metrics().get("tiervec.searchesWithParallelScan");
                Cell fc = cell("filtered-" + shares[i], t, s, truth[1 + i], Bench.allow(shares[i], FILTER_SEED));
                // issue #321, option A: the exact scans of one search run on the host's executor and on the calling thread. A search is one caller
                // (searchThreads=1 of the idle series); the scans use up to hostThreads helpers beside it, so up to hostThreads + 1 threads
                say(
                    "FILTERED-THREADS share=" +
                        shares[i] +
                        " searchThreads=1 hostThreads=" +
                        threads +
                        " scanThreadsMax=" +
                        (threads + 1) +
                        " segments=" +
                        t.segmentCount() +
                        " searchesWithParallelScan=" +
                        (t.metrics().get("tiervec.searchesWithParallelScan") - togetherBefore) +
                        " scanJobsOnHelpers=" +
                        (t.metrics().get("tiervec.scanJobsOnHelpers") - helpedBefore)
                );
                int least = Integer.MAX_VALUE;
                for (long[] x : truth[1 + i]) least = Math.min(least, x.length);
                say("FILTERED share=" + shares[i] + " filter=predicate minTruthSize=" + least + " p50Ms=" + num(Bench.pct(fc.lat, .5) / 1e6));
                gate("filtered", "recall@" + shares[i], fc.recall, ">=", g("filtered.recallMin"));
                gate("filtered", "p99Ms@" + shares[i], Bench.pct(fc.lat, .99) / 1e6, "<=", g("filtered.p99MaxMs"));
                gate("filtered", "wrongHits@" + shares[i], fc.wrong, "<=", 0);
            }

            say("PHASE churn");
            int[] order = order();
            for (int i = 0; i < replaced; i++) {
                int row = freshRow(i, order);
                t.add(order[i], base.get(row, buf));
                s.put(order[i], row);
            }
            for (int i = replaced; i < replaced + deleted; i++) {
                if (!t.delete(order[i])) throw new IllegalStateException("delete of the live id " + order[i] + " said it was not there");
                s.row[order[i]] = -1;
            }
            idle(t, abortMs, "after the churn");
            say(f("CHURNED replaced=%d deleted=%d %s", replaced, deleted, Bench.stats(t.stats())));
            c = cell("afterChurn", t, s, exact(s, new double[0])[0], null);
            gate("recall", "afterChurn", c.recall, ">=", g("recall.min"));
            gate("recall", "afterChurnWrongHits", c.wrong, "<=", 0);

            long writesFromNs = writes(t, s, order);

            say("PHASE checkpoint");
            List<String> answers;
            for (int attempt = 1; ; attempt++) {
                idle(t, abortMs, "before the checkpoint");
                // the TASK lines of the writes phase, after its gates and outside the measured searches; the idle has waited for the tasks that outlived the streams
                if (attempt == 1) taskLines(t, writesFromNs, "writes", ScaleGate::say);
                host.hold = true;
                long builds = t.stats().seals() + t.stats().merges();
                answers = answers(t);
                long a = System.nanoTime();
                t.checkpoint(index);
                host.hold = false;
                say(f("CHECKPOINT seconds=%.2f live=%d %s", (System.nanoTime() - a) / 1e9, t.size(), Bench.stats(t.stats())));
                // the answers belong to the checkpoint only when no seal or merge ran between them
                if (t.stats().seals() + t.stats().merges() == builds) break;
                if (attempt == 5) throw new IllegalStateException("a seal or a merge ran between the answers and the checkpoint, 5 times");
            }
            Files.write(dir().resolve("answers.txt"), answers);
            s.save(dir().resolve("state.bin"));
            Throwable last = t.lastError();
            if (last != null) say("LAST-ERROR " + last);
            gate("writes", "failedSealsOrMerges", t.stats().failures() + (last == null ? 0 : 1), "<=", 0);
            gate("memory", "outOfMemory", last instanceof OutOfMemoryError ? 1 : 0, "<=", 0);
            mem.gate("peakAnonGiB", g("memory.peakAnonMaxGiB"));
            long[] input = residency(base.files);
            say("INPUT-CACHE bytes=" + input[0] + " residentBytes=" + input[1]);
            if (input[1] < 0) notMeasured("memory", "inputCachedShare");
            else gate("memory", "inputCachedShare", (double) input[1] / input[0], "<=", g("memory.maxInputCachedShare"));
            t.close();
            return 0;
        }

        /** paced searches of the idle index, then the same pace beside a thread that adds and a thread that deletes at their rates */
        private long writes(TieredIndex t, State s, int[] order) throws Exception {
            say("PHASE writes");
            double rate = g("writes.searchesPerSecond"),
                addRate = g("writes.addsPerSecond"),
                deleteRate = g("writes.deletesPerSecond");
            Paced quiet = searches(t, (int) Math.round(rate * g("writes.idleSeconds")), rate, () -> false);
            say("PACED phase=idle " + quiet.describe());
            AtomicReference<Throwable> error = new AtomicReference<>();
            long[] maxAddNs = { 0 },
                done = { 0, 0 };
            long t0 = System.nanoTime();
            Thread adder = new Thread(() -> {
                float[] buf = new float[dim];
                for (int i = 0; i < writeAdds; i++) {
                    PacedWrites.parkUntil(t0 + (long) ((i / addRate) * 1e9));
                    int row = freshRow((long) replaced + i, order);
                    base.get(row, buf);
                    long a = System.nanoTime();
                    t.add(n + i, buf);
                    maxAddNs[0] = Math.max(maxAddNs[0], System.nanoTime() - a);
                    s.put(n + i, row);
                }
                done[0] = System.nanoTime() - t0;
            }, "gate-adder");
            Thread deleter = new Thread(() -> {
                for (int i = 0; i < writeDeletes; i++) {
                    PacedWrites.parkUntil(t0 + (long) ((i / deleteRate) * 1e9));
                    int id = order[replaced + deleted + i];
                    if (!t.delete(id)) throw new IllegalStateException("delete of the live id " + id + " said it was not there");
                    s.row[id] = -1;
                }
                done[1] = System.nanoTime() - t0;
            }, "gate-deleter");
            adder.setUncaughtExceptionHandler((th, e) -> error.set(e));
            deleter.setUncaughtExceptionHandler((th, e) -> error.set(e));
            adder.start();
            deleter.start();
            Paced busy = searches(t, (int) Math.round(rate * g("writes.seconds")), rate, () -> adder.isAlive() || deleter.isAlive());
            adder.join();
            deleter.join();
            if (error.get() != null) throw new IllegalStateException("a writer failed: " + error.get(), error.get());
            say("PACED phase=writes " + busy.describe());
            say(
                f(
                    "WRITES adds=%d deletes=%d addSeconds=%.1f deleteSeconds=%.1f %s",
                    writeAdds,
                    writeDeletes,
                    done[0] / 1e9,
                    done[1] / 1e9,
                    Bench.stats(t.stats())
                )
            );
            gate("writes", "p99OverIdleP99", (double) Bench.pct(busy.lat, .99) / Bench.pct(quiet.lat, .99), "<=", g("writes.p99MaxRatio"));
            gate("writes", "maxAddMs", maxAddNs[0] / 1e6, "<=", g("writes.addMaxMs"));
            gate("writes", "wrongAnswers", quiet.bad + busy.bad, "<=", 0);
            // the share of the asked pace that was held: the time the stream should take over the time it took, at most 1
            double least = g("writes.minPaceShare");
            gate("writes", "addPaceShare", Math.min(1, writeAdds / addRate / (done[0] / 1e9)), ">=", least);
            gate("writes", "deletePaceShare", Math.min(1, writeDeletes / deleteRate / (done[1] / 1e9)), ">=", least);
            gate("writes", "searchPaceShare", Math.min(1, busy.lat.length / rate / busy.seconds), ">=", least);
            return quiet.startNs;
        }

        private Paced searches(TieredIndex t, int planned, double rate, BooleanSupplier more) {
            Bench.LongList lat = new Bench.LongList();
            int bad = 0;
            long t0 = System.nanoTime();
            long lastWin = t0,
                lastEnd = t0;
            int winFrom = 0;
            for (int i = 0; i < planned || more.getAsBoolean(); i++) {
                PacedWrites.parkUntil(t0 + (long) ((i / rate) * 1e9));
                long a = System.nanoTime();
                Hit[] h = t.search(qs[i % qs.length], k, null);
                lastEnd = System.nanoTime();
                lat.add(lastEnd - a);
                if (Bench.malformed(h, k) != null) bad++;
                if (System.nanoTime() - lastWin >= 60_000_000_000L) {
                    long winEnd = System.nanoTime();
                    say(window(t, lat, winFrom, winEnd - t0, lastWin, winEnd));
                    winFrom = lat.n;
                    lastWin = winEnd;
                }
            }
            // the stream's duration ends with its last search, not with the last WINDOW line; the TASK lines come later, see taskLines
            double seconds = (lastEnd - t0) / 1e9;
            long[] sorted = Arrays.copyOf(lat.a, lat.n);
            Arrays.sort(sorted);
            return new Paced(sorted, bad, seconds, t0);
        }

        // ---- reopen: a fresh JVM, the index files out of the page cache

        int reopen() throws Exception {
            Mem mem = new Mem();
            Path index = dir().resolve("index");
            List<String> before = Files.readAllLines(dir().resolve("answers.txt"));
            List<Path> files = filesIn(index);
            evict(files);
            long[] cache = residency(files);
            // a page that a dying process still maps or that is under writeback survives one evict: try again, bounded, and say each try
            double maxShare = g("restart.maxResidentShare");
            for (int attempt = 1; attempt <= 5 && cache[1] >= 0 && (double) cache[1] / cache[0] > maxShare; attempt++) {
                say("RESTART evictRetry attempt=" + attempt + " residentShare=" + share(cache));
                Thread.sleep(2000);
                evict(files);
                cache = residency(files);
            }
            long bytes = cache[0],
                resident = cache[1];
            boolean runner = "true".equals(System.getenv("GITHUB_ACTIONS"));
            boolean stuck = resident >= 0 && (double) resident / bytes > maxShare;
            Host host = new Host(budget, threads);
            host.hold = true;
            long t0 = System.nanoTime();
            TieredIndex t = TieredIndex.open(index, config, host);
            long opened = System.nanoTime();
            t.search(qs[0], k, null);
            long first = System.nanoTime();
            settings(t, host);
            say(
                f(
                    "RESTART files=%d bytes=%d residentBytesBeforeOpen=%d openSeconds=%.3f firstSearchSeconds=%.3f %s",
                    files.size(),
                    bytes,
                    resident,
                    (opened - t0) / 1e9,
                    (first - opened) / 1e9,
                    Bench.stats(t.stats())
                )
            );
            gate("restart", "openPlusFirstSearchSeconds", (first - t0) / 1e9, "<=", g("restart.maxSeconds"));
            if (resident < 0) notMeasured("restart", "residentShareBeforeOpen");
            else if (stuck && runner) {
                say("RESTART residentShareBeforeOpen not measured: the page cache kept " + share(cache) + " of the files after 5 evictions on a GitHub runner");
                notMeasured("restart", "residentShareBeforeOpen");
            } else gate("restart", "residentShareBeforeOpen", (double) resident / bytes, "<=", g("restart.maxResidentShare"));
            gate("restart", "rebuilt", t.openFallbackCause() == null ? 0 : 1, "<=", 0);
            List<String> after = answers(t);
            int changed = Math.abs(after.size() - before.size());
            for (int i = 0; i < Math.min(after.size(), before.size()); i++) if (!after.get(i).equals(before.get(i))) changed++;
            gate("restart", "changedAnswers", changed, "<=", 0);
            // a series from a cold page cache, reported and not judged; what open read or still maps may stay cached, so the share is stated
            evict(files);
            long[] cold = residency(files);
            long[] lat = new long[qs.length];
            long read = storageBytesRead(),
                faults = majorFaults(),
                rowsBefore = t.metrics().get("tiervec.fp32RowsRead");
            for (int q = 0; q < qs.length; q++) {
                long a = System.nanoTime();
                t.search(qs[q], k, null);
                lat[q] = System.nanoTime() - a;
            }
            reads("cold", qs.length, read, faults, t.metrics().get("tiervec.fp32RowsRead") - rowsBefore);
            Arrays.sort(lat);
            say(
                "LATENCY kind=cold cachedShareBefore=" +
                    share(cold) +
                    " samples=" +
                    lat.length +
                    " p50Ms=" +
                    num(Bench.pct(lat, .5) / 1e6) +
                    " p99Ms=" +
                    num(Bench.pct(lat, .99) / 1e6)
            );
            mem.gate("peakAnonReopenGiB", g("memory.peakAnonMaxGiB"));
            t.close();
            return 0;
        }

        // ---- writer: changes and checkpoints until it is killed

        /**
         * Opens the index and then adds, replaces, and deletes rows, seals, and checkpoints until the driver kills it. It prints a line when a
         * seal or a merge starts or ends ({@link TieredIndex#activity}) and around every checkpoint. Before a checkpoint it saves the state that
         * the new generation must serve as {@code pending.bin}, and after it returns that file becomes {@code state.bin}.
         */
        int writer() throws Exception {
            Path index = dir().resolve("index"),
                stateFile = dir().resolve("state.bin"),
                pending = dir().resolve("pending.bin");
            State s = State.load(stateFile);
            Host host = new Host(budget, threads);
            TieredIndex t = TieredIndex.open(index, config, host);
            Thread watch = new Thread(() -> {
                int last = 0;
                while (true) {
                    int now = t.activity();
                    if (now != last) say("KILLER activity=" + now);
                    last = now;
                    LockSupport.parkNanos(200_000L);
                }
            }, "gate-watch");
            watch.setDaemon(true);
            watch.start();
            say("KILLER ready");
            long attempt = Long.parseLong(o.get("attempt"));
            SplittableRandom r = new SplittableRandom(SEED + 1000 * attempt);
            float[] buf = new float[dim];
            int batch = (int) g("crash.batchRows"),
                changes = (int) g("crash.changeRows");
            int[] order = order();
            // a writer that nobody kills stops by itself, after the longest wait of the driver and an hour
            long end = System.nanoTime() + ((long) g("crash.phaseWaitSeconds") + 3600) * 1_000_000_000L;
            for (long cycle = 1; System.nanoTime() < end && !System.out.checkError(); cycle++) {
                for (int i = 0; i < batch; i++) {
                    int id = s.ids,
                        row = freshRow(id, order);
                    t.add(id, base.get(row, buf));
                    s.put(id, row);
                }
                for (int i = 0; i < 2 * changes; i++) {
                    int id = r.nextInt(s.ids);
                    if (s.row[id] < 0) continue;
                    if (i % 2 == 0) {
                        if (!t.delete(id)) throw new IllegalStateException("delete of the live id " + id + " said it was not there");
                        s.row[id] = -1;
                    } else {
                        int row = freshRow(r.nextLong(freshPool()), order);
                        t.add(id, base.get(row, buf));
                        s.put(id, row);
                    }
                }
                t.sealNow();
                if (t.stats().failures() > 0 || t.lastError() != null) say("KILLER failure=" + t.lastError());
                s.save(pending);
                say("KILLER checkpoint=begin cycle=" + cycle);
                t.checkpoint(index);
                Files.move(pending, stateFile, StandardCopyOption.ATOMIC_MOVE);
                say("KILLER checkpoint=end cycle=" + cycle);
            }
            t.close();
            return 0;
        }

        // ---- verify: a fresh JVM opens what the killed writer left

        /**
         * Opens the directory, with no source to rebuild from, and compares every live id and the vector it is scored with against the last
         * state whose checkpoint returned, or, when the kill came during a checkpoint, against that state or the new one. The state that
         * matched is the base of the next writer.
         */
        int verify() throws Exception {
            Path index = dir().resolve("index"),
                stateFile = dir().resolve("state.bin"),
                pending = dir().resolve("pending.bin");
            List<String> names = new ArrayList<>(List.of("state"));
            List<State> states = new ArrayList<>(List.of(State.load(stateFile)));
            if (Boolean.parseBoolean(o.get("in-flight")) && Files.exists(pending)) {
                names.add("pending");
                states.add(State.load(pending));
            }
            Host host = new Host(budget, threads);
            long t0 = System.nanoTime();
            TieredIndex t = TieredIndex.open(index, config, host);
            double openS = (System.nanoTime() - t0) / 1e9;
            int range = 2 * (int) g("crash.batchRows");
            for (State s : states) range = Math.max(range, s.ids + 2 * (int) g("crash.batchRows"));
            final int ids = range;
            // exact searches over ranges of ids that return every live id of the range: a filter that allows at most k ids is scanned
            float[] score = new float[ids];
            boolean[] present = new boolean[ids];
            Bench.parallel(threads, (ids + SCAN - 1) / SCAN, (worker, lo, hi) -> {
                for (int chunk = lo; chunk < hi; chunk++) {
                    long from = (long) chunk * SCAN,
                        to = from + SCAN;
                    SizedIdFilter in = new SizedIdFilter() {
                        @Override
                        public boolean test(long id) {
                            return id >= from && id < to;
                        }

                        @Override
                        public long allowedCount() {
                            return SCAN;
                        }
                    };
                    for (Hit h : t.search(qs[0], SCAN, in)) {
                        present[(int) h.id()] = true;
                        score[(int) h.id()] = h.score();
                    }
                }
            });
            float[] buf = new float[dim];
            long[] best = null;
            int matched = -1;
            for (int c = 0; c < states.size() && matched < 0; c++) {
                State s = states.get(c);
                long lost = 0,
                    resurrected = 0,
                    wrong = 0,
                    live = 0;
                for (int id = 0; id < ids; id++) {
                    int row = s.rowOf(id);
                    if (row >= 0) live++;
                    if (row >= 0 && !present[id]) lost++;
                    else if (row < 0 && present[id]) resurrected++;
                    else if (row >= 0 && !scored(qs[0], new Hit(id, score[id]), row, buf)) wrong++;
                }
                long[] found = { lost, resurrected, wrong, Math.abs(t.size() - live) };
                if (best == null || Arrays.stream(found).sum() < Arrays.stream(best).sum()) best = found;
                if (Arrays.stream(found).sum() == 0) matched = c;
            }
            Throwable last = t.lastError();
            say(
                f(
                    "VERIFY matched=%s lost=%d resurrected=%d wrongVector=%d sizeDelta=%d live=%d openSeconds=%.3f rebuilt=%b failures=%d",
                    matched < 0 ? "none" : names.get(matched),
                    best[0],
                    best[1],
                    best[2],
                    best[3],
                    t.size(),
                    openS,
                    t.openFallbackCause() != null,
                    t.stats().failures() + (last == null ? 0 : 1)
                )
            );
            t.close();
            if (matched < 0) return 1;
            if (names.get(matched).equals("pending")) Files.move(pending, stateFile, StandardCopyOption.ATOMIC_MOVE);
            else Files.deleteIfExists(pending);
            return 0;
        }
    }

    record Cell(double recall, int wrong, long[] lat) {}

    /**
     * the WINDOW line of a paced search series, once a minute (issue #321, the writes gate at 7,414,023 rows x 1,536 dimensions: p50 6.93 ms idle
     * and 10.61 ms beside the writes, with no row in the log that says why): the searches of the last minute (count, p50, p99), the segments that
     * the tier holds and the seals and merges that have ended, the collections of the JVM (count and milliseconds, all collectors), and the major
     * faults of the process, cumulative (seals, merges, collections, faults) except the searches, p50 and p99 of the minute and the segments and tail now. Two lines give the change over a minute.
     * Appended fields: endUtc (the UTC wall time of the window's end), maxSealDoneMs and maxMergeDoneMs (the longest seal and merge that finished in the window), droppedTasks.
     */
    static String window(TieredIndex t, Bench.LongList lat, int from, long sinceStartNs, long windowStartNs, long windowEndNs) {
        long[] w = Arrays.copyOfRange(lat.a, from, lat.n);
        Arrays.sort(w);
        long gcCount = 0,
            gcMs = 0;
        for (java.lang.management.GarbageCollectorMXBean b : java.lang.management.ManagementFactory.getGarbageCollectorMXBeans()) {
            gcCount += Math.max(0, b.getCollectionCount());
            gcMs += Math.max(0, b.getCollectionTime());
        }
        TieredIndex.Stats st = t.stats();
        // appended fields (issue #321): the UTC wall time of the window's end, the longest seal and the longest merge that FINISHED in the window
        // (a task is logged when it ends, so one that is still running is not in the window it spans; it is in the window where it ends, and in its
        // TASK line after the series). The window is the half-open interval (start, end], so a task that ends on the boundary counts once. The maxima
        // cover the records visible at the snapshot: a task that ended before the window's end but was published after it is not in any WINDOW line
        // (the next window rejects it as too old), and is in the TASK lines, which are read after the idle and so are complete. And the tasks that did not fit the 4096 slots of the task log (their windows are short by those)
        long sealMs = 0,
            mergeMs = 0;
        for (int i = 0; i < st.taskKinds().length; i++) {
            if (st.taskEndNs()[i] - windowStartNs <= 0 || st.taskEndNs()[i] - windowEndNs > 0) continue;
            long ms = (st.taskEndNs()[i] - st.taskStartNs()[i]) / 1_000_000L;
            if (st.taskKinds()[i] == 1) sealMs = Math.max(sealMs, ms);
            else mergeMs = Math.max(mergeMs, ms);
        }
        return f(
            "WINDOW phase=%s second=%.0f searches=%d p50Ms=%.3f p99Ms=%.3f segments=%d tail=%d seals=%d merges=%d gcCount=%d gcMs=%d majorFaults=%d endUtc=%s maxSealDoneMs=%d maxMergeDoneMs=%d droppedTasks=%d",
            phase,
            sinceStartNs / 1e9,
            w.length,
            Bench.pct(w, .5) / 1e6,
            Bench.pct(w, .99) / 1e6,
            st.segments(),
            st.tailSize(),
            st.seals(),
            st.merges(),
            gcCount,
            gcMs,
            majorFaults(),
            utc(windowEndNs),
            sealMs,
            mergeMs,
            st.taskDropped()
        );
    }

    /** the UTC wall time (ISO 8601, milliseconds) of a System.nanoTime() value of this JVM */
    static String utc(long nanoTime) {
        return java.time.Instant.now()
            .minusNanos(System.nanoTime() - nanoTime)
            .truncatedTo(java.time.temporal.ChronoUnit.MILLIS)
            .toString();
    }

    /**
     * after the paced series, the writes gates and the idle that waits for the tasks still running: one TASK line per seal or merge that ended after
     * the first series began, so that a slow minute is matched to the task that ran in it, also one that ended after the streams
     */
    static void taskLines(TieredIndex t, long fromNs, String phase, java.util.function.Consumer<String> say) {
        TieredIndex.Stats st = t.stats();
        for (int i = 0; i < st.taskKinds().length; i++) {
            if (st.taskEndNs()[i] - fromNs < 0) continue;
            say.accept(
                f(
                    "TASK phase=%s kind=%s startUtc=%s endUtc=%s ms=%d rows=%d",
                    phase,
                    st.taskKinds()[i] == 1 ? "seal" : "merge",
                    utc(st.taskStartNs()[i]),
                    utc(st.taskEndNs()[i]),
                    (st.taskEndNs()[i] - st.taskStartNs()[i]) / 1_000_000L,
                    st.taskRows()[i]
                )
            );
        }
        if (st.taskDropped() > 0) say.accept(f("TASK phase=%s dropped=%d (the task log holds 4096)", phase, st.taskDropped()));
    }

    record Paced(long[] lat, int bad, double seconds, long startNs) {
        String describe() {
            return f(
                "searches=%d seconds=%.1f p50Ms=%.3f p99Ms=%.3f maxMs=%.3f",
                lat.length,
                seconds,
                Bench.pct(lat, .5) / 1e6,
                Bench.pct(lat, .99) / 1e6,
                Bench.pct(lat, 1) / 1e6
            );
        }
    }

    // ------------------------------------------------------------------------------------------------ the driver

    /** starts the fresh JVMs of every run, kills the writers, collects the checks, and writes the verdict; it holds no index itself */
    static final class Driver {

        private final Setup s;
        private final String[] args;
        private final List<String> rows = new ArrayList<>();
        private final Map<String, List<String>> status = new LinkedHashMap<>();
        private Bench.Out out;
        private int run;

        Driver(Setup s, String[] args) {
            this.s = s;
            this.args = args;
        }

        int drive() throws Exception {
            if (s.o.get("dir").isEmpty()) throw new IllegalArgumentException("--dir is required");
            Path dir = Path.of(s.o.get("dir"));
            int runs = (int) s.g("runs"),
                only = Integer.parseInt(s.o.get("only-run"));
            if (only < 0 || only > runs) throw new IllegalArgumentException(
                "--only-run " + only + " is not one of the " + runs + " runs of the gates file (0 runs all of them)"
            );
            int first = only == 0 ? 1 : only,
                last = only == 0 ? runs : only;
            Files.createDirectories(dir);
            try (Stream<Path> list = Files.list(dir)) {
                if (list.findAny().isPresent()) throw new IllegalArgumentException("--dir " + dir + " is not empty");
            }
            long t0 = System.nanoTime();
            String mode = s.o.get("mode"),
                bars = s.o.get("gates").isEmpty() ? "posted" : "custom";
            out = new Bench.Out(dir.resolve("result.txt").toString());
            out.line("SCALEGATE-RESULT format=1 harness=ai.humem.tiervec.ScaleGate mode=" + mode + " bars=" + bars);
            MergeGenerations.machine(out, s.o, s.real);
            out.line(
                f(
                    "DATA files=%s rows=%d loaded=%d dim=%d metric=%s queries=%d warmUpQueries=%d published=%b directIo=%b",
                    s.o.get("data"),
                    s.base.rows,
                    s.n,
                    s.dim,
                    s.metric,
                    s.qs.length,
                    s.warm.length,
                    s.published != null,
                    s.base.direct
                )
            );
            out.line(
                "GATES file=" +
                    s.gatesFile +
                    " sha256=" +
                    HexFormat.of().formatHex(MessageDigest.getInstance("SHA-256").digest(Files.readAllBytes(s.gatesFile))) +
                    " " +
                    pairs(s.gates)
            );
            out.line("TUNING " + (s.sets.isEmpty() ? "none" : pairs(s.sets)));
            for (run = first; run <= last; run++) {
                Path runDir = dir.resolve("run-" + run);
                Files.createDirectories(runDir);
                out.line("RUN-BEGIN run=" + run);
                if (child("run", runDir) == 0) {
                    child("reopen", runDir);
                    crash(runDir);
                }
            }
            List<String> tsv = new ArrayList<>(List.of("run\tgate\tcheck\tvalue\top\tbar\tstatus"));
            tsv.addAll(rows);
            Files.write(dir.resolve("gates.tsv"), tsv);
            boolean pass = true;
            for (String gate : GATES) {
                // a gate passes when every run has checks of it and all of them passed
                String verdict = "PASS";
                for (int r = first; r <= last; r++) {
                    List<String> of = status.getOrDefault(r + " " + gate, List.of());
                    if (of.contains("FAIL")) verdict = "FAIL";
                    else if ((of.isEmpty() || of.contains("NOT_MEASURED")) && !verdict.equals("FAIL")) verdict = "NOT_MEASURED";
                }
                pass &= verdict.equals("PASS");
                out.line("GATE-SUMMARY gate=" + gate + " runs=" + (last - first + 1) + " status=" + verdict);
            }
            // a child that did not finish has a row of its own under the gate "harness"
            for (String key : status.keySet()) if (key.endsWith(" harness")) pass = false;
            out.line(
                f(
                    "SCALEGATE-SUMMARY mode=%s bars=%s rows=%d dim=%d of=%d first=%d runs=%d verdict=%s wallSeconds=%.0f",
                    mode,
                    bars,
                    s.n,
                    s.dim,
                    runs,
                    first,
                    last - first + 1,
                    pass ? "PASS" : "FAIL",
                    (System.nanoTime() - t0) / 1e9
                )
            );
            out.close();
            return pass ? 0 : 1;
        }

        /** the command of a child JVM: this one's Java, flags, and class path, and the options of this call */
        private ProcessBuilder command(String name, Path runDir, String... more) {
            List<String> c = new ArrayList<>();
            c.add(Path.of(System.getProperty("java.home"), "bin", "java").toString());
            c.addAll(ManagementFactory.getRuntimeMXBean().getInputArguments());
            c.addAll(List.of("-cp", System.getProperty("java.class.path"), ScaleGate.class.getName(), name));
            c.addAll(List.of(args));
            c.addAll(List.of("--mode", s.o.get("mode"), "--run-dir", runDir.toString()));
            c.addAll(List.of(more));
            return new ProcessBuilder(c).redirectErrorStream(true);
        }

        private static BufferedReader reader(Process p) {
            return new BufferedReader(new InputStreamReader(p.getInputStream(), StandardCharsets.UTF_8));
        }

        /** copies a line of a child into the result and collects the checks */
        private void take(String line) {
            out.line(line);
            if (!line.startsWith("GATE ")) return;
            Map<String, String> m = fields(line);
            rows.add(String.join("\t", Integer.toString(run), m.get("gate"), m.get("check"), m.get("value"), m.get("op"), m.get("bar"), m.get("status")));
            status.computeIfAbsent(run + " " + m.get("gate"), key -> new ArrayList<>()).add(m.get("status"));
        }

        private static Map<String, String> fields(String line) {
            Map<String, String> m = new LinkedHashMap<>();
            for (String part : line.split(" ")) {
                int eq = part.indexOf('=');
                if (eq > 0) m.put(part.substring(0, eq), part.substring(eq + 1));
            }
            return m;
        }

        private int child(String name, Path runDir) throws Exception {
            Process p = command(name, runDir).start();
            try (BufferedReader in = reader(p)) {
                for (String line = in.readLine(); line != null; line = in.readLine()) take(line);
            }
            int code = p.waitFor();
            if (code != 0) {
                take("GATE gate=harness check=" + name + "ExitCode value=" + code + " op=<= bar=0 status=FAIL");
                // the gates whose checks this JVM takes are not complete, whatever passed before it ended
                for (String gate : name.equals("run") ? GATES : List.of("restart", "memory"))
                    status.computeIfAbsent(run + " " + gate, key -> new ArrayList<>()).add("NOT_MEASURED");
            }
            return code;
        }

        /** what the lines of a writer say it is doing: 0 a seal, 1 a merge, 2 a checkpoint (waiting for neither), -1 none of them */
        private static final class Watch {

            int activity,
                phase = -1;
            boolean ready, inFlight, failed;
            long since;
            final long[] nanos = new long[3];

            void line(String line, long at) {
                if (line.equals("KILLER ready")) ready = true;
                else if (line.startsWith("KILLER activity=")) activity = Integer.parseInt(line.substring(16));
                else if (line.startsWith("KILLER checkpoint=begin")) inFlight = true;
                else if (line.startsWith("KILLER checkpoint=end")) inFlight = false;
                else if (line.startsWith("KILLER failure=")) failed = true;
                int now = activity > 0 ? activity - 1 : inFlight ? 2 : -1;
                if (now != phase) {
                    if (phase >= 0) nanos[phase] = at - since;
                    phase = now;
                    since = at;
                }
            }
        }

        private record Line(String text, long at) {}

        /**
         * Kills a writer at a time inside a seal, a merge, or a checkpoint, the one with the fewest kills first, and verifies the directory
         * after every kill, until enough kills landed inside one of the three and each of them has its share.
         */
        private void crash(Path runDir) throws Exception {
            int min = (int) s.g("crash.minKills"),
                perPhase = (int) s.g("crash.minPerPhase"),
                attempts = (int) s.g("crash.maxAttempts");
            long waitNs = (long) (s.g("crash.phaseWaitSeconds") * 1e9);
            int[] landed = new int[3];
            long[] lastNanos = new long[3];
            long lost = 0,
                resurrected = 0,
                wrong = 0,
                sizeDelta = 0;
            int openFailures = 0,
                writerFailures = 0,
                total = 0;
            SplittableRandom r = new SplittableRandom(SEED);
            for (
                int attempt = 1;
                attempt <= attempts && (landed[0] + landed[1] + landed[2] < min || Arrays.stream(landed).min().getAsInt() < perPhase);
                attempt++
            ) {
                int target = attempt % 3;
                for (int i = 0; i < 3; i++) if (landed[i] < landed[target]) target = i;
                Process p = command("writer", runDir, "--attempt", Integer.toString(attempt)).start();
                LinkedBlockingQueue<Line> lines = new LinkedBlockingQueue<>();
                Thread pump = new Thread(() -> {
                    try (BufferedReader in = reader(p)) {
                        for (String line = in.readLine(); line != null; line = in.readLine()) lines.add(new Line(line, System.nanoTime()));
                    } catch (IOException e) {
                        lines.add(new Line("the output of the writer ended with " + e, System.nanoTime()));
                    }
                }, "gate-pump");
                pump.start();
                Watch w = new Watch();
                System.arraycopy(lastNanos, 0, w.nanos, 0, 3);
                long deadline = System.nanoTime() + waitNs;
                while (System.nanoTime() < deadline && p.isAlive() && !(w.ready && w.phase == target)) {
                    // every line that is waiting, so that the phase is the one the writer is in now
                    for (Line line = lines.poll(10, TimeUnit.MILLISECONDS); line != null; line = lines.poll()) {
                        out.line(line.text);
                        w.line(line.text, line.at);
                    }
                }
                // a moment inside the phase, up to the time it last took
                PacedWrites.parkUntil(System.nanoTime() + (w.nanos[target] > 0 ? r.nextLong(w.nanos[target]) : 0));
                boolean alive = p.isAlive();
                p.destroyForcibly(); // SIGKILL
                int code = p.waitFor();
                pump.join();
                for (Line line = lines.poll(); line != null; line = lines.poll()) {
                    out.line(line.text);
                    w.line(line.text, line.at);
                }
                System.arraycopy(w.nanos, 0, lastNanos, 0, 3);
                total++;
                boolean killed = alive && code == 128 + 9 && w.ready;
                if (!w.ready) openFailures++;
                if (!killed || w.failed) writerFailures++;
                if (killed && w.phase >= 0) landed[w.phase]++;
                out.line(
                    f(
                        "KILL attempt=%d target=%s landed=%s exit=%d checkpointInFlight=%b",
                        attempt,
                        PHASES[target],
                        w.phase < 0 ? "none" : PHASES[w.phase],
                        code,
                        w.inFlight
                    )
                );
                Process v = command("verify", runDir, "--in-flight", Boolean.toString(w.inFlight)).start();
                Map<String, String> found = null;
                try (BufferedReader in = reader(v)) {
                    for (String line = in.readLine(); line != null; line = in.readLine()) {
                        out.line(line);
                        if (line.startsWith("VERIFY ")) found = fields(line);
                    }
                }
                int verified = v.waitFor();
                if (found == null) {
                    openFailures++;
                    break;
                }
                lost += Long.parseLong(found.get("lost"));
                resurrected += Long.parseLong(found.get("resurrected"));
                wrong += Long.parseLong(found.get("wrongVector"));
                sizeDelta += Long.parseLong(found.get("sizeDelta"));
                if (found.get("rebuilt").equals("true")) openFailures++;
                if (!found.get("failures").equals("0")) writerFailures++;
                if (verified != 0 || writerFailures > 0) break; // what is on disk or in the state file cannot be the base of another writer
            }
            take(
                "GATE gate=crash check=killsInAPhase value=" +
                    (landed[0] + landed[1] + landed[2]) +
                    " op=>= bar=" +
                    min +
                    " status=" +
                    (landed[0] + landed[1] + landed[2] >= min ? "PASS" : "FAIL")
            );
            for (int i = 0; i < 3; i++) take(
                "GATE gate=crash check=killsDuring-" +
                    PHASES[i] +
                    " value=" +
                    landed[i] +
                    " op=>= bar=" +
                    perPhase +
                    " status=" +
                    (landed[i] >= perPhase ? "PASS" : "FAIL")
            );
            String[] names = { "lost", "resurrected", "wrongVector", "sizeDelta", "openFailures", "writerFailures" };
            long[] values = { lost, resurrected, wrong, sizeDelta, openFailures, writerFailures };
            for (int i = 0; i < names.length; i++) take(
                "GATE gate=crash check=" + names[i] + " value=" + values[i] + " op=<= bar=0 status=" + (values[i] == 0 ? "PASS" : "FAIL")
            );
            out.line("CRASH kills=" + total);
        }
    }
}
