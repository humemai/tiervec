package com.humemai.vec;

import java.io.IOException;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.nio.channels.FileChannel;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.Paths;
import java.nio.file.StandardCopyOption;
import java.nio.file.StandardOpenOption;
import java.util.Arrays;
import java.util.HashMap;
import java.util.HashSet;
import java.util.LinkedHashMap;
import java.util.Map;
import java.util.Random;
import java.util.Set;
import java.util.zip.CRC32;

/**
 * NBench: the harness of the tiervec native rung (rules T50 to T57 of PREREGISTRATION.md, "Tiervec native rung"), written to run on a JVM AND as a GraalVM native image.
 * No reflection, no JMX, no jvector, no regex, no jdk.incubator.vector import (the scalar image is built without that module), no java.time zone data, no resource files.
 * It lives in the package com.humemai.vec (like NativeSmoke) because the kernel switch (Kernels.VECTOR, NATIVE_VECTOR, JVM_VECTOR, scalarReason) is package-private.
 * Data, queries and ground truth are the files the harness reads (Datasets, GroundTruth of src/harness): npy base and queries under OWNVEC_DATA, ground truth cache under OWNVEC_GT.
 *
 * usage: NBench MODE --key value ...      (every option has a value; --arm, --rep, --gc, --heapFlags, --graalvm, --binarySha, --binaryMb, --sources, --tag, --results, --t0Ns are labels)
 *   recall    --dataset D --n N --nq Q --ctor k=v,k=v [--sweep efSearch=20:50:100:200] [--warmup 1] [--passes 3]      the layout cell (C1): one build, then per ef one row (cmd recall)
 *   mixed-p99 --dataset D --n N --nq Q --ctor k=v,k=v [--turns 300] [--insertsPerTurn 20] [--quietQueries 3000] [--settleMs 120000]   the p99 cell (C2): the heavy phase of Bench.mixed --p99 1
 *             (cmd mixed-p99; unpaced, as the T13 baselines; no trace file, no GC log, no per-thread allocation: none of them exists in an image)
 *   prep      --dataset D --n N --ctor k=v,k=v --dir DIR       builds the tier (sealEvery in the ctor), checkpoints it to the NEW directory DIR (JVM only, untimed; cmd prep)
 *   cold      --dataset D --n N --nq Q --ctor k=v,k=v --dir DIR --t0Ns EPOCH_NS [--exitAfterFirst 0|1]      the agent-memory cell (C3): open DIR, first query; with exitAfterFirst 1 the row is
 *             written and the process ends; else 2 s idle, then 3 passes of the queries (cmd cold). t_main_ms, t_open_ms, t_first_query_ms are milliseconds from --t0Ns (the wrapper's date +%s%N before exec).
 *   gt        --dataset D --n N --nq Q                          exact top-100 ground truth into the cache (same file name and format as Bench gt; refuses to overwrite)
 *   kernels                                                     one row with the kernel switch, nothing else
 * Columns: the names of the Bench rows where one exists (recall10, p50_us, p99_us, mean_us, build_s, bytes_held_mb, rss_mb, rss_after_build_*, rss_after_sweep_*, rss_hwm_mb, q_p99_us,
 * quiet_pre_p99_us, ins_p99_us, fresh_hit_rate, tier_*, cfg_*). New columns: runtime (jvm or image), arm, rep, gc, heap_flags, heap_max_mb, graalvm, binary_mb, binary_sha256, sources, kernels_vector,
 * kernels_native, kernels_jvm, kernels_lanes, nk_init, kernels_reason, gt_crc32, vmhwm_mb, rss_anon_mb, rss_file_mb, q_above2x_frac, ratio_p99, loop_adds, and for cold the t_*, rss_idle_*, rss_loaded_*.
 */
public final class NBench {
    static final String TAG_DEFAULT = "own-vector-20261107-fix12";
    static final long SEED = 20261107L;
    static final int K = 10;
    static final int GTK = 100;
    static final int GT_MAGIC = 0x47543031; // GT01, as GroundTruth

    static Path dataRoot;
    static Path gtDir;
    static Path resultsDir;

    // ---------------------------------------------------------------- entry

    public static void main(String[] argv) throws Exception {
        final long tMainMs = System.currentTimeMillis(); // first statement: the cold cell measures from the wrapper's clock to here
        if (argv.length == 0) {
            System.err.println("usage: NBench recall|mixed-p99|prep|cold|gt|kernels --key value ... (see the header of NBench.java)");
            System.exit(2);
        }
        final String cmd = argv[0];
        final Map<String, String> a = new HashMap<String, String>();
        for (int i = 1; i + 1 < argv.length; i += 2) a.put(argv[i].startsWith("--") ? argv[i].substring(2) : argv[i], argv[i + 1]);
        dataRoot = Paths.get(env("OWNVEC_DATA", "~/build-scratch/vector-quant-screen/data"));
        gtDir = Paths.get(env("OWNVEC_GT", "~/build-scratch/own-vector-20261107/gt"));
        resultsDir = Paths.get(env("OWNVEC_RESULTS", "~/build-scratch/own-vector-20261107/results-native-rung"));
        if (cmd.equals("recall")) recall(a);
        else if (cmd.equals("mixed-p99")) mixedP99(a);
        else if (cmd.equals("prep")) prep(a);
        else if (cmd.equals("cold")) cold(a, tMainMs);
        else if (cmd.equals("gt")) gt(a);
        else if (cmd.equals("kernels")) {
            final Map<String, Object> k = newRow();
            put(k, "cmd", "kernels", "runtime", inImage() ? "image" : "jvm", "cpus", Runtime.getRuntime().availableProcessors(), "java_version", System.getProperty("java.version"));
            k.putAll(kernelFields());
            emit("kernels", a, k);
        }
        else {
            System.err.println("unknown mode " + cmd);
            System.exit(2);
        }
    }

