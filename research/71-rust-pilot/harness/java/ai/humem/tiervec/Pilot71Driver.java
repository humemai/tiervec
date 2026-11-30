package ai.humem.tiervec;

import java.io.IOException;
import java.io.PrintWriter;
import java.io.Reader;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.nio.file.Files;
import java.nio.file.Path;
import java.time.Instant;
import java.util.Properties;
import java.util.concurrent.CountDownLatch;

/**
 * The Java driver of the comparison of issue #71 (research/71-rust-pilot/PLAN.md). The same class runs on the JVM (arm {@code J}) and in a
 * native image (arms {@code N} and {@code O}); {@code rust/examples/pilot71.rs} is the Rust driver (arms {@code R} and {@code Z}) and does the
 * same steps in the same order. The runner ({@code harness/run.py}) starts one fresh process per run and computes every figure from what
 * the drivers write.
 *
 * <pre>
 * Pilot71Driver CELL ANSWERS LATENCIES [--warmup N] [--threads T]
 * </pre>
 *
 * <p>Steps: read {@code cell.properties} and {@code queries.f32}; open {@code CELL/index}; search query 0 and print the wall clock
 * ({@code first_answer_unix_ns}); {@code N} untimed passes over all queries, the first of which gives the answers; the resident memory; one
 * timed pass, one query at a time on this thread, with the time of each query written to {@code LATENCIES} (nanoseconds, one per line); with
 * {@code T > 1}, one more pass on {@code T} threads at once; the peak resident memory. The answers go to {@code ANSWERS}, one line per query,
 * {@code id:scorebits} comma separated. The output is {@code key<TAB>value} lines.
 */
public final class Pilot71Driver {
    private Pilot71Driver() {}

