package ai.humem.tiervec;

import java.io.IOException;
import java.lang.management.BufferPoolMXBean;
import java.lang.management.ManagementFactory;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.Arrays;
import java.util.HashSet;
import java.util.Iterator;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.Set;
import java.util.concurrent.Executor;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;

/**
 * Resting memory of a sealed tier per vector, from the operating system (issue #164). Nothing here reads a clock: the figures are bytes and
 * recall, and the run may share a host.
 *
 * <p>{@code build --data F --rows N --arm A --dir D [--threads T]} builds a tier of the first N rows of F (read with direct I/O, so that the
 * input takes no heap and no page cache of this process), writes a checkpoint to D, and ends. {@code measure} opens that checkpoint in a JVM
 * that has done nothing else and prints {@code STAGE} lines, one JSON object each: after the open, after a warm search set, and after the
 * recall searches. Every line holds the whole of {@code /proc/self/smaps_rollup} (resident and proportional bytes, anonymous against
 * file-backed), the resident and proportional bytes of the mapped segment files of D, the heap that stays used after a full GC, the library's own
 * {@code bytesHeld}, the pool of mapped buffers of the JVM, and the memory files of the cgroup the process runs in (current, peak, and the
 * anonymous and file shares of {@code memory.stat}), so that the file cache is stated beside the resident figure.
 *
 * <p>The arms: {@code sq8-mapped} (SQ8 codes on the heap, fp32 vectors mapped: the compact layout), {@code sq8-only} (SQ8 codes only, no fp32
 * copy: {@code graph.sq8Only}), and the controls {@code fp32-heap} and {@code fp32-mapped} (no codes). There is no 1-bit arm: the library has
 * no 1-bit segment code (no {@code graph.bits}), so there is nothing to measure for it.
 *
 * <p>Recall is recall@10 against the published exact answers of the data set (the first Q queries); the warm set is the Q queries after them.
 */
public final class MemRss {

    private MemRss() {}

    private static final String ARM_MARKER = "memrss-arm.txt";
    private static final Executor INLINE = Runnable::run;
    static final List<String> ARMS = List.of("sq8-mapped", "sq8-only", "fp32-heap", "fp32-mapped");

    public static void main(String[] args) throws Exception {
        if (args.length == 0) usage();
        Map<String, String> o = new LinkedHashMap<>();
        o.put("threads", "4");
        o.put("queries-n", "1000");
        o.put("efs", "50,100,200,400");
        o.put("k", "10");
        for (int i = 1; i < args.length; i += 2) {
            if (!args[i].startsWith("--") || i + 1 >= args.length) usage();
            o.put(args[i].substring(2), args[i + 1]);
        }
        switch (args[0]) {
            case "build" -> build(o);
            case "measure" -> measure(o);
            default -> usage();
        }
    }

    private static void usage() {
        System.err.println(
            "use: build --data F --rows N --arm A --dir D [--threads T] | measure --data F --queries Q.bin --truth T --rows N --arm A --dir D [--queries-n 1000 --efs 50,100,200,400 --k 10 --label L]"
        );
        System.exit(2);
    }

    static TieredIndex.Config config(String arm) {
        TieredIndex.Config base = TieredIndex.Config.defaults();
        GraphIndex.Params g = base.graph();
        return switch (arm) {
            case "sq8-mapped" -> base.withGraph(g.withSq8(true)).withVectorStorage(TieredIndex.VectorStorage.MAPPED);
            case "sq8-only" -> base.withGraph(g.withSq8Only(true)).withVectorStorage(TieredIndex.VectorStorage.MAPPED);
            case "fp32-heap" -> base.withGraph(g.withSq8(false)).withVectorStorage(TieredIndex.VectorStorage.HEAP);
            case "fp32-mapped" -> base.withGraph(g.withSq8(false)).withVectorStorage(TieredIndex.VectorStorage.MAPPED);
            default -> throw new IllegalArgumentException("arm is one of " + ARMS);
        };
    }

