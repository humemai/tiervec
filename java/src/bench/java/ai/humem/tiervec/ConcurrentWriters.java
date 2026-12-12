package ai.humem.tiervec;

import java.io.IOException;
import java.lang.management.ManagementFactory;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicLong;
import java.util.concurrent.atomic.AtomicReference;

/**
 * Many writers and many readers on one tier (issue #60: throughput and tail latency of a shared agent memory). Maven does not compile it: it is
 * compiled with the library sources, like {@link ScaleGate}. It is a measurement, not a gate: it has no bar and prints a table of cells.
 *
 * <p>The run loads {@code --n} rows (ids 0 to n-1, the rows of {@code --data} in order) with {@code --load-writers} threads, waits until no seal or
 * merge is due, and then runs cells in a fixed order on the same index. A cell is {@code w} writer threads and {@code r} reader threads for
 * {@code --cell-seconds}. A writer step is one {@code add} of a fresh id (row {@code id mod n} of the data) followed by one {@code delete} of the
 * oldest live id, so the index holds {@code n} live rows after every cell, and every cell ends with a check of that count. A reader is closed loop
 * (the next search starts when the last one ends) or, with {@code --pace} above 0, open loop at that many searches per second per reader, with the
 * latency counted from the scheduled start. The cells are every pair of {@code --writers} and {@code --readers} (closed loop, without the pair
 * 0 and 0), then the pairs of {@code --paced-writers} at {@code --paced-readers} readers and {@code --pace} per reader. Each cell prints one
 * {@code CELL} line and appends one row to {@code results.tsv} in {@code --dir}.
 *
 * <p>Options are {@code --key value} pairs, see {@link #defaults()}. The exit code is 1 when a check fails (an exception, a wrong live count, a
 * malformed answer, an unhealthy tier) and 2 for a wrong option.
 */
public final class ConcurrentWriters {
    private ConcurrentWriters() {}

    static Map<String, String> defaults() {
        Map<String, String> d = new LinkedHashMap<>();
        d.put("data", ""); // required: the rows (InputVectors: a .fbin file or a prefix of one)
        d.put("queries", ""); // required: the query vectors (InputVectors)
        d.put("n", "1000000"); // rows loaded and kept live
        d.put("metric", "dot"); // dot, cosine, or l2
        d.put("dir", ""); // required: an empty or new directory for the index and the results
        d.put("memory-budget-gb", "12"); // HostEnv.memoryBudgetBytes in GiB; the JVM's maximum heap should equal it
        d.put("threads", "0"); // threads of the host's executor and buildThreads; 0 is the library's default
        d.put("load-writers", "4");
        d.put("cell-seconds", "60");
        d.put("writers", "0,1,2,4,8");
        d.put("readers", "0,1,4,8");
        d.put("pace", "100"); // searches per second per reader of the open-loop cells; 0 is no such cells
        d.put("paced-readers", "4");
        d.put("paced-writers", "0,1,2,4,8");
        d.put("k", "10");
        d.put("queries-used", "1000");
        d.put("settle-minutes", "60"); // the longest wait for no seal or merge after the load and after a cell
        d.put("warmup-seconds", "30");
        d.put("host-label", "");
        return d;
    }

    public static void main(String[] args) throws Exception {
        Map<String, String> o = defaults();
        try {
            for (int i = 0; i < args.length; i += 2) {
                if (!args[i].startsWith("--") || !o.containsKey(args[i].substring(2)) || i + 1 >= args.length)
                    throw new IllegalArgumentException("bad option " + args[i] + " (options are --key value pairs: "
                            + defaults().keySet() + ")");
                o.put(args[i].substring(2), args[i + 1]);
            }
            for (String key : List.of("data", "queries", "dir"))
                if (o.get(key).isEmpty()) throw new IllegalArgumentException("--" + key + " is required");
            new Run(o);
        } catch (IllegalArgumentException e) {
            System.err.println(e.getMessage());
            System.exit(2);
        }
        int code;
        try {
            code = new Run(o).go();
        } catch (Throwable e) {
            e.printStackTrace();
            code = 1;
        }
        System.exit(code);
    }

    static int[] ints(String csv) {
        return Arrays.stream(csv.split(","))
                .filter(s -> !s.isBlank())
                .mapToInt(s -> Integer.parseInt(s.trim()))
                .toArray();
    }

    static final class Run {
        final Map<String, String> o;
        final int n, k, cellSeconds, loadWriters;
        final Path dir;
        final InputVectors base;
        final float[][] qs;
        final Metric metric;
        final long budget;
        final int threads;
        final AtomicLong nextId, oldest;
        final List<String> rows = new ArrayList<>();

