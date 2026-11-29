package ai.humem.tiervec;

import java.io.PrintWriter;
import java.lang.management.ManagementFactory;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.AbstractList;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.BitSet;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.SplittableRandom;
import java.util.TreeMap;
import java.util.TreeSet;
import java.util.concurrent.atomic.AtomicLong;
import java.util.concurrent.locks.LockSupport;
import java.util.zip.GZIPOutputStream;

/**
 * tv217m: the A/B of tiervec#217 (seal the tail beside a running merge). It uses only the public API of the library, so the same source
 * compiles against main and against the pull request. Compiled with the library sources and Bench, MergeGenerations and RealData.
 *
 * <p>--mode stream: build the base, warm up, then one paced writer adds --inserts rows at --rate per second while one searcher runs at
 * --search-rate per second. Every add and every search is recorded. After the stream the recall of every search is computed against the exact
 * answers over the rows that were in the index when the search started.
 *
 * <p>--mode layout: search latency and recall of fixed layouts: the base segment, k extra sealed segments of 4,000 rows, and a tail.
 */
public final class SealAB {
    private SealAB() {}

    static Map<String, String> defaults() {
        Map<String, String> d = new LinkedHashMap<>();
        d.put("mode", "stream");
        d.put("data", "");
        d.put("base", "200000");
        d.put("inserts", "60000");
        d.put("rate", "400");
        d.put("search-rate", "100");
        d.put("idle-seconds", "10");
        d.put("delete-fraction", "0");      // this share of the base is deleted in one go right before the stream
        d.put("seed", "42");
        d.put("queries", "1000");
        d.put("k", "10");
        d.put("ef", "100");
        d.put("targets", "0.95,0.99");
        d.put("ef-grid", "10,12,14,16,18,20,23,26,30,35,40,46,53,60,70,80,92,106,122,140,160,185,212,245,280,320,370,425,490,560,640,800,1000");
        d.put("reps", "3");
        d.put("max-segments", "8");
        d.put("merge-fan", "4");
        d.put("merge-trigger-ratio", "0");
        d.put("split-beam", "false");
        d.put("build-threads", "4");
        d.put("warmup", "true");
        d.put("cool-to", "0");             // wait after the first build until the package is at most this warm (C); 0: no wait
        d.put("cool-cap", "120");          // seconds, the longest such wait
        d.put("layouts", "0:8000,0:4000,1:4000,2:4000,4:4000,8:4000"); // extra segments : tail rows
        d.put("host-label", "");
        d.put("repo", ".");
        d.put("build-label", "");
        d.put("out", "");
        d.put("dump", "");
        return d;
    }

    public static void main(String[] args) throws Exception {
        Map<String, String> o = defaults();
        for (int i = 0; i < args.length; i += 2) {
            if (!args[i].startsWith("--") || !o.containsKey(args[i].substring(2)) || i + 1 >= args.length) {
                System.err.println("bad option " + args[i]);
                System.exit(2);
            }
            o.put(args[i].substring(2), args[i + 1]);
        }
        System.exit(new Run(o).go());
    }

    static void parkUntil(long deadline) {
        long left;
        while ((left = deadline - System.nanoTime()) > 0) LockSupport.parkNanos(left);
    }

    /** the cores this process may use */
    static int[] allowedCpus() {
        List<Integer> out = new ArrayList<>();
        for (String l : Bench.readLines("/proc/self/status")) {
            if (!l.startsWith("Cpus_allowed_list:")) continue;
            for (String part : l.substring(18).trim().split(",")) {
                String[] ab = part.split("-");
                for (int c = Integer.parseInt(ab[0]); c <= Integer.parseInt(ab[ab.length - 1]); c++) out.add(c);
            }
        }
        return out.stream().mapToInt(Integer::intValue).toArray();
    }

    /** busy ticks (user, nice, system, irq, softirq, steal) of these cores */
    static long busyTicks(int[] cpus) {
        BitSet want = new BitSet();
        for (int c : cpus) want.set(c);
        long sum = 0;
        for (String l : Bench.readLines("/proc/stat")) {
            if (!l.startsWith("cpu") || l.startsWith("cpu ")) continue;
            String[] f = l.split("\\s+");
            if (!want.get(Integer.parseInt(f[0].substring(3)))) continue;
            sum += Long.parseLong(f[1]) + Long.parseLong(f[2]) + Long.parseLong(f[3]) + Long.parseLong(f[6]) + Long.parseLong(f[7]) + Long.parseLong(f[8]);
        }
        return sum;
    }

