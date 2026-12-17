package ai.humem.tiervec;

import java.io.IOException;
import java.io.RandomAccessFile;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.HashMap;
import java.util.List;
import java.util.Locale;
import java.util.Map;

/**
 * The Java driver of the timed comparison of the Rust build with the Java build (issue #639, research/639-rust-vs-java/PREREG.md). It does
 * the steps of the Rust driver {@code rust/examples/cmp639.rs} in the same order, with the same arguments, and prints the same JSON lines.
 *
 * <pre>
 * Cmp639 build  --data BASE.bin --n N --metric l2|cosine --codes fp32|sq8 --layout one|four --threads T --reps R [--label L] [--checkpoint DIR]
 * Cmp639 search --index DIR --queries Q.bin --truth T.bin --nq NQ --metric M --efs 10,20,... [--warm 3] [--ef0 100] [--dump-ef E --dump FILE]
 * Cmp639 churn  --index DIR --data BASE.bin --n N --codes C --ops M --seed S --metric M [--label L]
 * </pre>
 *
 * <p>The Java driver writes the sealed index directories that both read ({@code --checkpoint}, rep 0 of {@code build}). Before the memory is read
 * after the warm passes, {@code System.gc()} runs, so that the figure is the set that the process holds and not the garbage it has not collected.
 */
public final class Cmp639 {

    private Cmp639() {}

    public static void main(String[] args) throws Exception {
        if (args.length < 1) throw new IllegalArgumentException("usage: see the class comment");
        Map<String, String> o = new HashMap<>();
        for (int i = 1; i < args.length; i += 2) {
            if (!args[i].startsWith("--") || i + 1 >= args.length) throw new IllegalArgumentException("flags are --name value");
            o.put(args[i].substring(2), args[i + 1]);
        }
        switch (args[0]) {
            case "build" -> build(o);
            case "search" -> search(o);
            case "churn" -> churn(o);
            default -> throw new IllegalArgumentException("the command is build, search, or churn");
        }
    }

    private static String need(Map<String, String> o, String k) {
        String v = o.get(k);
        if (v == null) throw new IllegalArgumentException("--" + k + " is missing");
        return v;
    }

    private static Metric metricOf(String s) {
        return switch (s) {
            case "l2" -> Metric.L2;
            case "cosine" -> Metric.COSINE;
            default -> throw new IllegalArgumentException("metric is l2 or cosine");
        };
    }

    private static void say(String fmt, Object... a) {
        System.out.println(String.format(Locale.ROOT, fmt, a));
        System.out.flush();
    }

    /** a {@code .bin} file of the benchmark data: u32 rows, u32 dimension, then float32 rows */
    private static final class Bin implements AutoCloseable {

        final RandomAccessFile f;
        final int n, d;

        Bin(String path) throws IOException {
            f = new RandomAccessFile(path, "r");
            ByteBuffer h = ByteBuffer.allocate(8).order(ByteOrder.LITTLE_ENDIAN);
            f.getChannel().read(h, 0);
            n = h.getInt(0);
            d = h.getInt(4);
        }

        /** rows from..from+count (wrapping at the end of the file) */
        float[][] rows(long from, int count) throws IOException {
            float[][] out = new float[count][d];
            ByteBuffer b = ByteBuffer.allocate(d * 4).order(ByteOrder.LITTLE_ENDIAN);
            for (int j = 0; j < count; j++) {
                b.clear();
                long at = 8L + ((from + j) % n) * d * 4L;
                while (b.hasRemaining()) if (f.getChannel().read(b, at + b.position()) < 0) throw new IOException("short file");
                b.flip().asFloatBuffer().get(out[j]);
            }
            return out;
        }

        @Override
        public void close() throws IOException {
            f.close();
        }
    }

    private static long status(String key) {
        try {
            for (String l : Files.readAllLines(Path.of("/proc/self/status")))
                if (l.startsWith(key)) return Long.parseLong(l.substring(key.length()).trim().split("\\s+")[0]);
        } catch (IOException | RuntimeException ignored) {
            // falls through
        }
        return -1;
    }

    /** the nearest-rank percentile of a sorted array, in microseconds */
    private static double pct(long[] sorted, double p) {
        if (sorted.length == 0) return 0;
        int rank = (int) Math.max(1, Math.ceil((p / 100.0) * sorted.length));
        return sorted[Math.min(rank, sorted.length) - 1] / 1000.0;
    }

    private static double ms(long ns) {
        return ns / 1e6;
    }