    private static HostEnv env(Executor ex) {
        return new HostEnv() {
            @Override
            public Executor executor() {
                return ex;
            }

            @Override
            public Permit acquireBuild(BuildKind kind, long estimatedPeakBytes) {
                return () -> {};
            }
        };
    }

    private static void build(Map<String, String> o) throws Exception {
        int rows = Integer.parseInt(req(o, "rows"));
        InputVectors in = InputVectors.open(req(o, "data"));
        if (rows > in.rows) throw new IllegalArgumentException("the data holds " + in.rows + " rows, the run asks for " + rows);
        String arm = req(o, "arm");
        Path dir = Path.of(req(o, "dir"));
        int threads = Integer.parseInt(o.get("threads"));
        TieredIndex.Config cfg = config(arm).withBuildThreads(threads);
        ExecutorService pool = Executors.newFixedThreadPool(threads, r -> {
            Thread t = new Thread(r, "host");
            t.setDaemon(true);
            return t;
        });
        try (TieredIndex t = new TieredIndex(in.dim, Metric.DOT, cfg, env(pool))) {
            t.rebuildFrom(() ->
                new Iterator<TieredIndex.IdVector>() {
                    int next;

                    @Override
                    public boolean hasNext() {
                        return next < rows;
                    }

                    @Override
                    public TieredIndex.IdVector next() {
                        int i = next++;
                        return new TieredIndex.IdVector(i, in.get(i, new float[in.dim]));
                    }
                }
            );
            t.awaitIdle(600_000);
            t.checkpoint(dir);
            // the arm is not in the checkpoint (fp32-heap and fp32-mapped, sq8-mapped and sq8-only differ only in the build configuration):
            // the measure process reads this marker and refuses another arm
            Files.writeString(dir.resolve(ARM_MARKER), arm + "\n");
            System.out.println(
                "MEMRSS-BUILD arm=" +
                    arm +
                    " dim=" +
                    in.dim +
                    " rows=" +
                    rows +
                    " live=" +
                    t.stats().live() +
                    " segments=" +
                    Arrays.toString(t.segmentSizes()).replace(" ", "")
            );
        } finally {
            pool.shutdownNow();
        }
    }

    private static void measure(Map<String, String> o) throws Exception {
        int rows = Integer.parseInt(req(o, "rows")),
            nq = Integer.parseInt(o.get("queries-n")),
            k = Integer.parseInt(o.get("k"));
        String arm = req(o, "arm"),
            label = o.getOrDefault("label", arm);
        Path dir = Path.of(req(o, "dir"));
        int[] efs = Arrays.stream(o.get("efs").split(",")).mapToInt(Integer::parseInt).toArray();
        InputVectors qv = InputVectors.open(req(o, "queries"));
        float[][] measured = new float[nq][],
            warm = new float[nq][];
        for (int i = 0; i < nq; i++) {
            measured[i] = qv.get(i, new float[qv.dim]);
            warm[i] = qv.get(nq + i, new float[qv.dim]);
        }
        long[][] truth = InputVectors.truth(Path.of(req(o, "truth")), nq, k, rows);
        TieredIndex.Config cfg = config(arm);
        Map<String, Object> head = new LinkedHashMap<>();
        head.put("label", label);
        head.put("arm", arm);
        head.put("rows", rows);
        head.put("dim", qv.dim);
        head.put("k", k);
        head.put("queries", nq);
        head.put("efSearch", cfg.graph().efSearch());
        head.put("compactEfSearch", cfg.compactEfSearch());
        head.put("cgroup", cgroupPath());
        head.put("cgroup_memory_max", cgroupFile("memory.max"));
        head.put("cgroup_cpu_max", cgroupFile("cpu.max"));
        head.put("jvm_args", String.join(" ", ManagementFactory.getRuntimeMXBean().getInputArguments()));
        head.put("java", Runtime.version().toString());
        head.put("mem_total_kb", memTotalKb());
        stage("baseline", head, dir, null);
        Path marker = dir.resolve(ARM_MARKER);
        String built = Files.isRegularFile(marker) ? Files.readString(marker).strip() : "(no " + ARM_MARKER + ")";
        if (!built.equals(arm)) throw new IllegalStateException("--arm " + arm + " but the checkpoint was built as " + built);
        try (TieredIndex t = TieredIndex.open(dir, cfg, env(INLINE))) {
            t.maintain();
            t.awaitIdle(60_000);
            long live = t.stats().live();
            if (live != rows) throw new IllegalStateException("--rows " + rows + " but the checkpoint holds " + live + " live rows");
            boolean wantCodes = arm.startsWith("sq8");
            for (TieredIndex.SegmentLayout s : t.segmentLayouts())
                if (s.sq8() != wantCodes) throw new IllegalStateException("arm " + arm + " but a segment has sq8=" + s.sq8() + ": " + t.segmentLayouts());
            stage("loaded", head, dir, layout(t));
            for (float[] q : warm) t.search(q, k, null);
            stage("warm", head, dir, layout(t));
            Map<String, Object> rec = layout(t);
            rec.put("recall_default", recall(t, measured, truth, k, 0));
            for (int ef : efs) rec.put("recall_ef" + ef, recall(t, measured, truth, k, ef));
            stage("after-recall", head, dir, rec);
        }
    }