    // ---------------------------------------------------------------- small helpers

    static String env(String k, String d) {
        final String v = System.getenv(k);
        return v == null || v.isEmpty() ? d : v;
    }

    static int gi(Map<String, String> m, String k, int d) { return m.containsKey(k) ? Integer.parseInt(m.get(k)) : d; }

    static long gl(Map<String, String> m, String k, long d) { return m.containsKey(k) ? Long.parseLong(m.get(k)) : d; }

    static boolean gb(Map<String, String> m, String k, boolean d) { return m.containsKey(k) ? Boolean.parseBoolean(m.get(k)) : d; }

    static Map<String, String> kvs(String s) {
        final Map<String, String> m = new LinkedHashMap<String, String>();
        if (s != null && !s.trim().isEmpty()) {
            for (final String p : s.split(",")) {
                final int e = p.indexOf('=');
                if (e < 0) throw new IllegalArgumentException("not key=value: " + p);
                m.put(p.substring(0, e).trim(), p.substring(e + 1).trim());
            }
        }
        return m;
    }

    static double mb(long b) { return b / 1048576.0; }

    static Object mbOrNull(long b) { return b < 0 ? null : (Object) Double.valueOf(mb(b)); }

    /** percentile of an ASCENDING array of nanoseconds in microseconds: sorted[ceil(p x n) - 1], as Bench.pct */
    static double pct(long[] sorted, double p) { return sorted[Math.max(0, (int) Math.ceil(p * sorted.length) - 1)] / 1e3; }

    static long heapAfterGc() {
        for (int i = 0; i < 3; i++) {
            System.gc();
            try { Thread.sleep(50); } catch (InterruptedException e) { Thread.currentThread().interrupt(); }
        }
        final Runtime r = Runtime.getRuntime();
        return r.totalMemory() - r.freeMemory();
    }

    // ---------------------------------------------------------------- RSS from /proc/self/status (no JMX)

    static final class Rss {
        long total = -1, anon = -1, file = -1, hwm = -1;
    }

    static long kb(String line) {
        final String t = line.substring(line.indexOf(':') + 1).trim();
        final int sp = t.indexOf(' ');
        return Long.parseLong(sp < 0 ? t : t.substring(0, sp)) * 1024L;
    }

    static Rss readRss() {
        final Rss r = new Rss();
        try {
            for (final String l : Files.readAllLines(Paths.get("/proc/self/status"))) {
                if (l.startsWith("VmRSS:")) r.total = kb(l);
                else if (l.startsWith("RssAnon:")) r.anon = kb(l);
                else if (l.startsWith("RssFile:")) r.file = kb(l);
                else if (l.startsWith("VmHWM:")) r.hwm = kb(l);
            }
        } catch (IOException e) {
            System.err.println("WARN /proc/self/status not readable: " + e);
        } catch (RuntimeException e) {
            System.err.println("WARN /proc/self/status not parsable: " + e);
        }
        return r;
    }

    static Rss readRssAfterGc() {
        heapAfterGc();
        return readRss();
    }

    /** prefix_mb, prefix_anon_mb, prefix_file_mb */
    static Object[] rssFields(String prefix, Rss r) {
        return new Object[] {prefix + "_mb", mbOrNull(r.total), prefix + "_anon_mb", mbOrNull(r.anon), prefix + "_file_mb", mbOrNull(r.file)};
    }

    // ---------------------------------------------------------------- rows (one flat JSON line, the writer of Json.row)

    static Map<String, Object> newRow() { return new LinkedHashMap<String, Object>(); }

    static void put(Map<String, Object> m, Object... kv) {
        for (int i = 0; i + 1 < kv.length; i += 2) m.put((String) kv[i], kv[i + 1]);
    }

    static String json(Map<String, Object> m) {
        final StringBuilder sb = new StringBuilder("{");
        boolean first = true;
        for (final Map.Entry<String, Object> e : m.entrySet()) {
            if (!first) sb.append(',');
            first = false;
            sb.append('"').append(e.getKey()).append("\":");
            final Object v = e.getValue();
            if (v == null) sb.append("null");
            else if (v instanceof String) sb.append('"').append(((String) v).replace("\\", "\\\\").replace("\"", "\\\"")).append('"');
            else if (v instanceof Double || v instanceof Float) {
                final double d = ((Number) v).doubleValue();
                sb.append(Double.isFinite(d) ? String.valueOf(Math.round(d * 1e4) / 1e4) : "null");
            } else sb.append(v);
        }
        return sb.append('}').toString();
    }

    static boolean inImage() { return System.getProperty("org.graalvm.nativeimage.imagecode") != null; }

    /** the kernel switch of this process; read AFTER the timed part of a cold run (the first use of Kernels initializes it) */
    static Map<String, Object> kernelFields() {
        final Map<String, Object> m = newRow();
        put(m, "kernels_vector", Kernels.VECTOR, "kernels_native", Kernels.NATIVE_VECTOR, "kernels_jvm", Kernels.JVM_VECTOR,
            "kernels_lanes", Kernels.NATIVE_VECTOR ? NKernels.L : -1, "nk_init", Kernels.NATIVE_VECTOR ? String.valueOf(NKernels.INIT_IMAGECODE) : "n/a",
            "kernels_reason", Kernels.scalarReason == null ? "" : Kernels.scalarReason);
        return m;
    }