    public static void main(String[] args) throws Exception {
        long started = System.nanoTime();
        Path cell = Path.of(args[0]);
        Path answers = Path.of(args[1]);
        Path latencies = Path.of(args[2]);
        int warmup = 1;
        int threads = 0;
        for (int i = 3; i < args.length; i += 2) {
            switch (args[i]) {
                case "--warmup" -> warmup = Integer.parseInt(args[i + 1]);
                case "--threads" -> threads = Integer.parseInt(args[i + 1]);
                default -> throw new IllegalArgumentException("unknown argument " + args[i]);
            }
        }
        if (warmup < 1) throw new IllegalArgumentException("--warmup is at least 1: the first untimed pass gives the answers");
        Properties p = new Properties();
        try (Reader in = Files.newBufferedReader(cell.resolve("cell.properties"))) {
            p.load(in);
        }
        int dim = Integer.parseInt(p.getProperty("dim"));
        int k = Integer.parseInt(p.getProperty("k"));
        int ef = Integer.parseInt(p.getProperty("ef"));
        float[][] queries = readQueries(cell.resolve("queries.f32"), dim);

        // the same configuration as RustInterop and Pilot71Prepare: no seal, no merge, no compaction, so nothing runs beside the searches. The
        // graph parameters are part of the fingerprint that open checks, so they say whether the segments carry SQ8 codes.
        GraphIndex.Params params = GraphIndex.Params.defaults().withSq8("sq8".equals(p.getProperty("codes")));
        TieredIndex.Config cfg = new TieredIndex.Config(1_000_000, 0L, 0, 100, 4, 2.0, 0, 4, Quant.NONE, params, 1);
        try (TieredIndex t = TieredIndex.open(cell.resolve("index"), cfg)) {
            Hit[] first = t.search(queries[0], k, null, ef);
            Instant firstAt = Instant.now();
            long firstNs = System.nanoTime();
            if (first.length == 0) throw new IllegalStateException("query 0 found nothing");
            if (!t.awaitIdle(60_000)) throw new IllegalStateException("the tier is not idle after the open");
            int segments = t.segmentCount();

            Hit[][] got = new Hit[queries.length][];
            for (int pass = 0; pass < warmup; pass++) {
                for (int qi = 0; qi < queries.length; qi++) {
                    Hit[] h = t.search(queries[qi], k, null, ef);
                    if (pass == 0) got[qi] = h;
                }
            }
            long rss = status("VmRSS:");

            long[] lat = new long[queries.length];
            int mismatch = 0;
            long passStart = System.nanoTime();
            for (int qi = 0; qi < queries.length; qi++) {
                long a = System.nanoTime();
                Hit[] h = t.search(queries[qi], k, null, ef);
                lat[qi] = System.nanoTime() - a;
                if (!same(h, got[qi])) mismatch++;
            }
            long passNs = System.nanoTime() - passStart;

            long manyNs = 0;
            if (threads > 1) {
                CountDownLatch go = new CountDownLatch(1);
                Thread[] ts = new Thread[threads];
                int[] bad = new int[threads];
                for (int w = 0; w < threads; w++) {
                    final int me = w;
                    ts[w] = new Thread(() -> {
                        try {
                            go.await();
                        } catch (InterruptedException e) {
                            throw new IllegalStateException(e);
                        }
                        for (int qi = 0; qi < queries.length; qi++) if (!same(t.search(queries[qi], k, null, ef), got[qi])) bad[me]++;
                    });
                    ts[w].start();
                }
                long a = System.nanoTime();
                go.countDown();
                for (Thread x : ts) x.join();
                manyNs = System.nanoTime() - a;
                for (int b : bad) mismatch += b;
            }
            long peak = status("VmHWM:");

            try (PrintWriter w = new PrintWriter(Files.newBufferedWriter(answers))) {
                for (Hit[] h : got) {
                    StringBuilder b = new StringBuilder();
                    for (int j = 0; j < h.length; j++) {
                        b.append(j == 0 ? "" : ",").append(h[j].id()).append(':').append(Integer.toHexString(Float.floatToRawIntBits(h[j].score())));
                    }
                    w.print(b.append('\n'));
                }
                if (w.checkError()) throw new IOException("could not write " + answers);
            }
            try (PrintWriter w = new PrintWriter(Files.newBufferedWriter(latencies))) {
                for (long x : lat) w.print(x + "\n");
                if (w.checkError()) throw new IOException("could not write " + latencies);
            }
            boolean image = Kernels.IN_IMAGE;
            String[][] out = {
                {"impl", image ? "java-native-image" : "java-jvm"},
                {"java_version", System.getProperty("java.vm.name") + " " + System.getProperty("java.vm.version")},
                {"kernels", Kernels.NATIVE_VECTOR ? "native-vector" : Kernels.JVM_VECTOR ? "jvm-vector" : "scalar"},
                {"lanes", Integer.toString(Kern.lanes())},
                {"first_answer_unix_ns", Long.toString(firstAt.getEpochSecond() * 1_000_000_000L + firstAt.getNano())},
                {"first_answer_in_process_ns", Long.toString(firstNs - started)},
                {"segments", Integer.toString(segments)},
                {"rows", Integer.toString(t.size())},
                {"queries", Integer.toString(queries.length)},
                {"warmup", Integer.toString(warmup)},
                {"rss_kib", Long.toString(rss)},
                {"peak_rss_kib", Long.toString(peak)},
                {"timed_pass_ns", Long.toString(passNs)},
                {"threads", Integer.toString(threads)},
                {"threads_pass_ns", Long.toString(manyNs)},
                {"repeat_mismatch", Integer.toString(mismatch)},
            };
            StringBuilder b = new StringBuilder();
            for (String[] kv : out) b.append(kv[0]).append('\t').append(kv[1]).append('\n');
            System.out.print(b);
            System.out.flush();
        }
    }

    private static boolean same(Hit[] a, Hit[] b) {
        if (a.length != b.length) return false;
        for (int i = 0; i < a.length; i++) {
            if (a[i].id() != b[i].id() || Float.floatToRawIntBits(a[i].score()) != Float.floatToRawIntBits(b[i].score())) return false;
        }
        return true;
    }

    /** a {@code kB} line of /proc/self/status, or -1 where there is none */
    private static long status(String key) {
        try {
            for (String line : Files.readAllLines(Path.of("/proc/self/status"))) {
                if (line.startsWith(key)) return Long.parseLong(line.substring(key.length()).trim().split("\\s+")[0]);
            }
        } catch (IOException | RuntimeException e) {
            return -1;
        }
        return -1;
    }

    private static float[][] readQueries(Path file, int dim) throws IOException {
        byte[] all = Files.readAllBytes(file);
        if (all.length % (dim * 4) != 0) throw new IOException(file + ": " + all.length + " bytes is not a whole number of rows");
        float[][] q = new float[all.length / (dim * 4)][dim];
        for (int i = 0; i < q.length; i++) {
            ByteBuffer.wrap(all, i * dim * 4, dim * 4).order(ByteOrder.LITTLE_ENDIAN).asFloatBuffer().get(q[i]);
        }
        return q;
    }
}