        Run(Map<String, String> o) throws IOException {
            this.o = o;
            n = Integer.parseInt(o.get("n"));
            k = Integer.parseInt(o.get("k"));
            cellSeconds = Integer.parseInt(o.get("cell-seconds"));
            loadWriters = Integer.parseInt(o.get("load-writers"));
            dir = Path.of(o.get("dir"));
            metric = Metric.valueOf(o.get("metric").toUpperCase());
            budget = (long) (Double.parseDouble(o.get("memory-budget-gb")) * (1L << 30));
            threads = Integer.parseInt(o.get("threads"));
            base = InputVectors.open(o.get("data"));
            if (base.rows < n) throw new IllegalArgumentException("--data holds " + base.rows + " rows, --n is " + n);
            InputVectors q = InputVectors.open(o.get("queries"));
            if (q.dim != base.dim)
                throw new IllegalArgumentException("the queries have dimension " + q.dim + ", the data " + base.dim);
            qs = new float[Math.min(Integer.parseInt(o.get("queries-used")), q.rows)][];
            for (int i = 0; i < qs.length; i++) qs[i] = q.get(i, new float[q.dim]);
            nextId = new AtomicLong(n);
            oldest = new AtomicLong(0);
        }

        static void say(String s) {
            System.out.println(s);
            System.out.flush();
        }

        void healthy(TieredIndex t, String when) {
            if (t.health() != TieredIndex.Health.OK)
                throw new IllegalStateException(
                        "the maintenance is " + t.health() + " " + when + ": " + t.lastError(), t.lastError());
        }

        void settle(TieredIndex t, String when) {
            long start = System.nanoTime(),
                    line = start,
                    limit = Long.parseLong(o.get("settle-minutes")) * 60_000_000_000L;
            while (!t.awaitIdle(1000)) {
                healthy(t, when);
                long now = System.nanoTime();
                if (now - start > limit)
                    throw new IllegalStateException(
                            "the tier was not idle " + when + " within " + o.get("settle-minutes") + " minutes");
                if (now - line > 60_000_000_000L) {
                    line = now;
                    say("WAIT " + when + " " + Bench.stats(t.stats()));
                }
            }
            healthy(t, when);
        }