    static String header() {
        String model = "unknown";
        final StringBuilder isa = new StringBuilder();
        try {
            for (final String l : Files.readAllLines(Paths.get("/proc/cpuinfo"))) {
                if (l.startsWith("model name")) model = l.substring(l.indexOf(':') + 1).trim();
                if (l.startsWith("flags")) {
                    for (final String f : l.substring(l.indexOf(':') + 1).trim().split(" ")) if (f.equals("avx2") || f.startsWith("avx512") || f.equals("fma")) isa.append(f).append(' ');
                    break;
                }
            }
        } catch (IOException e) { }
        final Map<String, Object> m = newRow();
        put(m, "cmd", "header", "harness", "own-vector-20261107-native-rung", "cpu", model, "isa", isa.length() == 0 ? "no avx2/avx512/fma" : isa.toString().trim(), "kernel", System.getProperty("os.version"),
            "jdk", System.getProperty("java.version"), "runtime", inImage() ? "image" : "jvm", "cpus", Runtime.getRuntime().availableProcessors(), "ts", java.time.Instant.now().toString());
        return json(m);
    }

    static void emit(String cmd, Map<String, String> a, Map<String, Object> row) throws IOException {
        final String line = json(row);
        System.out.println(line);
        final Path f = a.containsKey("results") ? Paths.get(a.get("results")) : resultsDir.resolve(cmd + ".jsonl");
        Files.createDirectories(f.toAbsolutePath().getParent());
        if (!Files.exists(f)) Files.write(f, (header() + "\n").getBytes(StandardCharsets.UTF_8), StandardOpenOption.CREATE, StandardOpenOption.APPEND);
        Files.write(f, (line + "\n").getBytes(StandardCharsets.UTF_8), StandardOpenOption.CREATE, StandardOpenOption.APPEND);
    }

    /** the columns every row of a build cell starts with */
    static Map<String, Object> common(String cmd, Map<String, String> a, Data ds, int n, String ctorStr) {
        final Map<String, Object> m = newRow();
        put(m, "cmd", cmd, "runtime", inImage() ? "image" : "jvm", "arm", a.getOrDefault("arm", ""), "rep", gi(a, "rep", 0), "index", "tier", "ctor", ctorStr, "dataset", ds.name, "n", n, "dim", ds.dim,
            "metric", ds.metric.name(), "jdk", System.getProperty("java.version"), "vm_name", System.getProperty("java.vm.name"), "graalvm", a.getOrDefault("graalvm", ""),
            "cpus", Runtime.getRuntime().availableProcessors(), "ts", java.time.Instant.now().toString(), "harness", a.getOrDefault("tag", TAG_DEFAULT), "sources", a.getOrDefault("sources", ""),
            "gc", a.getOrDefault("gc", ""), "heap_flags", a.getOrDefault("heapFlags", ""), "heap_max_mb", mb(Runtime.getRuntime().maxMemory()),
            "binary_mb", a.containsKey("binaryMb") ? (Object) Double.valueOf(Double.parseDouble(a.get("binaryMb"))) : null, "binary_sha256", a.getOrDefault("binarySha", ""));
        m.putAll(kernelFields());
        return m;
    }

    // ---------------------------------------------------------------- data (the npy files of the harness)

    static final class Data {
        String name;
        Metric metric;
        int dim;
        float[][] base;
        float[][] queries;
    }

    static Path dirOf(String name) {
        if (name.equals("sift128")) return dataRoot.resolve("sift128-100000");
        if (name.equals("dbpedia768")) return dataRoot.resolve("dbpedia-openai3-768-100000");
        throw new IllegalArgumentException("NBench knows the datasets sift128 and dbpedia768, got " + name);
    }

    static Metric metricOf(Path dir) throws IOException {
        final String s = new String(Files.readAllBytes(dir.resolve("meta.json")), StandardCharsets.UTF_8);
        final int i = s.indexOf("\"similarity\"");
        if (i < 0) throw new IOException("no similarity in meta.json");
        final int q1 = s.indexOf('"', s.indexOf(':', i));
        final int q2 = s.indexOf('"', q1 + 1);
        final String v = s.substring(q1 + 1, q2);
        if (v.equals("EUCLIDEAN")) return Metric.L2;
        if (v.equals("COSINE")) return Metric.COSINE;
        if (v.equals("DOT_PRODUCT")) return Metric.DOT;
        throw new IOException("similarity " + v);
    }

    /** {rows, dim, data offset} of a float32 little-endian C-order npy file */
    static long[] npyHeader(FileChannel ch) throws IOException {
        final ByteBuffer b = ByteBuffer.allocate(512).order(ByteOrder.LITTLE_ENDIAN);
        ch.read(b, 0);
        b.flip();
        final int major = b.get(6);
        final int hl = major == 1 ? (b.getShort(8) & 0xffff) : b.getInt(8);
        final int hs = major == 1 ? 10 : 12;
        final byte[] h = new byte[hl];
        b.position(hs);
        b.get(h);
        final String s = new String(h, StandardCharsets.US_ASCII);
        if (!s.contains("'<f4'")) throw new IOException("float32 expected: " + s);
        if (s.contains("'fortran_order': True")) throw new IOException("fortran order: " + s);
        final int lp = s.indexOf('('), rp = s.indexOf(')', lp);
        final String[] sh = s.substring(lp + 1, rp).split(",");
        return new long[] {Long.parseLong(sh[0].trim()), Long.parseLong(sh[1].trim()), hs + hl};
    }