    /** the settings of a tier that holds all its rows in the tail until sealNow (as Pilot71Prepare layout one); the Rust driver has the same line */
    private static TieredIndex.Config buildConfig(int n, String codes, int threads) {
        GraphIndex.Params params = GraphIndex.Params.defaults().withSq8(codes.equals("sq8"));
        int t = threads > 0 ? threads : TieredIndex.Config.defaults().buildThreads();
        return new TieredIndex.Config(Math.max(1_000_000, n + 1), 0L, 0, 100, 4, 2.0, 0, 4, Quant.NONE, params, t);
    }

    private static void build(Map<String, String> o) throws Exception {
        int n = Integer.parseInt(need(o, "n"));
        Metric metric = metricOf(need(o, "metric"));
        String codes = need(o, "codes"),
            layout = need(o, "layout"),
            label = o.getOrDefault("label", "");
        int threads = Integer.parseInt(o.getOrDefault("threads", "0"));
        int reps = Integer.parseInt(o.getOrDefault("reps", "1"));
        int parts = switch (layout) {
            case "one" -> 1;
            case "four" -> 4;
            default -> throw new IllegalArgumentException("layout is one or four");
        };
        try (Bin bin = new Bin(need(o, "data"))) {
            if (n % parts != 0 || n > bin.n) throw new IllegalArgumentException("n is not a multiple of the parts, or the file has fewer rows");
            TieredIndex.Config cfg = buildConfig(n, codes, threads);
            for (int rep = 0; rep < reps; rep++) {
                try (TieredIndex t = new TieredIndex(bin.d, metric, cfg)) {
                    long add = 0,
                        seal = 0;
                    long wall = System.nanoTime();
                    int per = n / parts;
                    for (int p = 0; p < parts; p++) {
                        for (int done = 0; done < per; ) {
                            int take = Math.min(10_000, per - done);
                            float[][] rows = bin.rows((long) p * per + done, take); // read before the clock
                            long a = System.nanoTime();
                            for (int j = 0; j < take; j++) t.add((long) p * per + done + j, rows[j]);
                            add += System.nanoTime() - a;
                            done += take;
                        }
                        long a = System.nanoTime();
                        t.sealNow();
                        if (!t.awaitIdle(3_600_000)) throw new IllegalStateException("the seal did not finish");
                        seal += System.nanoTime() - a;
                    }
                    int before = t.segmentCount();
                    long a = System.nanoTime();
                    if (parts > 1) {
                        t.mergeNow();
                        if (!t.awaitIdle(3_600_000)) throw new IllegalStateException("the merge did not finish");
                    }
                    long merge = System.nanoTime() - a;
                    long total = System.nanoTime() - wall;
                    double ck = 0;
                    if (rep == 0 && o.containsKey("checkpoint")) {
                        a = System.nanoTime();
                        t.checkpoint(Path.of(o.get("checkpoint")));
                        ck = ms(System.nanoTime() - a);
                    }
                    say(
                        "{\"kind\":\"build\",\"impl\":\"java\",\"label\":\"%s\",\"n\":%d,\"codes\":\"%s\",\"layout\":\"%s\",\"threads\":%d,\"rep\":%d,\"add_ms\":%.1f,\"seal_ms\":%.1f,\"merge_ms\":%.1f,\"total_ms\":%.1f,\"segments_before_merge\":%d,\"segments\":%d,\"size\":%d,\"checkpoint_ms\":%.1f}",
                        label,
                        n,
                        codes,
                        layout,
                        cfg.buildThreads(),
                        rep,
                        ms(add),
                        ms(seal),
                        ms(merge),
                        ms(total),
                        before,
                        t.segmentCount(),
                        t.size(),
                        ck
                    );
                }
            }
        }
    }

    private static int[][] readTruth(String path, int nq, int k) throws IOException {
        ByteBuffer b = ByteBuffer.wrap(Files.readAllBytes(Path.of(path))).order(ByteOrder.LITTLE_ENDIAN);
        int tq = b.getInt(0),
            tk = b.getInt(4);
        if (tq < nq || tk < k) throw new IllegalArgumentException("the truth file has fewer queries or a smaller k");
        int[][] t = new int[nq][k];
        for (int q = 0; q < nq; q++) for (int j = 0; j < k; j++) t[q][j] = b.getInt(8 + (q * tk + j) * 4) - 1; // the truth tool of bench/vec1 writes the row index + 1
        return t;
    }