    static long readLong(String path) {
        try {
            return Long.parseLong(Files.readString(Path.of(path)).trim());
        } catch (Exception e) {
            return -1;
        }
    }

    static String pkgTempPath() {
        for (int i = 0; i < 64; i++) {
            try {
                if (Files.readString(Path.of("/sys/class/thermal/thermal_zone" + i + "/type")).trim().equals("x86_pkg_temp"))
                    return "/sys/class/thermal/thermal_zone" + i + "/temp";
            } catch (Exception e) {
                // no such zone
            }
        }
        return "";
    }

    /** the state of the machine at one moment, to say what else used the cores of a phase */
    record Host(long nanos, long busy, long ownCpuNanos, long throttleMs, long tempMilliC) {
        static Host take(int[] cpus, String temp) {
            var os = (com.sun.management.OperatingSystemMXBean) ManagementFactory.getOperatingSystemMXBean();
            return new Host(System.nanoTime(), busyTicks(cpus), os.getProcessCpuTime(),
                    readLong("/sys/devices/system/cpu/cpu" + cpus[0] + "/thermal_throttle/package_throttle_total_time_ms"), readLong(temp));
        }

        /** USER_HZ is 100 on Linux */
        String since(Host a) {
            double wall = (nanos - a.nanos) / 1e9;
            double foreign = ((busy - a.busy) / 100.0 - (ownCpuNanos - a.ownCpuNanos) / 1e9) / wall;
            return Bench.f("wallSeconds=%.1f ownCores=%.2f foreignCores=%.2f throttleMs=%d startC=%d endC=%d", wall, (ownCpuNanos - a.ownCpuNanos) / 1e9 / wall,
                    foreign, throttleMs - a.throttleMs, a.tempMilliC / 1000, tempMilliC / 1000);
        }
    }

    private static final class Run {
        final Map<String, String> o;
        final List<String> failures = new ArrayList<>();
        RealData real;
        Metric metric;
        Bench.Out out;
        MergeGenerations.Rows data;
        float[][] qs;
        int base, inserts, rows, nq, k, ef;

        Run(Map<String, String> o) {
            this.o = o;
        }

        int num(String key) {
            return Integer.parseInt(o.get(key));
        }

        double dbl(String key) {
            return Double.parseDouble(o.get(key));
        }

        void check(boolean ok, String why) {
            if (!ok) {
                failures.add(why);
                out.line("FAIL " + why);
            }
        }

        int go() throws Exception {
            out = new Bench.Out(o.get("out"));
            long t0 = System.nanoTime();
            TieredIndex tier = null;
            try {
                real = RealData.open(Path.of(o.get("data")));
                metric = real.metric();
                base = num("base");
                inserts = num("inserts");
                nq = num("queries");
                k = num("k");
                ef = num("ef");
                boolean layout = o.get("mode").equals("layout");
                if (layout) {
                    inserts = 0;
                    for (String s : o.get("layouts").split(",")) {
                        String[] p = s.split(":");
                        inserts = Math.max(inserts, Integer.parseInt(p[0]) * 4000 + Integer.parseInt(p[1]));
                    }
                }
                rows = base + inserts;
                if (rows > real.count) throw new IllegalArgumentException("the run needs " + rows + " rows, the data set holds " + real.count);
                out.line("TV217M-RESULT format=1 mode=" + o.get("mode") + " build=" + o.get("build-label"));
                MergeGenerations.machine(out, o, real);
                int[] order = MergeGenerations.drawOrder(real.count, rows, Long.parseLong(o.get("seed")));
                data = MergeGenerations.Rows.read(real.dir.resolve(RealData.VECTORS), order, real.dim, metric == Metric.COSINE);
                qs = real.readQueries(nq);
                if (o.get("warmup").equals("true")) warmup();
                if (layout) layouts();
                else {
                    tier = newTier(config(num("max-segments"), num("merge-fan"), dbl("merge-trigger-ratio"), Boolean.parseBoolean(o.get("split-beam"))));
                }
                if (tier != null) stream(tier);
                out.line(Bench.f("MEMORY rssPeakMB=%.0f", Bench.statusKb("VmHWM") / 1024.0));
            } catch (Throwable e) {
                check(false, "exception: " + e);
                e.printStackTrace();
            } finally {
                if (tier != null) tier.close();
            }
            out.line(Bench.f("TV217M-SUMMARY status=%s failures=%d wallSeconds=%.1f", failures.isEmpty() ? "OK" : "FAIL", failures.size(), (System.nanoTime() - t0) / 1e9));
            out.line("TV217M-END");
            out.close();
            return failures.isEmpty() ? 0 : 1;
        }