    /** the first `rows` rows (all when rows is 0 or more than the file has) */
    static float[][] npyRows(Path p, int rows) throws IOException {
        try (FileChannel ch = FileChannel.open(p)) {
            final long[] hd = npyHeader(ch);
            final int n = rows <= 0 ? (int) hd[0] : (int) Math.min((long) rows, hd[0]);
            final int dim = (int) hd[1];
            final float[][] out = new float[n][dim];
            final int chunk = 8192;
            final ByteBuffer b = ByteBuffer.allocate(chunk * dim * 4).order(ByteOrder.LITTLE_ENDIAN);
            for (int s = 0; s < n; s += chunk) {
                final int c = Math.min(chunk, n - s);
                b.clear();
                b.limit(c * dim * 4);
                long pos = hd[2] + (long) s * dim * 4L;
                while (b.hasRemaining()) {
                    final int r = ch.read(b, pos);
                    if (r < 0) throw new IOException("short read " + p);
                    pos += r;
                }
                b.flip();
                final java.nio.FloatBuffer fb = b.asFloatBuffer();
                for (int i = 0; i < c; i++) fb.get(out[s + i]);
            }
            return out;
        }
    }

    /** queries always; the first n base rows only when withBase (a cold run needs no base) */
    static Data load(String name, int n, int nq, boolean withBase) throws IOException {
        final Path dir = dirOf(name);
        final Data d = new Data();
        d.name = name;
        d.metric = metricOf(dir);
        d.queries = npyRows(dir.resolve("q.npy"), nq);
        if (withBase) {
            d.base = npyRows(dir.resolve("base.npy"), n);
            if (d.base.length != n) throw new IOException(name + " holds " + d.base.length + " rows, asked " + n);
            d.dim = d.base[0].length;
        } else {
            d.dim = d.queries[0].length;
        }
        return d;
    }

    // ---------------------------------------------------------------- ground truth (the cache of GroundTruth; read, or written by the gt mode)

    static Path gtPath(Data ds, int n) {
        return gtDir.resolve(ds.name + "-n" + n + "-nq" + ds.queries.length + "-" + ds.metric.name().toLowerCase() + "-k" + GTK + ".gt");
    }

    /** [query][rank] = base row, best first; crc[0] = CRC32 of the file bytes (the row column gt_crc32) */
    static int[][] readGt(Data ds, int n, long[] crc) throws IOException {
        final Path f = gtPath(ds, n);
        if (!Files.exists(f)) throw new IOException("no ground truth file " + f + " (run NBench gt, or Bench gt)");
        final byte[] all = Files.readAllBytes(f);
        final CRC32 c = new CRC32();
        c.update(all, 0, all.length);
        crc[0] = c.getValue();
        final ByteBuffer b = ByteBuffer.wrap(all); // DataOutputStream wrote big-endian ints
        if (b.getInt() != GT_MAGIC) throw new IOException("bad magic " + f);
        final int q = b.getInt(), k = b.getInt();
        if (q != ds.queries.length || k != GTK) throw new IOException("shape mismatch " + f);
        final int[][] g = new int[q][k];
        for (int i = 0; i < q; i++) for (int j = 0; j < k; j++) g[i][j] = b.getInt();
        return g;
    }

    static float dot(float[] a, float[] b) {
        float s = 0f;
        for (int i = 0; i < a.length; i++) s += a[i] * b[i];
        return s;
    }

    static float l2sq(float[] a, float[] b) {
        float s = 0f;
        for (int i = 0; i < a.length; i++) {
            final float d = a[i] - b[i];
            s += d * d;
        }
        return s;
    }

    /** exact top-GTK by brute force on one thread (scalar loops), ties to the lower row; same file name and format as GroundTruth */
    static void gt(Map<String, String> a) throws Exception {
        final int n = gi(a, "n", 20000);
        final Data ds = load(a.getOrDefault("dataset", "sift128"), n, gi(a, "nq", 1000), true);
        final Path f = gtPath(ds, n);
        if (Files.exists(f)) throw new IOException("ground truth exists, not overwritten: " + f);
        final long t0 = System.nanoTime();
        final int nq = ds.queries.length;
        final float[] inv = new float[n];
        if (ds.metric == Metric.COSINE) for (int i = 0; i < n; i++) { final float nr = (float) Math.sqrt(dot(ds.base[i], ds.base[i])); inv[i] = nr == 0f ? 0f : 1f / nr; }
        final int[][] g = new int[nq][GTK];
        for (int qi = 0; qi < nq; qi++) {
            final float[] q = ds.queries[qi];
            final float qn = ds.metric == Metric.COSINE ? (float) Math.sqrt(dot(q, q)) : 1f;
            final float qinv = qn == 0f ? 0f : 1f / qn;
            final int[] ids = new int[GTK];
            final float[] sc = new float[GTK];
            int cnt = 0;
            for (int i = 0; i < n; i++) {
                final float s;
                if (ds.metric == Metric.L2) s = -l2sq(q, ds.base[i]);
                else if (ds.metric == Metric.DOT) s = dot(q, ds.base[i]);
                else s = dot(q, ds.base[i]) * inv[i] * qinv;
                if (cnt == GTK && !(s > sc[GTK - 1])) continue;
                int pos = cnt < GTK ? cnt : GTK - 1;
                while (pos > 0 && sc[pos - 1] < s) {
                    if (pos < GTK) { sc[pos] = sc[pos - 1]; ids[pos] = ids[pos - 1]; }
                    pos--;
                }
                sc[pos] = s;
                ids[pos] = i;
                if (cnt < GTK) cnt++;
            }
            if (cnt != GTK) throw new IllegalStateException("fewer than " + GTK + " rows (n " + n + ")");
            g[qi] = ids;
        }
        final ByteBuffer out = ByteBuffer.allocate(12 + nq * GTK * 4);
        out.putInt(GT_MAGIC).putInt(nq).putInt(GTK);
        for (int i = 0; i < nq; i++) for (int j = 0; j < GTK; j++) out.putInt(g[i][j]);
        Files.createDirectories(gtDir);
        final Path tmp = gtDir.resolve(f.getFileName() + ".tmp" + ProcessHandle.current().pid());
        Files.write(tmp, out.array());
        Files.move(tmp, f, StandardCopyOption.ATOMIC_MOVE);
        final Map<String, Object> r = newRow();
        put(r, "cmd", "gt", "dataset", ds.name, "n", n, "nq", nq, "metric", ds.metric.name(), "k", GTK, "seconds", (System.nanoTime() - t0) / 1e9, "file", f.toString());
        emit("gt", a, r);
    }