        int go() throws Exception {
            Files.createDirectories(dir);
            say("RUN data=" + o.get("data") + " n=" + n + " dim=" + base.dim + " metric=" + metric + " budgetGiB="
                    + o.get("memory-budget-gb")
                    + " maxHeapMB=" + Runtime.getRuntime().maxMemory() / 1048576 + " cpus="
                    + Runtime.getRuntime().availableProcessors()
                    + " cellSeconds=" + cellSeconds + " host=" + o.get("host-label") + " jvm="
                    + System.getProperty("java.vm.version"));
            ScaleGate.Host host = new ScaleGate.Host(
                    budget,
                    threads > 0 ? threads : Math.max(1, Runtime.getRuntime().availableProcessors() / 2));
            TieredIndex t = new TieredIndex(base.dim, metric, TieredIndex.Config.defaults(), host);
            t.checkpoint(dir.resolve("index"));

            // load: loadWriters threads take the next row
            say("PHASE load");
            AtomicLong cursor = new AtomicLong();
            AtomicReference<Throwable> error = new AtomicReference<>();
            long t0 = System.nanoTime();
            Thread[] loaders = new Thread[loadWriters];
            for (int w = 0; w < loadWriters; w++) {
                loaders[w] = new Thread(
                        () -> {
                            float[] buf = new float[base.dim];
                            long i;
                            while (error.get() == null && (i = cursor.getAndIncrement()) < n)
                                t.add(i, base.get((int) i, buf));
                        },
                        "load-" + w);
                loaders[w].setUncaughtExceptionHandler((th, e) -> error.set(e));
                loaders[w].start();
            }
            long line = t0;
            for (Thread l : loaders) {
                while (l.isAlive()) {
                    l.join(1000);
                    if (System.nanoTime() - line > 60_000_000_000L) {
                        line = System.nanoTime();
                        say(String.format(
                                "LOAD added=%d seconds=%.0f %s",
                                Math.min(n, cursor.get()), (line - t0) / 1e9, Bench.stats(t.stats())));
                    }
                }
            }
            if (error.get() != null) throw new IllegalStateException("a loader failed", error.get());
            double addS = (System.nanoTime() - t0) / 1e9;
            settle(t, "after the load");
            double settledS = (System.nanoTime() - t0) / 1e9;
            say(String.format(
                    "LOADED rows=%d writers=%d addSeconds=%.1f settledSeconds=%.1f addsPerSecond=%.0f %s",
                    n, loadWriters, addS, settledS, n / addS, Bench.stats(t.stats())));
            layout(t);
            if (t.stats().live() != n)
                throw new IllegalStateException("live " + t.stats().live() + " after the load, expected " + n);

            say("PHASE warmup");
            cell(t, 1, 4, 0, Integer.parseInt(o.get("warmup-seconds")), false);
            settle(t, "after the warm-up");

            say("PHASE cells");
            StringBuilder header = new StringBuilder(
                    "mode\twriters\treaders\tpaceEach\tseconds\twriteStepsPerSec\taddP50Ms\taddP99Ms\taddP999Ms\taddMaxMs\tsearchesPerSec\tsearchP50Ms\tsearchP99Ms\tsearchP999Ms\tsearchMaxMs\tcpuCores\tseals\tmerges\tbackpressureWaits\tsegmentsEnd\twrongAnswers\tsettleSeconds\tgcMillis\n");
            Files.writeString(dir.resolve("results.tsv"), header);
            for (int w : ints(o.get("writers")))
                for (int r : ints(o.get("readers"))) {
                    if (w == 0 && r == 0) continue;
                    record(t, cell(t, w, r, 0, cellSeconds, true));
                }
            int pace = Integer.parseInt(o.get("pace"));
            if (pace > 0)
                for (int w : ints(o.get("paced-writers")))
                    record(t, cell(t, w, Integer.parseInt(o.get("paced-readers")), pace, cellSeconds, true));

            // self check: a live id finds itself (a duplicate vector of an id that is still live may take its place, so
            // this is a share, not a bar)
            long lo = oldest.get(), hi = nextId.get();
            int sample = 1000, hit = 0;
            float[] buf = new float[base.dim];
            for (int i = 0; i < sample; i++) {
                long id = lo + (long) ((hi - lo) * (i + 0.5) / sample);
                Hit[] h = t.search(base.get((int) (id % n), buf), k, null);
                for (Hit x : h)
                    if (x.id() == id) {
                        hit++;
                        break;
                    }
            }
            say(String.format(
                    "SELFCHECK sample=%d foundOwnId=%d share=%.4f liveIdsFrom=%d to=%d",
                    sample, hit, hit / (double) sample, lo, hi - 1));
            say("PEAK vmHWMkB=" + Bench.statusKb("VmHWM") + " rssAnonKB=" + Bench.statusKb("RssAnon") + " bytesHeld="
                    + t.bytesHeld() + " idsUsed=" + hi);
            layout(t);
            return 0;
        }

        void layout(TieredIndex t) {
            Map<String, Long> m = t.metrics();
            say("LAYOUT segments=" + m.get("tiervec.segments") + " segmentsMapped=" + m.get("tiervec.segmentsMapped")
                    + " segmentsSq8=" + m.get("tiervec.segmentsSq8") + " perSegment(rows/hidden/mapped/sq8)="
                    + t.segmentLayouts().stream()
                            .map(l ->
                                    l.rows() + "/" + l.hidden() + "/" + (l.mapped() ? 1 : 0) + "/" + (l.sq8() ? 1 : 0))
                            .collect(java.util.stream.Collectors.joining(",")));
        }

        void record(TieredIndex t, String row) throws IOException {
            Files.writeString(dir.resolve("results.tsv"), row + "\n", java.nio.file.StandardOpenOption.APPEND);
        }