    private static void search(Map<String, String> o) throws Exception {
        int nq = Integer.parseInt(need(o, "nq")),
            k = 10;
        List<Integer> efs = new ArrayList<>();
        for (String s : need(o, "efs").split(",")) efs.add(Integer.parseInt(s));
        int warm = Integer.parseInt(o.getOrDefault("warm", "3"));
        int ef0 = Integer.parseInt(o.getOrDefault("ef0", "100"));
        String label = o.getOrDefault("label", "");
        metricOf(need(o, "metric"));
        float[][] queries;
        try (Bin qb = new Bin(need(o, "queries"))) {
            queries = qb.rows(0, nq);
        }
        int[][] truth = readTruth(need(o, "truth"), nq, k);
        // the segment files say their own codes; the settings only keep the tier from sealing or merging by itself
        TieredIndex.Config cfg = new TieredIndex.Config(1_000_000, 0L, 0, 100, 4, 2.0, 0, 4, Quant.NONE, GraphIndex.Params.defaults(), 1);

        long rss0 = status("VmRSS:");
        long a = System.nanoTime();
        try (TieredIndex t = TieredIndex.open(Path.of(need(o, "index")), cfg)) {
            double openMs = ms(System.nanoTime() - a);
            if (!t.awaitIdle(60_000)) throw new IllegalStateException("the tier is not idle after the open");
            int rows = t.size();
            a = System.nanoTime();
            Hit[] first = t.search(queries[0], k, null, ef0);
            double firstUs = (System.nanoTime() - a) / 1000.0;
            if (first.length == 0) throw new IllegalStateException("query 0 found nothing");
            a = System.nanoTime();
            for (int q = 1; q < Math.min(nq, 100); q++) t.search(queries[q], k, null, ef0);
            double first100 = ms(System.nanoTime() - a) + firstUs / 1000.0;
            long rss1 = status("VmRSS:");
            for (int w = 0; w < warm; w++) for (float[] q : queries) t.search(q, k, null, ef0);
            System.gc();
            long rss2 = status("VmRSS:");
            Runtime rt = Runtime.getRuntime();
            say(
                "{\"kind\":\"open\",\"impl\":\"java\",\"label\":\"%s\",\"rows\":%d,\"segments\":%d,\"open_ms\":%.2f,\"first_query_us\":%.1f,\"first100_ms\":%.2f,\"rss_before_open_kib\":%d,\"rss_after_open_kib\":%d,\"rss_after_warm_kib\":%d,\"rss_anon_kib\":%d,\"rss_file_kib\":%d,\"peak_rss_kib\":%d,\"bytes_per_row\":%.1f,\"heap_used_kib\":%d}",
                label,
                rows,
                t.segmentCount(),
                openMs,
                firstUs,
                first100,
                rss0,
                rss1,
                rss2,
                status("RssAnon:"),
                status("RssFile:"),
                status("VmHWM:"),
                ((rss2 - rss0) * 1024.0) / rows,
                (rt.totalMemory() - rt.freeMemory()) / 1024
            );
            for (int ef : efs) {
                for (float[] q : queries) t.search(q, k, null, ef); // one untimed pass at this beam
                long[] lat = new long[nq];
                Hit[][] answers = new Hit[nq][];
                long pass = System.nanoTime();
                for (int q = 0; q < nq; q++) {
                    long s = System.nanoTime();
                    answers[q] = t.search(queries[q], k, null, ef);
                    lat[q] = System.nanoTime() - s;
                }
                double passS = (System.nanoTime() - pass) / 1e9;
                long hit = 0;
                StringBuilder dump = new StringBuilder();
                boolean dumping = String.valueOf(ef).equals(o.get("dump-ef"));
                for (int q = 0; q < nq; q++) {
                    int[] want = truth[q];
                    for (Hit h : answers[q]) for (int w : want) if (h.id() == (w & 0xFFFFFFFFL)) hit++;
                    if (dumping) {
                        for (int j = 0; j < answers[q].length; j++) dump.append(j == 0 ? "" : ",")
                            .append(answers[q][j].id())
                            .append(':')
                            .append(Integer.toHexString(Float.floatToRawIntBits(answers[q][j].score())));
                        dump.append('\n');
                    }
                }
                if (dumping && o.containsKey("dump")) Files.writeString(Path.of(o.get("dump")), dump.toString());
                Arrays.sort(lat);
                long sum = 0;
                for (long l : lat) sum += l;
                say(
                    "{\"kind\":\"sweep\",\"impl\":\"java\",\"label\":\"%s\",\"ef\":%d,\"recall\":%.5f,\"p50_us\":%.1f,\"p99_us\":%.1f,\"mean_us\":%.1f,\"qps1\":%.1f,\"queries\":%d}",
                    label,
                    ef,
                    hit / (double) (nq * k),
                    pct(lat, 50),
                    pct(lat, 99),
                    sum / (double) nq / 1000.0,
                    nq / passS,
                    nq
                );
            }
        }
    }