    static double recallOf(int[][] gt, long[][] returned, int k) {
        long hit = 0;
        for (int qi = 0; qi < returned.length; qi++) {
            for (final long id : returned[qi]) for (int j = 0; j < k; j++) if (gt[qi][j] == id) { hit++; break; }
        }
        return hit / (double) ((long) returned.length * k);
    }

    // ---------------------------------------------------------------- the tier (a Config from the ctor string, no reflection)

    static final Set<String> KNOWN = new HashSet<String>(Arrays.asList("tailLimit", "tailAgeMs", "smallLimit", "maxSegments", "mergeFan", "deadFraction", "mergeRatePerSec", "hardTailFactor",
        "tailQuant", "buildThreads", "splitBeam", "mergeTriggerRatio", "M", "efConstruction", "ef", "efSearch", "alpha", "sq8", "seed", "sealEvery", "noFinalSeal", "mergeAll"));

    static TieredIndex.Config makeConfig(Map<String, String> p) {
        for (final String k : p.keySet()) if (!KNOWN.contains(k)) throw new IllegalArgumentException("NBench does not know the ctor key " + k + " (a knob written must be a knob in force)");
        final TieredIndex.Config d = TieredIndex.Config.defaults();
        final GraphIndex.Params g = d.graph();
        final GraphIndex.Params gp = new GraphIndex.Params(gi(p, "M", g.M()), gi(p, "efConstruction", g.efConstruction()), gi(p, "efSearch", gi(p, "ef", g.efSearch())),
            Float.parseFloat(p.containsKey("alpha") ? p.get("alpha") : String.valueOf(g.alpha())), gb(p, "sq8", g.sq8()), gl(p, "seed", g.seed()));
        final Quant tq = p.containsKey("tailQuant") ? Quant.valueOf(p.get("tailQuant")) : d.tailQuant();
        return new TieredIndex.Config(gi(p, "tailLimit", d.tailLimit()), gl(p, "tailAgeMs", d.tailAgeMs()), gi(p, "smallLimit", d.smallLimit()), gi(p, "maxSegments", d.maxSegments()),
            gi(p, "mergeFan", d.mergeFan()), p.containsKey("deadFraction") ? Double.parseDouble(p.get("deadFraction")) : d.deadFraction(), gi(p, "mergeRatePerSec", d.mergeRatePerSec()),
            gi(p, "hardTailFactor", d.hardTailFactor()), tq, gp, gi(p, "buildThreads", d.buildThreads()), gb(p, "splitBeam", d.splitBeam()),
            p.containsKey("mergeTriggerRatio") ? Double.parseDouble(p.get("mergeTriggerRatio")) : d.mergeTriggerRatio());
    }

    /** cfg_<component> columns: the Config in force (a knob written is not a knob in force) */
    static void cfgFields(Map<String, Object> m, TieredIndex.Config c) {
        put(m, "cfg_tailLimit", c.tailLimit(), "cfg_tailAgeMs", c.tailAgeMs(), "cfg_smallLimit", c.smallLimit(), "cfg_maxSegments", c.maxSegments(), "cfg_mergeFan", c.mergeFan(),
            "cfg_deadFraction", c.deadFraction(), "cfg_mergeRatePerSec", c.mergeRatePerSec(), "cfg_hardTailFactor", c.hardTailFactor(), "cfg_tailQuant", c.tailQuant().toString(),
            "cfg_buildThreads", c.buildThreads(), "cfg_splitBeam", c.splitBeam(), "cfg_mergeTriggerRatio", c.mergeTriggerRatio(), "cfg_M", c.graph().M(), "cfg_efConstruction", c.graph().efConstruction(),
            "cfg_efSearch", c.graph().efSearch());
    }

    static String join(int[] x) {
        final StringBuilder sb = new StringBuilder();
        for (final int v : x) { if (sb.length() > 0) sb.append(';'); sb.append(v); }
        return sb.toString();
    }

    /** tier_<component> columns of the stats record (the scalars and the segment sizes) */
    static void statsFields(Map<String, Object> m, TieredIndex idx) {
        final TieredIndex.Stats s = idx.stats();
        put(m, "tier_seals", s.seals(), "tier_merges", s.merges(), "tier_tailSize", s.tailSize(), "tier_segments", s.segments(), "tier_bytesHeld", s.bytesHeld(), "tier_sealMillis", s.sealMillis(),
            "tier_mergeMillis", s.mergeMillis(), "tier_floorEntries", s.floorEntries(), "tier_failures", s.failures(), "tier_live", s.live(), "tier_backpressureWaits", s.backpressureWaits(),
            "tier_sealedVectors", s.sealedVectors(), "tier_mergedVectors", s.mergedVectors(), "tier_segmentSizes", join(s.segmentSizes()), "tier_adds", s.adds(), "tier_bigMerges", s.bigMerges());
    }

