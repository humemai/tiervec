package com.humemai.vec.harness;

import com.humemai.vec.Hit;
import com.humemai.vec.VecIndex;

import java.io.BufferedInputStream;
import java.io.BufferedOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.lang.reflect.InvocationTargetException;
import java.lang.reflect.Method;
import java.lang.reflect.Modifier;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.Paths;
import java.util.Arrays;
import java.util.List;
import java.util.Map;

/**
 * Resource columns of the harness (fix2, 2026-11-07; README, "Scale and resource rules", rule R-res).
 *  - Rss: process RSS from /proc/self/status split into RssAnon, RssFile and RssShmem (plus VmHWM, the peak), read after a full GC.
 *  - Disk and reopen: an index class that has a public serialize(OutputStream) and a public static load(InputStream) returning a VecIndex (FlatIndex today) is written to a temp file
 *    in the scratch dir (OWNVEC_SCRATCH, else TMPDIR, else a folder under build-scratch; never tmpfs), loaded into a FRESH object, queried (first query, next 200, one full pass) and
 *    compared with the recall before. Classes without that pair (graph, tier, IVF, brute, jvector adapter) get null fields and a reason; nothing is invented.
 * A missing value is JSON null, never zero.
 */
final class Resource {
    private Resource() {}

    static final String REOPEN_NOTE = "first query: fresh object, warm page cache (the page cache cannot be dropped without root)";

    /** one reading of /proc/self/status in bytes; a field the kernel did not print is -1 */
    static final class Rss {
        final long total, anon, file, shmem, hwm;
        Rss(long total, long anon, long file, long shmem, long hwm) { this.total = total; this.anon = anon; this.file = file; this.shmem = shmem; this.hwm = hwm; }
    }

    /** value of a "Name:   123 kB" line in bytes; -1 when the line is absent, not numeric or not in kB. The name is matched with its colon (VmRSSX is not VmRSS). */
    static long field(List<String> lines, String name) {
        for (final String l : lines) {
            if (!l.startsWith(name + ":")) continue;
            final String[] t = l.substring(name.length() + 1).trim().split("\\s+");
            if (t.length != 2 || !t[1].equals("kB")) return -1;
            try { return Long.parseLong(t[0]) * 1024L; } catch (NumberFormatException e) { return -1; }
        }
        return -1;
    }

    static Rss parse(List<String> lines) {
        return new Rss(field(lines, "VmRSS"), field(lines, "RssAnon"), field(lines, "RssFile"), field(lines, "RssShmem"), field(lines, "VmHWM"));
    }

    static Rss read() {
        try { return parse(Files.readAllLines(Paths.get("/proc/self/status"))); } catch (IOException e) { return new Rss(-1, -1, -1, -1, -1); }
    }

    /** three full GCs (as Bench.heapAfterGc), then the reading */
    static Rss readAfterGc() { Bench.heapAfterGc(); return read(); }

    /** MiB, or null for a missing (-1) reading */
    static Object mbOrNull(long bytes) { return bytes < 0 ? null : (Object) Bench.mb(bytes); }

    /** the four columns of one point: prefix_mb (VmRSS), prefix_anon_mb, prefix_file_mb, prefix_shmem_mb */
    static Object[] fields(String prefix, Rss r) {
        return new Object[] {prefix + "_mb", mbOrNull(r.total), prefix + "_anon_mb", mbOrNull(r.anon), prefix + "_file_mb", mbOrNull(r.file), prefix + "_shmem_mb", mbOrNull(r.shmem)};
    }

    /** true when two recalls are equal at the four decimals the rows print (1000 queries at k 10: the same hit count) */
    static boolean sameRecall4(double a, double b) { return Math.round(a * 1e4) == Math.round(b * 1e4); }

    // ------------------------------------------------------------------ scratch dir

    static Path scratchDir() throws IOException {
        String d = System.getenv("OWNVEC_SCRATCH");
        if (d == null || d.isEmpty()) d = System.getenv("TMPDIR");
        if (d == null || d.isEmpty()) d = "~/build-scratch/own-vector-20261107/scratch";
        final Path p = Paths.get(d).toAbsolutePath().normalize();
        requireDisk(p);
        Files.createDirectories(p);
        return p;
    }