    private static double recall(TieredIndex t, float[][] qs, long[][] truth, int k, int ef) {
        double sum = 0;
        for (int q = 0; q < qs.length; q++) {
            Hit[] h = ef == 0 ? t.search(qs[q], k, null) : t.search(qs[q], k, null, ef);
            Set<Long> want = new HashSet<>();
            for (int j = 0; j < k; j++) want.add(truth[q][j]);
            int hit = 0;
            for (Hit x : h) if (want.contains(x.id())) hit++;
            sum += (double) hit / k;
        }
        return sum / qs.length;
    }

    private static Map<String, Object> layout(TieredIndex t) {
        Map<String, Object> m = new LinkedHashMap<>();
        StringBuilder sb = new StringBuilder();
        for (TieredIndex.SegmentLayout s : t.segmentLayouts())
            sb.append(s.rows())
                .append(s.mapped() ? "m" : "h")
                .append(s.sq8() ? "q" : "f")
                .append(',');
        m.put("segments", sb.toString());
        m.put("live", t.stats().live());
        m.put("bytesHeld", t.bytesHeld());
        return m;
    }

    // ---------------------------------------------------------------- what the operating system says

    private static void stage(String name, Map<String, Object> head, Path dir, Map<String, Object> extra) throws IOException {
        for (int i = 0; i < 3; i++) System.gc();
        Map<String, Object> m = new LinkedHashMap<>();
        m.put("stage", name);
        m.putAll(head);
        var heap = ManagementFactory.getMemoryMXBean().getHeapMemoryUsage();
        m.put("heap_used", heap.getUsed());
        m.put("heap_committed", heap.getCommitted());
        for (BufferPoolMXBean pool : ManagementFactory.getPlatformMXBeans(BufferPoolMXBean.class))
            if (pool.getName().equals("mapped")) m.put("jvm_mapped_bytes", pool.getMemoryUsed());
        for (var e : rollup().entrySet()) m.put("smaps_rollup_" + e.getKey(), e.getValue());
        m.putAll(segmentFiles(dir));
        for (String f : new String[] { "memory.current", "memory.peak" }) m.put("cgroup_" + f.replace('.', '_'), cgroupFile(f));
        for (var e : cgroupStat().entrySet()) m.put("cgroup_stat_" + e.getKey(), e.getValue());
        if (extra != null) m.putAll(extra);
        System.out.println("STAGE " + json(m));
    }