    static final class Built {
        TieredIndex idx;
        Data ds;
        int n;
        String ctorStr;
        Map<String, String> ctor;
        TieredIndex.Config cfg;
        double addS, buildS;
        long held, heapAbs, heapDelta;
        Rss rssBefore, rssAfterBuild;
    }

    /** the build of Bench.buildPhase on a tier: add n rows (a periodic sealNow every sealEvery adds), then build(): sealNow unless noFinalSeal, awaitIdle, mergeNow when mergeAll */
    static Built buildPhase(Map<String, String> a) throws Exception {
        final Built b = new Built();
        b.n = gi(a, "n", 20000);
        b.ds = load(a.getOrDefault("dataset", "sift128"), b.n, gi(a, "nq", 1000), true);
        b.ctorStr = a.getOrDefault("ctor", "");
        b.ctor = kvs(b.ctorStr);
        b.cfg = makeConfig(b.ctor);
        final int sealEvery = gi(b.ctor, "sealEvery", 0);
        final boolean noFinalSeal = gb(b.ctor, "noFinalSeal", false), mergeAll = gb(b.ctor, "mergeAll", false);
        final long h0 = heapAfterGc();
        b.rssBefore = readRss();
        b.idx = new TieredIndex(b.ds.dim, b.ds.metric, b.cfg);
        final long t0 = System.nanoTime();
        int added = 0;
        for (int i = 0; i < b.n; i++) {
            b.idx.add(i, b.ds.base[i]);
            if (sealEvery > 0 && ++added % sealEvery == 0) b.idx.sealNow();
        }
        final long t1 = System.nanoTime();
        if (!noFinalSeal) b.idx.sealNow();
        b.idx.awaitIdle(3_600_000L);
        if (mergeAll) {
            b.idx.mergeNow();
            b.idx.awaitIdle(3_600_000L);
        }
        final long t2 = System.nanoTime();
        b.addS = (t1 - t0) / 1e9;
        b.buildS = (t2 - t1) / 1e9;
        b.heapAbs = heapAfterGc();
        b.heapDelta = b.heapAbs - h0;
        b.rssAfterBuild = readRss();
        b.held = b.idx.bytesHeld();
        if (b.idx.size() != b.n) throw new IllegalStateException("size " + b.idx.size() + " != " + b.n);
        System.err.println("INFO built tier " + b.ctorStr + " n=" + b.n + " dim=" + b.ds.dim + " addS=" + b.addS + " buildS=" + b.buildS + " heapDeltaMB=" + mb(b.heapDelta));
        return b;
    }

    // ---------------------------------------------------------------- C1: the layout cell (Bench recall)

    static void recall(Map<String, String> a) throws Exception {
        final Built b = buildPhase(a);
        final int nq = b.ds.queries.length, passes = gi(a, "passes", 3), warm = gi(a, "warmup", 1);
        final long[] crc = new long[1];
        final int[][] gt = readGt(b.ds, b.n, crc);
        String skey = "", svals = "";
        if (a.containsKey("sweep")) {
            final int e = a.get("sweep").indexOf('=');
            skey = a.get("sweep").substring(0, e);
            svals = a.get("sweep").substring(e + 1);
        }
        if (!skey.isEmpty() && !skey.equals("efSearch")) throw new IllegalArgumentException("NBench sweeps efSearch only, got " + skey);
        final String[] efs = svals.isEmpty() ? new String[] {"100"} : svals.split(":");
        for (final String sv : efs) {
            final int ef = Integer.parseInt(sv);
            final long[][] ret = new long[nq][];
            for (int w = 0; w < warm; w++) for (int q = 0; q < nq; q++) b.idx.search(b.ds.queries[q], K, null, Math.max(K, ef));
            final long[] lat = new long[passes * nq];
            for (int p = 0; p < passes; p++) {
                for (int q = 0; q < nq; q++) {
                    final long t = System.nanoTime();
                    final Hit[] h = b.idx.search(b.ds.queries[q], K, null, Math.max(K, ef));
                    lat[p * nq + q] = System.nanoTime() - t;
                    if (p == 0) {
                        ret[q] = new long[Math.min(K, h.length)];
                        for (int j = 0; j < ret[q].length; j++) ret[q][j] = h[j].id();
                    }
                }
            }
            Arrays.sort(lat);
            final double rec = recallOf(gt, ret, K);
            final Rss rssSweep = readRssAfterGc();
            double sum = 0;
            for (final long x : lat) sum += x;
            final Map<String, Object> r = common("recall", a, b.ds, b.n, b.ctorStr);
            put(r, "sweep_key", "efSearch", "sweep_val", sv, "recall10", rec, "p50_us", pct(lat, 0.5), "p99_us", pct(lat, 0.99), "mean_us", sum / lat.length / 1e3, "nq", nq, "passes", passes,
                "warmup", warm, "build_s", b.addS + b.buildS, "add_s", b.addS, "bytes_held_mb", mb(b.held), "heap_after_gc_mb", mb(b.heapAbs), "heap_delta_mb", mb(b.heapDelta),
                "rss_mb", mbOrNull(b.rssAfterBuild.total), "gt_crc32", crc[0]);
            put(r, rssFields("rss_before_build", b.rssBefore));
            put(r, rssFields("rss_after_build", b.rssAfterBuild));
            put(r, rssFields("rss_after_sweep", rssSweep));
            put(r, "rss_hwm_mb", mbOrNull(rssSweep.hwm), "vmhwm_mb", mbOrNull(rssSweep.hwm));
            cfgFields(r, b.cfg);
            statsFields(r, b.idx);
            emit("recall", a, r);
        }
        b.idx.close();
    }