        /** a build heats the package, and a phase that starts hot throttles: wait for it to cool, up to a cap */
        void cool() {
            int target = num("cool-to");
            String path = pkgTempPath();
            if (target <= 0 || path.isEmpty()) return;
            long t0 = System.nanoTime(), cap = num("cool-cap") * 1_000_000_000L;
            while (readLong(path) / 1000 > target && System.nanoTime() - t0 < cap) parkUntil(System.nanoTime() + 1_000_000_000L);
            out.line(Bench.f("COOL seconds=%.0f tempC=%d", (System.nanoTime() - t0) / 1e9, readLong(path) / 1000));
        }

        TieredIndex.Config config(int maxSegments, int mergeFan, double ratio, boolean split) {
            GraphIndex.Params gp0 = GraphIndex.Params.defaults();
            GraphIndex.Params gp = new GraphIndex.Params(gp0.M(), gp0.efConstruction(), ef, gp0.alpha(), false, gp0.seed());
            TieredIndex.Config d = TieredIndex.Config.defaults();
            // tailAgeMs 0: the tail is never sealed by age, as in PacedWrites. Everything else not named here is the default of the library.
            return new TieredIndex.Config(d.tailLimit(), 0L, d.smallLimit(), maxSegments, mergeFan, d.deadFraction(), d.mergeRatePerSec(), d.hardTailFactor(),
                    Quant.NONE, gp, num("build-threads"), split, ratio, TieredIndex.MergeMode.REBUILD);
        }

        TieredIndex newTier(TieredIndex.Config cfg) {
            out.line("CONFIG " + cfg);
            return new TieredIndex(real.dim, metric, cfg);
        }

        void rebuild(TieredIndex tier, int n) {
            List<TieredIndex.IdVector> src = new AbstractList<>() {
                @Override
                public TieredIndex.IdVector get(int i) {
                    return new TieredIndex.IdVector(i, data.row(i));
                }

                @Override
                public int size() {
                    return n;
                }
            };
            long t0 = System.nanoTime();
            tier.rebuildFrom(src);
            out.line(Bench.f("BASE rows=%d seconds=%.3f segments=%d", n, (System.nanoTime() - t0) / 1e9, tier.segmentCount()));
        }

        /** a small throwaway tier that seals, merges and searches, so the paths of both builds are compiled before anything is timed */
        void warmup() throws Exception {
            long t0 = System.nanoTime();
            for (boolean split : new boolean[] {false, true}) {
                try (TieredIndex w = new TieredIndex(real.dim, metric, config(2, 2, 0.10, split))) {
                    int n = Math.min(10_000, base);
                    rebuild(w, n);
                    int adds = Math.min(6_000, Math.max(0, rows - n));
                    for (int i = 0; i < adds; i++) {
                        w.add(n + i, data.row(n + i));
                        if (i % 8 == 0) w.search(qs[(i / 8) % nq], k, null, ef);
                    }
                    w.awaitIdle(300_000);
                    for (int q = 0; q < nq; q++) w.search(qs[q], k, null, ef);
                }
            }
            out.line(Bench.f("WARMUP seconds=%.1f", (System.nanoTime() - t0) / 1e9));
        }

        /** the searches of one phase */
        final class Log {
            final Bench.LongList start = new Bench.LongList(), end = new Bench.LongList(), visible = new Bench.LongList(), segs = new Bench.LongList(),
                    tail = new Bench.LongList();
            final List<int[]> ids = new ArrayList<>();
            int bad;
            long peakBytes;
        }