    /** tmpfs is RAM: a file there would eat the memory under test and show up as RssFile or shmem */
    static void requireDisk(Path p) throws IOException {
        final String s = p.toAbsolutePath().normalize().toString();
        if (s.equals("/tmp") || s.startsWith("/tmp/") || s.equals("/dev/shm") || s.startsWith("/dev/shm/") || s.equals("/run") || s.startsWith("/run/"))
            throw new IOException("scratch dir " + s + " is RAM (tmpfs); set OWNVEC_SCRATCH to a disk path");
    }

    // ------------------------------------------------------------------ serialize and reopen

    /** a written index file and the loader of its class */
    static final class Disk {
        final Path file; final long bytes; final Method load;
        Disk(Path file, long bytes, Method load) { this.file = file; this.bytes = bytes; this.load = load; }
    }

    static Object innerOf(VecIndex idx) { return idx instanceof TierShims.Wrap ? ((TierShims.Wrap) idx).inner() : idx; }

    /** public void serialize(OutputStream) on the class, or null */
    static Method serializer(Object inner) {
        try { return inner.getClass().getMethod("serialize", OutputStream.class); } catch (NoSuchMethodException e) { return null; }
    }

    /** public static VecIndex load(InputStream) on the class, or null */
    static Method loader(Object inner) {
        try {
            final Method l = inner.getClass().getMethod("load", InputStream.class);
            return Modifier.isStatic(l.getModifiers()) && VecIndex.class.isAssignableFrom(l.getReturnType()) ? l : null;
        } catch (NoSuchMethodException e) { return null; }
    }

    static String why(VecIndex idx) { return "no serialize/load on " + innerOf(idx).getClass().getName(); }

    /** reflective call that rethrows the real exception */
    static Object call(Method m, Object target, Object... args) throws Exception {
        try { return m.invoke(target, args); }
        catch (InvocationTargetException e) {
            final Throwable t = e.getCause();
            if (t instanceof Exception) throw (Exception) t;
            if (t instanceof Error) throw (Error) t;
            throw e;
        }
    }

    /** serializes idx into a temp file of the scratch dir; null when its class has no serialize/load pair (the caller records null fields) */
    static Disk write(VecIndex idx) throws Exception {
        final Object inner = innerOf(idx);
        final Method ser = serializer(inner), ld = loader(inner);
        if (ser == null || ld == null) return null;
        final Path f = Files.createTempFile(scratchDir(), "ownvec-", ".idx");
        try {
            try (OutputStream os = new BufferedOutputStream(Files.newOutputStream(f), 1 << 20)) { call(ser, inner, os); }
            return new Disk(f, Files.size(f), ld);
        } catch (Exception e) {
            Files.deleteIfExists(f);
            throw e;
        }
    }

    static Object loadRaw(Disk d) throws Exception {
        try (InputStream is = new BufferedInputStream(Files.newInputStream(d.file), 1 << 20)) { return call(d.load, null, is); }
    }

    /** a FRESH index object from the file; wrap =the original sat in a TierShims.Wrap, the loaded one gets the same shim and the same ef */
    static VecIndex load(Disk d, boolean wrap, int ef) throws Exception { return load(d, wrap, ef, false); }

    /** fix4: raw = the original wrapper had setNprobe applied (the int is an nprobe, passed unchanged), not setEfSearch */
    static VecIndex load(Disk d, boolean wrap, int ef, boolean raw) throws Exception {
        final VecIndex loaded = (VecIndex) loadRaw(d);
        if (!wrap) return loaded;
        final TierShims.Wrap w = new TierShims.Wrap(loaded, false);
        w.ef = ef; w.raw = raw;
        return w;
    }

    static void deleteQuietly(Path f) {
        try { Files.deleteIfExists(f); } catch (IOException e) { System.err.println("WARN could not delete " + f + ": " + e); }
    }