    // ---------------------------------------------------------------- C2: the p99 cell (Bench.mixed --p99 1, unpaced, no trace)

    static void quietPass(TieredIndex idx, float[][] queries, int n, long[] dur) {
        final int nq = queries.length;
        for (int i = 0; i < n; i++) {
            final long tq = System.nanoTime();
            idx.search(queries[i % nq], K, null);
            dur[i] = System.nanoTime() - tq;
        }
    }

    static void dist(Map<String, Object> m, String prefix, long[] lat) {
        final long[] s = lat.clone();
        Arrays.sort(s);
        final int n = s.length;
        put(m, prefix + "_n", n, prefix + "_p50_us", pct(s, 0.5), prefix + "_p99_us", pct(s, 0.99), prefix + "_p999_us", pct(s, 0.999), prefix + "_max_us", s[n - 1] / 1e3);
    }

    static float[] normalized(float[] v) {
        final float nr = (float) Math.sqrt(dot(v, v));
        final float[] r = v.clone();
        if (nr > 0f) for (int i = 0; i < r.length; i++) r[i] /= nr;
        return r;
    }

    static void mixedP99(Map<String, String> a) throws Exception {
        final int turns = gi(a, "turns", 300), ipt = Math.max(1, gi(a, "insertsPerTurn", 20)), qPerTurn = 4, quietN = Math.max(1, gi(a, "quietQueries", 3000));
        final long settleMs = gl(a, "settleMs", 120_000L);
        final Built b = buildPhase(a);
        final int nq = b.ds.queries.length;
        for (int i = 0; i < Math.min(200, 2 * nq); i++) b.idx.search(b.ds.queries[i % nq], K, null); // warm
        for (int i = 0; i < 1000; i++) b.idx.search(b.ds.queries[i % nq], K, null); // the second warm-up pass of the recall protocol, not timed
        final long[] preDur = new long[quietN];
        quietPass(b.idx, b.ds.queries, quietN, preDur); // the quiet baseline of this process, before any insert
        final Random r = new Random(SEED + 77);
        final long[] ins = new long[turns * ipt], qs = new long[turns * qPerTurn];
        final TieredIndex.Stats s0 = b.idx.stats();
        int fresh = 0, qi = 0, ii = 0;
        final long tAll = System.nanoTime();
        for (int t = 0; t < turns; t++) {
            float[] iv = null;
            long id = -1;
            for (int u = 0; u < ipt; u++) {
                final float[] src = b.ds.base[r.nextInt(b.n)];
                final float[] v = src.clone();
                for (int j = 0; j < v.length; j++) v[j] += 0.02f * (float) r.nextGaussian() * (b.ds.metric == Metric.L2 ? Math.max(1f, Math.abs(src[j])) : 1f / (float) Math.sqrt(v.length));
                iv = b.ds.metric == Metric.COSINE ? normalized(v) : v;
                id = (long) b.n + (long) t * ipt + u;
                final long ti = System.nanoTime();
                b.idx.add(id, iv);
                ins[ii++] = System.nanoTime() - ti;
            }
            for (int j = 0; j < qPerTurn; j++) {
                final float[] q = j == 0 ? iv : b.ds.queries[(t * 3 + j) % nq]; // query 0 of a turn is the vector just inserted (read-your-writes check)
                final long tq = System.nanoTime();
                final Hit[] h = b.idx.search(q, K, null);
                qs[qi++] = System.nanoTime() - tq;
                if (j == 0) for (final Hit x : h) if (x.id() == id) { fresh++; break; }
            }
        }
        final long tEnd = System.nanoTime();
        final TieredIndex.Stats s1 = b.idx.stats(); // the loop's counters at the loop end, before the settle (as the T13 rows)
        final long ts0 = System.nanoTime();
        final boolean settled = b.idx.awaitIdle(settleMs);
        final long settleNs = System.nanoTime() - ts0;
        final long[] postDur = new long[quietN];
        quietPass(b.idx, b.ds.queries, quietN, postDur);
        final Rss rssEnd = readRssAfterGc();
        final long[] loopSorted = qs.clone();
        Arrays.sort(loopSorted);
        final long[] preSorted = preDur.clone();
        Arrays.sort(preSorted);
        final double quietP99 = pct(preSorted, 0.99), loopP99 = pct(loopSorted, 0.99);
        int above = 0;
        for (final long x : qs) if (x / 1e3 > 2.0 * quietP99) above++;
        final long[] insSorted = ins.clone();
        Arrays.sort(insSorted);
        final Map<String, Object> row = common("mixed-p99", a, b.ds, b.n, b.ctorStr);
        put(row, "turns", turns, "inserts_per_turn", ipt, "queries", qs.length, "inserts", ins.length, "q_p50_us", pct(loopSorted, 0.5), "q_p99_us", loopP99, "q_p999_us", pct(loopSorted, 0.999),
            "q_max_us", loopSorted[loopSorted.length - 1] / 1e3, "ins_p50_us", pct(insSorted, 0.5), "ins_p99_us", pct(insSorted, 0.99), "fresh_hit_rate", fresh / (double) turns,
            "loop_s", (tEnd - tAll) / 1e9, "final_size", b.idx.size(), "build_s", b.addS + b.buildS, "bytes_held_mb", mb(b.held), "ratio_p99", loopP99 / quietP99,
            "q_above2x_n", above, "q_above2x_frac", above / (double) qs.length, "loop_adds", s1.adds() - s0.adds(), "loop_seals", s1.seals() - s0.seals(), "loop_merges", s1.merges() - s0.merges(),
            "loop_bigMerges", s1.bigMerges() - s0.bigMerges(), "settle_ms", settleNs / 1e6, "settle_ok", settled, "insert_rate", 0);
        dist(row, "quiet_pre", preDur);
        dist(row, "quiet_post", postDur);
        put(row, rssFields("rss_after_build", b.rssAfterBuild));
        put(row, rssFields("rss_after_loop", rssEnd));
        put(row, "rss_hwm_mb", mbOrNull(rssEnd.hwm), "vmhwm_mb", mbOrNull(rssEnd.hwm));
        cfgFields(row, b.cfg);
        statsFields(row, b.idx);
        emit("mixed-p99", a, row);
        b.idx.close();
    }