        Log paced(TieredIndex tier, java.util.function.BooleanSupplier running, AtomicLong added, double searchRate) {
            Log s = new Log();
            long t0 = System.nanoTime();
            for (long j = 0; running.getAsBoolean(); j++) {
                parkUntil(t0 + (long) (j * 1e9 / searchRate));
                float[] q = qs[(int) (j % nq)];
                long vis = added == null ? 0 : added.get();
                int segs = tier.segmentCount(), tl = tier.pendingTail();
                long a = System.nanoTime();
                Hit[] h = tier.search(q, k, null, ef);
                long b = System.nanoTime();
                s.start.add(a);
                s.end.add(b);
                s.visible.add(vis);
                s.segs.add(segs);
                s.tail.add(tl);
                int[] got = new int[h.length];
                for (int i = 0; i < h.length; i++) got[i] = (int) h[i].id();
                s.ids.add(got);
                if (h.length != k || Bench.malformed(h, k) != null) s.bad++;
                if (j % 100 == 0) s.peakBytes = Math.max(s.peakBytes, tier.bytesHeld());
            }
            return s;
        }

        /**
         * kth[i]: the score of the k-th exact answer of query qi[i] over the rows [0, prefix[i]) that are not in gone. One pass over the rows
         * for each query.
         */
        float[] exact(int[] qi, int[] prefix, BitSet gone) throws Exception {
            float[] kth = new float[qi.length];
            Map<Integer, List<Integer>> byQuery = new TreeMap<>();
            for (int i = 0; i < qi.length; i++) byQuery.computeIfAbsent(qi[i], x -> new ArrayList<>()).add(i);
            List<Integer> queries = new ArrayList<>(byQuery.keySet());
            Bench.parallel(Runtime.getRuntime().availableProcessors(), queries.size(), (t, lo, hi) -> {
                float[] x = new float[real.dim];
                for (int u = lo; u < hi; u++) {
                    int q = queries.get(u);
                    List<Integer> want = byQuery.get(q);
                    want.sort((a, b) -> Integer.compare(prefix[a], prefix[b]));
                    MergeGenerations.Best best = new MergeGenerations.Best(k);
                    int row = 0;
                    for (int i : want) {
                        for (; row < prefix[i]; row++) {
                            if (gone.get(row)) continue;
                            data.get(row, x);
                            best.offer(score(x, qs[q]), row);
                        }
                        kth[i] = best.score[best.n - 1];
                    }
                }
            });
            return kth;
        }

        /** the score of the metric, higher is better: the dot product, or minus the squared distance (the harness's own code, not the library's) */
        float score(float[] x, float[] q) {
            if (metric != Metric.L2) return Bench.dot(q, x, x.length);
            float s0 = 0, s1 = 0, s2 = 0, s3 = 0;
            int i = 0;
            for (; i + 4 <= x.length; i += 4) {
                float d0 = x[i] - q[i], d1 = x[i + 1] - q[i + 1], d2 = x[i + 2] - q[i + 2], d3 = x[i + 3] - q[i + 3];
                s0 += d0 * d0;
                s1 += d1 * d1;
                s2 += d2 * d2;
                s3 += d3 * d3;
            }
            for (; i < x.length; i++) {
                float d = x[i] - q[i];
                s0 += d * d;
            }
            return -((s0 + s1) + (s2 + s3));
        }

        /** the share of the k answers whose exact score is at least the k-th exact score; a deleted row or an unknown id counts as wrong */
        double recall(int[] got, float[] q, float kth, BitSet gone) {
            float[] x = new float[real.dim];
            int good = 0;
            for (int id : got) {
                if (id < 0 || id >= rows || gone.get(id)) continue;
                data.get(id, x);
                if (score(x, q) >= kth) good++;
            }
            return (double) Math.min(good, k) / k;
        }