        /** one cell; returns its tsv row (empty text for a warm-up) */
        String cell(TieredIndex t, int w, int r, int pace, int seconds, boolean report) throws Exception {
            AtomicBoolean stop = new AtomicBoolean();
            AtomicReference<Throwable> error = new AtomicReference<>();
            Bench.LongList[] addLat = new Bench.LongList[w], searchLat = new Bench.LongList[r];
            long[] bad = new long[r];
            TieredIndex.Stats s0 = t.stats();
            Bench.Gc gc0 = Bench.Gc.take();
            com.sun.management.OperatingSystemMXBean os =
                    (com.sun.management.OperatingSystemMXBean) ManagementFactory.getOperatingSystemMXBean();
            long cpu0 = os.getProcessCpuTime();
            long start = System.nanoTime();
            long begin = start + 500_000_000L; // every thread is up before the clock starts
            long end = begin + seconds * 1_000_000_000L;
            List<Thread> all = new ArrayList<>();
            for (int i = 0; i < w; i++) {
                int me = i;
                addLat[i] = new Bench.LongList();
                all.add(new Thread(
                        () -> {
                            float[] buf = new float[base.dim];
                            PacedWrites.parkUntil(begin);
                            while (System.nanoTime() < end && error.get() == null) {
                                long id = nextId.getAndIncrement();
                                base.get((int) (id % n), buf);
                                long a = System.nanoTime();
                                t.add(id, buf);
                                addLat[me].add(System.nanoTime() - a);
                                long victim = oldest.getAndIncrement();
                                if (!t.delete(victim))
                                    throw new IllegalStateException(
                                            "delete of the live id " + victim + " said it was not there");
                            }
                        },
                        "writer-" + i));
            }
            for (int i = 0; i < r; i++) {
                int me = i;
                searchLat[i] = new Bench.LongList();
                all.add(new Thread(
                        () -> {
                            long j = me * 7919L;
                            PacedWrites.parkUntil(begin);
                            long scheduled = begin;
                            while (System.nanoTime() < end && error.get() == null) {
                                if (pace > 0) {
                                    PacedWrites.parkUntil(scheduled);
                                    scheduled += 1_000_000_000L / pace;
                                } else {
                                    scheduled = System.nanoTime();
                                }
                                long a = pace > 0 ? scheduled - 1_000_000_000L / pace : scheduled;
                                Hit[] h = t.search(qs[(int) (j++ % qs.length)], k, null);
                                searchLat[me].add(System.nanoTime() - a);
                                if (Bench.malformed(h, k) != null) bad[me]++;
                                for (Hit x : h) if (x.id() < 0 || x.id() >= nextId.get()) bad[me]++;
                            }
                        },
                        "reader-" + i));
            }
            for (Thread th : all) {
                th.setUncaughtExceptionHandler((x, e) -> error.set(e));
                th.start();
            }
            for (Thread th : all) th.join();
            if (error.get() != null) throw new IllegalStateException("a thread failed: " + error.get(), error.get());
            double secs = (System.nanoTime() - begin) / 1e9;
            double cores = (os.getProcessCpuTime() - cpu0) / 1e9 / ((System.nanoTime() - start) / 1e9);
            TieredIndex.Stats s1 = t.stats();
            long settleStart = System.nanoTime();
            settle(t, "after the cell w=" + w + " r=" + r);
            double settleS = (System.nanoTime() - settleStart) / 1e9;
            if (t.stats().live() != n)
                throw new IllegalStateException("live " + t.stats().live() + " after a cell, expected " + n);
            if (!report) return "";
            long[] a = merge(addLat), q = merge(searchLat);
            long wrong = Arrays.stream(bad).sum();
            String mode = pace > 0 ? "paced" : "closed";
            String row = String.format(
                    "%s\t%d\t%d\t%d\t%.1f\t%.0f\t%s\t%s\t%s\t%s\t%.0f\t%s\t%s\t%s\t%s\t%.2f\t%d\t%d\t%d\t%d\t%d\t%.1f\t%d",
                    mode,
                    w,
                    r,
                    pace,
                    secs,
                    a.length / secs,
                    ms(a, .5),
                    ms(a, .99),
                    ms(a, .999),
                    ms(a, 1),
                    q.length / secs,
                    ms(q, .5),
                    ms(q, .99),
                    ms(q, .999),
                    ms(q, 1),
                    cores,
                    s1.seals() - s0.seals(),
                    s1.merges() - s0.merges(),
                    s1.backpressureWaits() - s0.backpressureWaits(),
                    t.stats().segments(),
                    wrong,
                    settleS,
                    Bench.Gc.take().millis() - gc0.millis());
            say("CELL " + row.replace('\t', ' '));
            return row;
        }

        static long[] merge(Bench.LongList[] parts) {
            int total = 0;
            for (Bench.LongList p : parts) total += p.n;
            long[] out = new long[total];
            int at = 0;
            for (Bench.LongList p : parts) {
                System.arraycopy(p.a, 0, out, at, p.n);
                at += p.n;
            }
            Arrays.sort(out);
            return out;
        }

        static String ms(long[] sorted, double p) {
            return sorted.length == 0
                    ? "NA"
                    : String.format("%.3f", (p >= 1 ? sorted[sorted.length - 1] : Bench.pct(sorted, p)) / 1e6);
        }
    }
}