    /** the disk and reopen fields of an index that cannot be (or was told not to be) reopened: null values and the reason */
    static Object[] noReopen(String why) {
        return new Object[] {"disk_bytes", null, "disk_mb", null, "reopen_load_s", null, "reopen_first_q_us", null, "reopen_next_n", null, "reopen_next_p50_us", null,
            "reload_recall10", null, "reload_equal", null, "reopen_why", why, "reopen_note", REOPEN_NOTE};
    }

    /**
     * Disk and reopen fields of one built index, once per Built (rule R-res 3 to 5). Serializes, RELEASES the original (b.idx is replaced by the reloaded object, so the heap holds one
     * copy and later sweep values run on the equal reloaded index), loads into a fresh object (reopen_load_s), times the first query and the next 200, runs one full pass for the recall
     * and compares it with recBefore at 4 decimals. A mismatch writes a recall_fail row and throws (the job exits nonzero, no recall row is written). The temp file is always deleted.
     */
    static Object[] reopenBlock(Map<String, String> a, Bench.Built b, int[][] gt, double recBefore, boolean enabled) throws Exception {
        if (!enabled) return noReopen("disabled by --reopen 0");
        final Disk d = write(b.idx);
        if (d == null) return noReopen(why(b.idx));
        try {
            final boolean wrap = b.idx instanceof TierShims.Wrap;
            final int ef = wrap ? ((TierShims.Wrap) b.idx).ef : 0;
            final boolean raw = wrap && ((TierShims.Wrap) b.idx).raw;
            b.idx.close();
            b.idx = null; // one index copy in the heap while the file is read back
            final long t0 = System.nanoTime();
            final VecIndex fresh = load(d, wrap, ef, raw);
            final double loadS = (System.nanoTime() - t0) / 1e9;
            final float[][] qs = b.ds.queries;
            final int nq = qs.length, k = 10, nNext = Math.min(200, nq - 1);
            long t = System.nanoTime();
            fresh.search(qs[0], k, null);
            final long first = System.nanoTime() - t;
            final long[] nxt = new long[Math.max(0, nNext)];
            for (int i = 0; i < nxt.length; i++) { t = System.nanoTime(); fresh.search(qs[i + 1], k, null); nxt[i] = System.nanoTime() - t; }
            Arrays.sort(nxt);
            final long[][] ret = new long[nq][];
            for (int q = 0; q < nq; q++) {
                final Hit[] h = fresh.search(qs[q], k, null);
                ret[q] = new long[Math.min(k, h.length)];
                for (int j = 0; j < ret[q].length; j++) ret[q][j] = h[j].id();
            }
            final double rec2 = GroundTruth.recall(gt, ret, k);
            b.idx = fresh;
            if (!sameRecall4(recBefore, rec2)) {
                final String tag = System.getenv("OWNVEC_TAG");
                Bench.emit("recall_fail", a, Json.row("cmd", "recall_fail", "why", "reload recall differs from the recall before the reload", "index", b.index, "ctor", b.ctorStr, "dataset", b.ds.name,
                    "n", b.n, "recall10_before", recBefore, "recall10_after_reload", rec2, "harness", tag == null ? "" : tag, "ts", java.time.OffsetDateTime.now().toString()));
                throw new IllegalStateException("RELOAD MISMATCH " + b.index + " " + b.ctorStr + " on " + b.ds.name + ": recall10 " + recBefore + " before the reload, " + rec2 + " after");
            }
            return new Object[] {"disk_bytes", d.bytes, "disk_mb", Bench.mb(d.bytes), "reopen_load_s", loadS, "reopen_first_q_us", first / 1e3, "reopen_next_n", nxt.length,
                "reopen_next_p50_us", nxt.length > 0 ? (Object) Bench.pct(nxt, 0.5) : null, "reload_recall10", rec2, "reload_equal", true, "reopen_why", null, "reopen_note", REOPEN_NOTE};
        } finally {
            deleteQuietly(d.file);
        }
    }
}