        void stream(TieredIndex tier) throws Exception {
            rebuild(tier, base);
            check(tier.segmentCount() == 1 && tier.size() == base, "after the first build: segments " + tier.segmentCount() + ", size " + tier.size());
            cool();
            // idle searches before the stream (information only)
            double searchRate = dbl("search-rate");
            long until = System.nanoTime() + (long) (dbl("idle-seconds") * 1e9);
            Log idle = paced(tier, () -> System.nanoTime() < until, null, searchRate);
            check(idle.bad == 0, "idle: " + idle.bad + " bad answers");
            searchLine("idle", idle, null, null);

            final TieredIndex.Stats s0 = tier.stats();
            final int[] cpus = allowedCpus();
            final String temp = pkgTempPath();
            // the deletes of the compaction cell: a fixed share of the base, chosen by the seed, in one go before the writer starts
            final BitSet gone = new BitSet(rows);
            int dels = (int) Math.round(dbl("delete-fraction") * base);
            int[] pick = new int[base];
            for (int i = 0; i < base; i++) pick[i] = i;
            SplittableRandom r = new SplittableRandom(7);
            for (int i = 0; i < dels; i++) MergeGenerations.swap(pick, i, i + r.nextInt(base - i));
            final double rate = dbl("rate");
            final long[] due = new long[inserts], from = new long[inserts], to = new long[inserts];
            final AtomicLong added = new AtomicLong(base);
            final Throwable[] error = new Throwable[1];
            final long[] writerEnd = new long[1];
            System.gc();
            final Host h0 = Host.take(cpus, temp);
            long d0 = System.nanoTime();
            for (int i = 0; i < dels; i++) {
                check(tier.delete(pick[i]), "delete of a live id returned false");
                gone.set(pick[i]);
            }
            if (dels > 0) out.line(Bench.f("DELETES rows=%d seconds=%.3f", dels, (System.nanoTime() - d0) / 1e9));
            final long t0 = System.nanoTime();
            Thread writer = new Thread(() -> {
                try {
                    for (int i = 0; i < inserts; i++) {
                        due[i] = t0 + (long) (i * 1e9 / rate);
                        parkUntil(due[i]);
                        float[] v = data.row(base + i);
                        from[i] = System.nanoTime();
                        tier.add(base + i, v);
                        to[i] = System.nanoTime();
                        added.incrementAndGet();
                    }
                } catch (Throwable e) {
                    error[0] = e;
                } finally {
                    writerEnd[0] = System.nanoTime();
                }
            }, "paced-writer");
            writer.start();
            Log s = paced(tier, writer::isAlive, added, searchRate);
            writer.join();
            final Host h1 = Host.take(cpus, temp);
            if (error[0] != null) throw new IllegalStateException("the writer failed: " + error[0], error[0]);
            final long t1 = writerEnd[0];
            final TieredIndex.Stats s1 = tier.stats();
            boolean idled = tier.awaitIdle(900_000L);
            final long drainEnd = System.nanoTime();
            final TieredIndex.Stats s2 = tier.stats();
            check(idled, "the tier was not idle within the drain timeout");
            check(s.bad == 0, "stream: " + s.bad + " bad answers");
            check(s2.taskDropped() == 0, "the task log dropped " + s2.taskDropped() + " tasks");
            check(tier.size() == rows - dels, "size " + tier.size() + ", expected " + (rows - dels));
            check(s2.failures() == 0 && tier.lastError() == null && tier.health() == TieredIndex.Health.OK, "failures " + s2.failures() + ", " + tier.lastError());
            out.line("HOST phase=stream " + h1.since(h0));

            // the merges and the seals of the stream, from the task log (kind 1 seal, 2 merge)
            int[] kinds = s2.taskKinds(), taskRows = s2.taskRows();
            long[] ts = s2.taskStartNs(), te = s2.taskEndNs();
            final double halfTailS = 4000 / rate; // half of the hard tail limit (8,000 rows) at the write rate
            List<long[]> merges = new ArrayList<>(), longMerges = new ArrayList<>();
            int sealsBeside = 0, seals = 0;
            long mergeRows = 0;
            for (int i = 0; i < kinds.length; i++) {
                if (kinds[i] != 2 || te[i] < t0 || ts[i] > t1) continue;
                int inside = 0;
                long insideNs = 0;
                for (int j = 0; j < kinds.length; j++)
                    if (kinds[j] == 1 && ts[j] >= ts[i] && te[j] <= te[i]) {
                        inside++;
                        insideNs += te[j] - ts[j];
                    }
                double dur = (te[i] - ts[i]) / 1e9;
                long[] iv = {ts[i], te[i]};
                merges.add(iv);
                boolean isLong = dur >= halfTailS;
                if (isLong) longMerges.add(iv);
                sealsBeside += inside;
                mergeRows += taskRows[i];
                out.line(Bench.f("MERGE atSeconds=%.2f seconds=%.2f rows=%d sealsBeside=%d besideSeconds=%.2f long=%b", (ts[i] - t0) / 1e9, dur, taskRows[i], inside, insideNs / 1e9, isLong));
            }
            for (int i = 0; i < kinds.length; i++) if (kinds[i] == 1 && te[i] > t0 && ts[i] < t1) seals++;
            double seconds = (t1 - t0) / 1e9;
            out.line(Bench.f("STREAM inserts=%d rate=%.1f seconds=%.2f backpressureWaits=%d seals=%d merges=%d longMerges=%d sealsBeside=%d mergedRows=%d bigMerges=%d drainSeconds=%.1f searches=%d peakBytesHeld=%d",
                    inserts, rate, seconds, s1.backpressureWaits() - s0.backpressureWaits(), seals, merges.size(), longMerges.size(), sealsBeside, mergeRows, s1.bigMerges() - s0.bigMerges(),
                    (drainEnd - t1) / 1e9, s.start.n, s.peakBytes));

            addLine("all", due, from, to, null);
            addLine("merge", due, from, to, merges);
            addLine("longmerge", due, from, to, longMerges);

            // the recall of every search of the stream, against the rows that were there when it started
            int n = s.start.n;
            int[] qi = new int[n], prefix = new int[n];
            for (int i = 0; i < n; i++) {
                qi[i] = i % nq;
                prefix[i] = (int) s.visible.a[i];
            }
            long e0 = System.nanoTime();
            float[] kth = exact(qi, prefix, gone);
            double[] rec = new double[n];
            for (int i = 0; i < n; i++) rec[i] = recall(s.ids.get(i), qs[qi[i]], kth[i], gone);
            out.line(Bench.f("EXACT seconds=%.1f", (System.nanoTime() - e0) / 1e9));
            searchLine("all", s, rec, null);
            searchLine("merge", s, rec, merges);
            searchLine("longmerge", s, rec, longMerges);
            searchLine("quiet", s, rec, invert(merges, t0, drainEnd));

            // the layout that is left
            TieredIndex.Stats f = tier.stats();
            out.line(Bench.f("FINAL live=%d segments=%d segmentSizes=%s tail=%d bytesHeld=%d", tier.size(), f.segments(), Arrays.toString(f.segmentSizes()).replace(" ", ""), f.tailSize(), f.bytesHeld()));
            measure("final", tier, rows, gone, false);
            dump(due, from, to, s, rec, t0);
        }

