package ai.humem.tiervec;

import java.io.IOException;
import java.lang.management.ManagementFactory;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.StandardCopyOption;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.Comparator;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.SplittableRandom;
import java.util.concurrent.Executor;
import java.util.concurrent.LinkedBlockingQueue;
import java.util.concurrent.ScheduledThreadPoolExecutor;
import java.util.concurrent.ThreadFactory;
import java.util.concurrent.ThreadPoolExecutor;
import java.util.concurrent.TimeUnit;
import java.util.stream.Stream;

/**
 * Timed cost of TieredIndex.checkpoint (tiervec#226), on the public API, one tier per directory, on a HostEnv (4 pool threads, 1 timer).
 * usage: CheckpointCost ROWS TIERS WARMUP_TIERS DATADIR OUT
 * Setup (untimed): TIERS + WARMUP_TIERS tiers of ROWS rows each, settled (one sealed segment, empty tail) and checkpointed into DATADIR/t<i>.
 * Timed, per tier, in this order (all into the tier's own directory):
 *   unchangedOwn      checkpoint, nothing changed since the tier's own checkpoint
 *   afterAdd          add one row, checkpoint
 *   unchangedAfterAdd checkpoint again, nothing changed (the tail now holds one row)
 *   closeA            close
 *   openA             open the directory (not a checkpoint figure)
 *   unchangedOpen     first checkpoint after open, nothing changed
 *   afterAddOpen      add one row, checkpoint
 *   closeB            close
 * Checks (a failed check fails the run): size after each step, the added row is the first hit of its own vector after reopen, and every
 * checkpoint leaves a directory that opens.
 */
public final class CheckpointCost {
    static final int DIM = 384, K = 10;
    static final String[] CASES = {"unchangedOwn", "afterAdd", "unchangedAfterAdd", "closeA", "openA", "unchangedOpen", "afterAddOpen", "closeB"};

    static void check(boolean ok, String what) {
        if (!ok) throw new IllegalStateException("CHECK FAILED: " + what);
    }

    static final class Env implements HostEnv, AutoCloseable {
        final ThreadPoolExecutor pool;
        final ScheduledThreadPoolExecutor timer;

        Env(int threads) {
            ThreadFactory f = r -> {
                Thread t = new Thread(r, "host");
                t.setDaemon(true);
                return t;
            };
            pool = new ThreadPoolExecutor(threads, threads, 0, TimeUnit.SECONDS, new LinkedBlockingQueue<>(), f);
            pool.prestartAllCoreThreads();
            timer = new ScheduledThreadPoolExecutor(1, f);
            timer.prestartAllCoreThreads();
            timer.setRemoveOnCancelPolicy(true);
        }

        @Override
        public Executor executor() {
            return pool;
        }

        @Override
        public Permit acquireBuild(BuildKind kind, long estimatedPeakBytes) {
            return () -> {};
        }

        @Override
        public boolean schedule(Runnable task, long delayNanos) {
            timer.schedule(task, delayNanos, TimeUnit.NANOSECONDS);
            return true;
        }

        @Override
        public void close() {
            timer.shutdownNow();
            pool.shutdownNow();
        }
    }

    static float[] vec(long seed) {
        SplittableRandom r = new SplittableRandom(seed);
        float[] v = new float[DIM];
        double n = 0;
        for (int i = 0; i < DIM; i++) {
            double g = r.nextDouble() + r.nextDouble() + r.nextDouble() - 1.5;
            v[i] = (float) g;
            n += g * g;
        }
        float s = (float) (1.0 / Math.sqrt(n));
        for (int i = 0; i < DIM; i++) v[i] *= s;
        return v;
    }

    static long rowId(int tier, int i) {
        return ((long) tier << 20) | i;
    }

    static float[] row(int tier, int i) {
        return vec(0x9E3779B97F4A7C15L * (tier + 1) + i);
    }

    static void deleteTree(Path dir) throws IOException {
        if (!Files.exists(dir)) return;
        try (Stream<Path> s = Files.walk(dir)) {
            for (Path p : s.sorted(Comparator.reverseOrder()).toList()) Files.delete(p);
        }
    }

    static TieredIndex.Config config() {
        return TieredIndex.Config.defaults();
    }

    static TieredIndex settled(int tier, int rows, Env env) {
        TieredIndex t = new TieredIndex(DIM, Metric.COSINE, config(), env);
        List<TieredIndex.IdVector> adds = new ArrayList<>();
        for (int i = 0; i < rows; i++) adds.add(new TieredIndex.IdVector(rowId(tier, i), row(tier, i)));
        t.apply(new TieredIndex.Batch(adds, List.of()));
        t.sealNow();
        check(t.awaitIdle(600_000), "tier did not become idle");
        check(t.size() == rows && t.pendingTail() == 0, "tier is not settled: size " + t.size() + " tail " + t.pendingTail());
        return t;
    }

    static long[] throttle(List<Integer> cpus) throws IOException {
        long core = 0;
        for (int c : cpus) core += Long.parseLong(Files.readString(Path.of("/sys/devices/system/cpu/cpu" + c + "/thermal_throttle/core_throttle_total_time_ms")).trim());
        long pkg = Long.parseLong(Files.readString(Path.of("/sys/devices/system/cpu/cpu" + cpus.get(0) + "/thermal_throttle/package_throttle_total_time_ms")).trim());
        return new long[] {core, pkg};
    }