    // ---------------------------------------------------------------- C3: prep (JVM) and cold (JVM or image)

    static long dirBytes(Path dir) {
        long sum = 0;
        final java.io.File[] fs = dir.toFile().listFiles();
        if (fs != null) for (final java.io.File f : fs) if (f.isFile()) sum += f.length();
        return sum;
    }

    static void prep(Map<String, String> a) throws Exception {
        final Path dir = Paths.get(a.get("dir"));
        final java.io.File[] ex = dir.toFile().listFiles();
        if (ex != null && ex.length > 0) throw new IOException("prep refuses a non-empty directory: " + dir);
        final Built b = buildPhase(a);
        Files.createDirectories(dir);
        final long t0 = System.nanoTime();
        b.idx.checkpoint(dir);
        final double ckS = (System.nanoTime() - t0) / 1e9;
        final Map<String, Object> r = common("prep", a, b.ds, b.n, b.ctorStr);
        put(r, "build_s", b.addS + b.buildS, "checkpoint_s", ckS, "persisted_bytes", dirBytes(dir), "persisted_mb", mb(dirBytes(dir)), "bytes_held_mb", mb(b.held), "dir", dir.toString());
        cfgFields(r, b.cfg);
        statsFields(r, b.idx);
        emit("prep", a, r);
        b.idx.close();
    }

    static void cold(Map<String, String> a, long tMainMs) throws Exception {
        final Path dir = Paths.get(a.get("dir"));
        final int n = gi(a, "n", 10000);
        final boolean exitAfterFirst = gi(a, "exitAfterFirst", 0) != 0;
        final long t0Ns = gl(a, "t0Ns", 0L);
        final double t0Ms = t0Ns / 1e6;
        final String ctorStr = a.getOrDefault("ctor", "");
        final TieredIndex.Config cfg = makeConfig(kvs(ctorStr));
        final Data ds = load(a.getOrDefault("dataset", "sift128"), n, gi(a, "nq", 1000), false); // queries only
        final int nq = ds.queries.length;
        final long tPre = System.nanoTime();
        final TieredIndex idx = TieredIndex.open(dir, cfg);
        final long tOpenNs = System.nanoTime();
        final long tOpenMs = System.currentTimeMillis();
        final Hit[] h0 = idx.search(ds.queries[0], K, null);
        final long tFirstNs = System.nanoTime();
        final long tFirstMs = System.currentTimeMillis();
        final Rss rssFirst = readRss();
        final Map<String, Object> row = common("cold", a, ds, n, ctorStr);
        put(row, "exit_after_first", exitAfterFirst ? 1 : 0, "t0_ns", t0Ns, "t_main_ms", tMainMs - t0Ms, "t_open_ms", tOpenMs - t0Ms, "t_first_query_ms", tFirstMs - t0Ms, "open_ms", (tOpenNs - tPre) / 1e6,
            "first_query_us", (tFirstNs - tOpenNs) / 1e3, "first_hits", h0.length, "size", idx.size(), "persisted_bytes", dirBytes(dir), "persisted_mb", mb(dirBytes(dir)), "bytes_held_mb", mb(idx.bytesHeld()));
        put(row, rssFields("rss_first", rssFirst));
        cfgFields(row, cfg);
        statsFields(row, idx);
        if (exitAfterFirst) {
            put(row, "rss_hwm_mb", mbOrNull(rssFirst.hwm), "vmhwm_mb", mbOrNull(rssFirst.hwm));
            emit("cold", a, row);
            return; // the process ends here: no close(), the daemon worker dies with the process; the wrapper stamps the exit
        }
        try { Thread.sleep(2000); } catch (InterruptedException e) { Thread.currentThread().interrupt(); }
        final Rss rssIdle = readRss(); // no GC induced: the footprint of an agent process as it sits
        final int passes = gi(a, "passes", 3);
        final long[][] ret = new long[nq][];
        final long[] lat = new long[passes * nq];
        for (int p = 0; p < passes; p++) {
            for (int q = 0; q < nq; q++) {
                final long t = System.nanoTime();
                final Hit[] h = idx.search(ds.queries[q], K, null);
                lat[p * nq + q] = System.nanoTime() - t;
                if (p == 0) {
                    ret[q] = new long[Math.min(K, h.length)];
                    for (int j = 0; j < ret[q].length; j++) ret[q][j] = h[j].id();
                }
            }
        }
        Arrays.sort(lat);
        final Rss rssLoaded = readRss();
        final long[] crc = new long[1];
        final int[][] gt = readGt(ds, n, crc);
        put(row, "recall10", recallOf(gt, ret, K), "p50_us", pct(lat, 0.5), "p99_us", pct(lat, 0.99), "nq", nq, "passes", passes, "gt_crc32", crc[0]);
        put(row, rssFields("rss_idle", rssIdle));
        put(row, rssFields("rss_loaded", rssLoaded));
        put(row, "rss_hwm_mb", mbOrNull(rssLoaded.hwm), "vmhwm_mb", mbOrNull(rssLoaded.hwm));
        emit("cold", a, row);
        idx.close();
    }
}