        static List<long[]> invert(List<long[]> iv, long t0, long t1) {
            List<long[]> out = new ArrayList<>();
            long at = t0;
            for (long[] x : iv) {
                if (x[0] > at) out.add(new long[] {at, x[0]});
                at = Math.max(at, x[1]);
            }
            if (t1 > at) out.add(new long[] {at, t1});
            return out;
        }

        /** the delay of an add: from its due time to its return; the call: the time inside add. in: only the adds due inside these intervals */
        void addLine(String scope, long[] due, long[] from, long[] to, List<long[]> in) {
            Bench.LongList d = new Bench.LongList(), c = new Bench.LongList();
            long blocked = 0, o10 = 0, o100 = 0, o1000 = 0;
            for (int i = 0; i < due.length; i++) {
                if (in != null) {
                    boolean hit = false;
                    for (long[] x : in) hit |= due[i] >= x[0] && due[i] <= x[1];
                    if (!hit) continue;
                }
                long delay = to[i] - due[i], call = to[i] - from[i];
                d.add(delay);
                c.add(call);
                if (call > 10_000_000L) blocked += call;
                if (delay > 10_000_000L) o10++;
                if (delay > 100_000_000L) o100++;
                if (delay > 1_000_000_000L) o1000++;
            }
            long[] x = Arrays.copyOf(d.a, d.n), y = Arrays.copyOf(c.a, c.n);
            Arrays.sort(x);
            Arrays.sort(y);
            out.line(Bench.f("ADD scope=%s n=%d delayP50ms=%.4f delayP99ms=%.3f delayP999ms=%.3f delayMaxMs=%.3f callP50ms=%.4f callP99ms=%.4f callP999ms=%.3f callMaxMs=%.3f delayedOver10ms=%d delayedOver100ms=%d delayedOver1s=%d blockedSeconds=%.3f",
                    scope, d.n, Bench.pct(x, .5) / 1e6, Bench.pct(x, .99) / 1e6, Bench.pct(x, .999) / 1e6, x.length == 0 ? 0 : x[x.length - 1] / 1e6, Bench.pct(y, .5) / 1e6, Bench.pct(y, .99) / 1e6,
                    Bench.pct(y, .999) / 1e6, y.length == 0 ? 0 : y[y.length - 1] / 1e6, o10, o100, o1000, blocked / 1e9));
        }