    /** the lines of /proc/self/smaps_rollup that end in kB, as bytes */
    static Map<String, Long> rollup() throws IOException {
        Map<String, Long> m = new LinkedHashMap<>();
        for (String line : Files.readAllLines(Path.of("/proc/self/smaps_rollup"))) {
            int c = line.indexOf(':');
            if (c < 0 || !line.endsWith("kB")) continue;
            m.put(line.substring(0, c), Long.parseLong(line.substring(c + 1, line.length() - 2).trim()) * 1024);
        }
        return m;
    }

    /** resident and proportional bytes of the mappings of files under {@code dir}, from /proc/self/smaps */
    static Map<String, Object> segmentFiles(Path dir) throws IOException {
        // /proc/self/smaps names the real path, so a symlinked --dir would match no mapping
        String prefix = dir.toRealPath().toString();
        long rss = 0,
            pss = 0,
            size = 0;
        boolean in = false;
        for (String line : Files.readAllLines(Path.of("/proc/self/smaps"))) {
            char c = line.isEmpty() ? ' ' : line.charAt(0);
            boolean header = line.indexOf('-') > 0 && line.indexOf(' ') > 0 && Character.digit(c, 16) >= 0 && line.indexOf(':') > line.indexOf(' ');
            if (header) {
                in = line.contains(prefix);
            } else if (in && line.endsWith("kB")) {
                long v = Long.parseLong(line.substring(line.indexOf(':') + 1, line.length() - 2).trim()) * 1024;
                if (line.startsWith("Rss:")) rss += v;
                else if (line.startsWith("Pss:")) pss += v;
                else if (line.startsWith("Size:")) size += v;
            }
        }
        Map<String, Object> m = new LinkedHashMap<>();
        m.put("segfiles_size", size);
        m.put("segfiles_rss", rss);
        m.put("segfiles_pss", pss);
        return m;
    }

    static String cgroupPath() throws IOException {
        for (String line : Files.readAllLines(Path.of("/proc/self/cgroup"))) if (line.startsWith("0::")) return line.substring(3);
        return "";
    }

    static String cgroupFile(String name) {
        try {
            return Files.readString(Path.of("/sys/fs/cgroup" + cgroupPath(), name)).trim();
        } catch (IOException e) {
            return "unavailable";
        }
    }

    static Map<String, Long> cgroupStat() {
        Map<String, Long> m = new LinkedHashMap<>();
        try {
            for (String line : Files.readAllLines(Path.of("/sys/fs/cgroup" + cgroupPath(), "memory.stat"))) {
                String[] p = line.split(" ");
                if (Set.of("anon", "file", "file_mapped", "shmem", "file_dirty").contains(p[0])) m.put(p[0], Long.parseLong(p[1]));
            }
        } catch (IOException e) {
            // no cgroup memory.stat: the line then has no cgroup_stat_ keys, and the report says so
        }
        return m;
    }

    static long memTotalKb() throws IOException {
        for (String line : Files.readAllLines(Path.of("/proc/meminfo"))) if (line.startsWith("MemTotal:")) return Long.parseLong(line.replaceAll("[^0-9]", ""));
        return -1;
    }

    private static String json(Map<String, Object> m) {
        StringBuilder sb = new StringBuilder("{");
        boolean first = true;
        for (var e : m.entrySet()) {
            if (!first) sb.append(',');
            first = false;
            sb.append('"').append(e.getKey()).append("\":");
            Object v = e.getValue();
            if (v instanceof Double d) sb.append(String.format(Locale.ROOT, "%.6f", d));
            else if (v instanceof Number) sb.append(v);
            else sb.append('"').append(String.valueOf(v).replace("\\", "\\\\").replace("\"", "\\\"")).append('"');
        }
        return sb.append('}').toString();
    }

    private static String req(Map<String, String> o, String key) {
        String v = o.get(key);
        if (v == null) throw new IllegalArgumentException("--" + key + " is required");
        return v;
    }
}