    static List<Integer> allowed() throws IOException {
        String l = Files.readAllLines(Path.of("/proc/self/status")).stream().filter(x -> x.startsWith("Cpus_allowed_list"))
                .map(x -> x.substring(x.indexOf(':') + 1).trim()).findFirst().orElseThrow();
        List<Integer> r = new ArrayList<>();
        for (String part : l.split(",")) {
            String[] ab = part.split("-");
            for (int c = Integer.parseInt(ab[0]); c <= Integer.parseInt(ab[ab.length - 1]); c++) r.add(c);
        }
        return r;
    }

    /** one tier through the whole sequence; ns[case] filled when timed */
    static void sequence(int tier, int rows, TieredIndex t, Path dir, Env env, long[][] ns, int slot) throws IOException {
        long a = System.nanoTime();
        t.checkpoint(dir);
        long b = System.nanoTime();
        t.add(rowId(tier, rows), row(tier, rows));
        long c = System.nanoTime();
        t.checkpoint(dir);
        long d = System.nanoTime();
        t.checkpoint(dir);
        long e = System.nanoTime();
        t.close();
        long f = System.nanoTime();
        TieredIndex o = TieredIndex.open(dir, config(), env);
        long g = System.nanoTime();
        check(o.size() == rows + 1, "size after open " + o.size() + " != " + (rows + 1));
        Hit[] h = o.search(row(tier, rows), K, null);
        check(h.length > 0 && h[0].id() == rowId(tier, rows), "the added row is not the first hit after reopen");
        long h0 = System.nanoTime();
        o.checkpoint(dir);
        long h1 = System.nanoTime();
        o.add(rowId(tier, rows + 1), row(tier, rows + 1));
        long i1 = System.nanoTime();
        o.checkpoint(dir);
        long i2 = System.nanoTime();
        o.close();
        long j = System.nanoTime();
        check(o.size() == rows + 2, "size at the end " + o.size() + " != " + (rows + 2));
        if (ns != null) {
            long[] v = {b - a, d - c, e - d, f - e, g - f, h1 - h0, i2 - i1, j - i2};
            for (int k = 0; k < v.length; k++) ns[k][slot] = v[k];
        }
        TieredIndex w = TieredIndex.open(dir, config(), env);
        check(w.size() == rows + 2, "a checkpoint left a directory that opens with " + w.size() + " rows, expected " + (rows + 2));
        w.close();
    }

    static String json(Object o) {
        if (o instanceof Map<?, ?> m) {
            StringBuilder b = new StringBuilder("{");
            for (Map.Entry<?, ?> e : m.entrySet()) {
                if (b.length() > 1) b.append(',');
                b.append(json(String.valueOf(e.getKey()))).append(':').append(json(e.getValue()));
            }
            return b.append('}').toString();
        }
        if (o instanceof long[] a) return Arrays.toString(a).replace(" ", "");
        if (o instanceof String s) return "\"" + s.replace("\\", "\\\\").replace("\"", "\\\"") + "\"";
        return String.valueOf(o);
    }

    public static void main(String[] a) throws Throwable {
        int rows = Integer.parseInt(a[0]), tiers = Integer.parseInt(a[1]), warm = Integer.parseInt(a[2]);
        Path data = Path.of(a[3]), file = Path.of(a[4]);
        check(tiers >= 2 && tiers % 2 == 0, "TIERS must be even and at least 2 (odd and even tiers are the A/A halves)");
        Map<String, Object> out = new LinkedHashMap<>();
        out.put("mode", "checkpoint-cost");
        out.put("args", String.join(" ", a));
        out.put("jdk", Runtime.version().toString());
        out.put("vmFlags", String.join(" ", ManagementFactory.getRuntimeMXBean().getInputArguments()));
        List<Integer> cpus = allowed();
        out.put("cpusAllowed", cpus.toString());
        deleteTree(data);
        Files.createDirectories(data);
        try (Env env = new Env(4)) {
            int total = tiers + warm;
            TieredIndex[] ts = new TieredIndex[total];
            for (int i = 0; i < total; i++) {
                ts[i] = settled(i, rows, env);
                ts[i].checkpoint(data.resolve("t" + i));
            }
            for (int i = 0; i < warm; i++) sequence(i, rows, ts[i], data.resolve("t" + i), env, null, 0);
            long[][] ns = new long[CASES.length][tiers];
            long[] t0 = throttle(cpus);
            long w0 = System.currentTimeMillis();
            for (int i = 0; i < tiers; i++) sequence(warm + i, rows, ts[warm + i], data.resolve("t" + (warm + i)), env, ns, i);
            long w1 = System.currentTimeMillis();
            long[] t1 = throttle(cpus);
            out.put("rows", rows);
            out.put("tiers", tiers);
            out.put("warmupTiers", warm);
            out.put("timedWallMs", w1 - w0);
            out.put("timedStartEpochMs", w0);
            out.put("throttleCoreMs", t1[0] - t0[0]);
            out.put("throttlePackageMs", t1[1] - t0[1]);
            Map<String, Object> times = new LinkedHashMap<>();
            for (int k = 0; k < CASES.length; k++) times.put(CASES[k], ns[k]);
            out.put("nsByTier", times);
        }
        deleteTree(data);
        out.put("ok", true);
        Path tmp = file.resolveSibling(file.getFileName() + ".tmp");
        Files.writeString(tmp, json(out) + "\n");
        Files.move(tmp, file, StandardCopyOption.ATOMIC_MOVE, StandardCopyOption.REPLACE_EXISTING);
        System.out.println("END ok");
        System.exit(0);
    }
}