        /** latency, recall and layout of the searches; in: only the searches that overlap one of these intervals */
        void searchLine(String scope, Log s, double[] rec, List<long[]> in) {
            Bench.LongList v = new Bench.LongList();
            double r = 0, segs = 0, tail = 0, segMax = 0;
            for (int i = 0; i < s.start.n; i++) {
                if (in != null) {
                    boolean hit = false;
                    for (long[] x : in) hit |= s.start.a[i] < x[1] && s.end.a[i] > x[0];
                    if (!hit) continue;
                }
                v.add(s.end.a[i] - s.start.a[i]);
                if (rec != null) r += rec[i];
                segs += s.segs.a[i];
                segMax = Math.max(segMax, s.segs.a[i]);
                tail += s.tail.a[i];
            }
            long[] x = Arrays.copyOf(v.a, v.n);
            Arrays.sort(x);
            double mean = 0;
            for (long y : x) mean += y;
            int n = Math.max(1, x.length);
            out.line(Bench.f("SEARCH scope=%s n=%d p50us=%.1f p99us=%.1f meanUs=%.1f maxUs=%.1f recall=%s segmentsMean=%.2f segmentsMax=%.0f tailMean=%.0f", scope, x.length, Bench.pct(x, .5) / 1e3,
                    Bench.pct(x, .99) / 1e3, mean / n / 1e3, x.length == 0 ? 0 : x[x.length - 1] / 1e3, rec == null || x.length == 0 ? "NA" : Bench.f("%.5f", r / n), segs / n, segMax, tail / n));
        }

        /** recall and latency at --ef, and with matched also at matched recall, over the rows [0, visible) without the deleted ones */
        void measure(String label, TieredIndex tier, int visible, BitSet gone, boolean matched) throws Exception {
            int[] qi = new int[nq], prefix = new int[nq];
            for (int q = 0; q < nq; q++) {
                qi[q] = q;
                prefix[q] = visible;
            }
            float[] kth = exact(qi, prefix, gone);
            boolean now = tier.config().splitBeam();
            boolean[] splits = matched ? new boolean[] {false, true} : new boolean[] {now};
            for (boolean on : splits) {
                if (tier.config().splitBeam() != on) tier.reconfigure(Map.of("splitBeam", String.valueOf(on)));
                double rec = recallAt(tier, ef, kth, gone);
                double[] t = timed(tier, ef);
                out.line(Bench.f("FIXED label=%s split=%b ef=%d recall=%.5f p50us=%.2f p99us=%.2f segments=%d tail=%d live=%d", label, on, ef, rec, t[0], t[1], tier.segmentCount(), tier.pendingTail(), tier.size()));
                if (matched) matched(label, tier, on, kth, gone);
            }
        }

        double recallAt(TieredIndex tier, int efv, float[] kth, BitSet gone) {
            double sum = 0;
            for (int q = 0; q < nq; q++) {
                Hit[] h = tier.search(qs[q], k, null, efv);
                int[] got = new int[h.length];
                for (int i = 0; i < h.length; i++) got[i] = (int) h[i].id();
                sum += recall(got, qs[q], kth[q], gone);
            }
            return sum / nq;
        }

        double[] timed(TieredIndex tier, int efv) {
            for (int q = 0; q < nq; q++) tier.search(qs[q], k, null, efv);
            long[] lat = new long[num("reps") * nq];
            for (int i = 0; i < lat.length; i++) {
                float[] q = qs[i % nq];
                long a = System.nanoTime();
                tier.search(q, k, null, efv);
                lat[i] = System.nanoTime() - a;
            }
            Arrays.sort(lat);
            return new double[] {Bench.pct(lat, .5) / 1000.0, Bench.pct(lat, .99) / 1000.0};
        }