    /** the same generator in the Rust driver (Rng in cmp639.rs) */
    private static long state;

    private static long next() {
        state += 0x9E3779B97F4A7C15L;
        long z = state;
        z = (z ^ (z >>> 30)) * 0xBF58476D1CE4E5B9L;
        z = (z ^ (z >>> 27)) * 0x94D049BB133111EBL;
        return z ^ (z >>> 31);
    }

    private static void churn(Map<String, String> o) throws Exception {
        int n = Integer.parseInt(need(o, "n")),
            ops = Integer.parseInt(need(o, "ops"));
        state = Long.parseLong(o.getOrDefault("seed", "1"));
        String codes = need(o, "codes"),
            label = o.getOrDefault("label", "");
        metricOf(need(o, "metric"));
        TieredIndex.Config cfg = TieredIndex.Config.defaults().withGraph(GraphIndex.Params.defaults().withSq8(codes.equals("sq8"))); // library defaults
        try (Bin bin = new Bin(need(o, "data")); TieredIndex t = TieredIndex.open(Path.of(need(o, "index")), cfg)) {
            if (!t.awaitIdle(600_000)) throw new IllegalStateException("the tier is not idle after the open");
            int size0 = t.size();
            // the plan: 40 percent adds of a new id, 40 percent replacements of a live id, 20 percent deletes of a live id
            long[] live = new long[n + ops];
            int liveN = n;
            for (int i = 0; i < n; i++) live[i] = i;
            long nextId = n;
            byte[] kinds = new byte[ops];
            long[] ids = new long[ops];
            for (int j = 0; j < ops; j++) {
                int kind = (int) Long.remainderUnsigned(next(), 10);
                if (kind < 4) {
                    kinds[j] = 0;
                    ids[j] = nextId;
                    live[liveN++] = nextId++;
                } else if (kind < 8) {
                    kinds[j] = 1;
                    ids[j] = live[(int) Long.remainderUnsigned(next(), liveN)];
                } else {
                    kinds[j] = 2;
                    int at = (int) Long.remainderUnsigned(next(), liveN);
                    ids[j] = live[at];
                    live[at] = live[--liveN]; // swap_remove
                }
            }
            float[][] vecs = new float[ops][];
            for (int j = 0; j < ops; j++) if (kinds[j] < 2) vecs[j] = bin.rows((long) n + j, 1)[0];
            long[][] lat = new long[3][ops];
            int[] cnt = new int[3];
            int deletedLive = 0;
            long wall = System.nanoTime();
            for (int j = 0; j < ops; j++) {
                long s = System.nanoTime();
                if (kinds[j] < 2) t.add(ids[j], vecs[j]);
                else if (t.delete(ids[j])) deletedLive++;
                lat[kinds[j]][cnt[kinds[j]]++] = System.nanoTime() - s;
            }
            long window = System.nanoTime() - wall;
            long d0 = System.nanoTime();
            boolean idle = t.awaitIdle(3_600_000);
            long drain = System.nanoTime() - d0;
            double[] p50 = new double[3],
                p99 = new double[3];
            for (int c = 0; c < 3; c++) {
                long[] l = Arrays.copyOf(lat[c], cnt[c]);
                Arrays.sort(l);
                p50[c] = pct(l, 50);
                p99[c] = pct(l, 99);
            }
            say(
                "{\"kind\":\"churn\",\"impl\":\"java\",\"label\":\"%s\",\"ops\":%d,\"adds\":%d,\"replaces\":%d,\"deletes\":%d,\"deleted_live\":%d,\"window_ms\":%.1f,\"drain_ms\":%.1f,\"idle\":%b,\"ops_per_s\":%.1f,\"add_p50_us\":%.1f,\"add_p99_us\":%.1f,\"replace_p50_us\":%.1f,\"replace_p99_us\":%.1f,\"delete_p50_us\":%.1f,\"delete_p99_us\":%.1f,\"expected_live\":%d,\"size\":%d,\"size_before\":%d,\"segments\":%d,\"rss_kib\":%d}",
                label,
                ops,
                cnt[0],
                cnt[1],
                cnt[2],
                deletedLive,
                ms(window),
                ms(drain),
                idle,
                ops / ((window + drain) / 1e9),
                p50[0],
                p99[0],
                p50[1],
                p99[1],
                p50[2],
                p99[2],
                liveN,
                t.size(),
                size0,
                t.segmentCount(),
                status("VmRSS:")
            );
        }
    }
}