        /** latency at matched recall, as PacedWrites does it: the first width that reaches the target and the one before, interpolated in recall */
        void matched(String label, TieredIndex tier, boolean on, float[] kth, BitSet gone) {
            double[] targets = Arrays.stream(o.get("targets").split(",")).filter(v -> !v.isBlank()).mapToDouble(v -> Double.parseDouble(v.trim())).toArray();
            int[] grid = Arrays.stream(o.get("ef-grid").split(",")).mapToInt(v -> Integer.parseInt(v.trim())).filter(v -> v >= k).sorted().distinct().toArray();
            double top = Arrays.stream(targets).max().getAsDouble();
            double[] rec = new double[grid.length];
            int swept = 0;
            while (swept < grid.length) {
                rec[swept] = recallAt(tier, grid[swept], kth, gone);
                swept++;
                if (rec[swept - 1] >= top) break;
            }
            Map<Integer, double[]> at = new TreeMap<>();
            for (double target : targets) {
                int hi = -1;
                for (int i = 0; i < swept && hi < 0; i++) if (rec[i] >= target) hi = i;
                if (hi < 0) {
                    out.line(Bench.f("MATCHED label=%s split=%b target=%s status=unreached", label, on, target));
                    continue;
                }
                int lo = Math.max(0, hi - 1);
                for (int i : new TreeSet<>(List.of(lo, hi))) at.computeIfAbsent(i, j -> timed(tier, grid[j]));
                double w = hi == lo ? 1 : (target - rec[lo]) / (rec[hi] - rec[lo]);
                double[] a = at.get(lo), b = at.get(hi);
                out.line(Bench.f("MATCHED label=%s split=%b target=%s status=%s efLo=%d efHi=%d p50us=%.2f p99us=%.2f", label, on, target, hi == lo ? "floor" : "ok", grid[lo], grid[hi],
                        a[0] + w * (b[0] - a[0]), a[1] + w * (b[1] - a[1])));
            }
        }

        void layouts() throws Exception {
            for (String spec : o.get("layouts").split(",")) {
                String[] p = spec.split(":");
                int extra = Integer.parseInt(p[0]), tailRows = Integer.parseInt(p[1]);
                GraphIndex.Params gp0 = GraphIndex.Params.defaults();
                GraphIndex.Params gp = new GraphIndex.Params(gp0.M(), gp0.efConstruction(), ef, gp0.alpha(), false, gp0.seed());
                TieredIndex.Config d = TieredIndex.Config.defaults();
                // no seal and no merge by itself: tailLimit and maxSegments are out of reach; sealNow makes each extra segment
                TieredIndex.Config cfg = new TieredIndex.Config(100_000, 0L, d.smallLimit(), 1000, d.mergeFan(), d.deadFraction(), d.mergeRatePerSec(), d.hardTailFactor(),
                        Quant.NONE, gp, num("build-threads"), false, 0.0, TieredIndex.MergeMode.REBUILD);
                try (TieredIndex tier = newTier(cfg)) {
                    rebuild(tier, base);
                    int at = base;
                    for (int e = 0; e < extra; e++) {
                        for (int i = 0; i < 4000; i++, at++) tier.add(at, data.row(at));
                        tier.sealNow();
                    }
                    for (int i = 0; i < tailRows; i++, at++) tier.add(at, data.row(at));
                    check(tier.segmentCount() == extra + 1 && tier.pendingTail() == tailRows && tier.size() == at,
                            "layout " + spec + ": segments " + tier.segmentCount() + ", tail " + tier.pendingTail() + ", size " + tier.size());
                    System.gc();
                    cool();
                    measure("extra" + extra + "_tail" + tailRows, tier, at, new BitSet(), true);
                }
            }
        }

        void dump(long[] due, long[] from, long[] to, Log s, double[] rec, long t0) throws Exception {
            if (o.get("dump").isEmpty()) return;
            try (PrintWriter w = new PrintWriter(new GZIPOutputStream(Files.newOutputStream(Path.of(o.get("dump") + ".adds.csv.gz"))), false, StandardCharsets.UTF_8)) {
                w.println("i,dueUs,startUs,endUs");
                for (int i = 0; i < due.length; i++) w.println(i + "," + (due[i] - t0) / 1000 + "," + (from[i] - t0) / 1000 + "," + (to[i] - t0) / 1000);
            }
            try (PrintWriter w = new PrintWriter(new GZIPOutputStream(Files.newOutputStream(Path.of(o.get("dump") + ".searches.csv.gz"))), false, StandardCharsets.UTF_8)) {
                w.println("i,startUs,endUs,rows,segments,tail,recall");
                for (int i = 0; i < s.start.n; i++)
                    w.println(i + "," + (s.start.a[i] - t0) / 1000 + "," + (s.end.a[i] - t0) / 1000 + "," + s.visible.a[i] + "," + s.segs.a[i] + "," + s.tail.a[i] + "," + rec[i]);
            }
        }
    }
}
