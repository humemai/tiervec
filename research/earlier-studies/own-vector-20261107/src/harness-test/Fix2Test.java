package com.humemai.vec.harness;

import com.humemai.vec.Hit;
import com.humemai.vec.Metric;
import com.humemai.vec.VecIndex;

import java.io.DataInputStream;
import java.io.DataOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.Paths;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.List;
import java.util.Map;
import java.util.function.LongPredicate;
import java.util.stream.Stream;

/**
 * Fix2Test (queue line ownvec-fix2-test, script harness/test-fix2.sh; README, "Scale and resource rules"): the resource columns and the 1M dataset names.
 *  - Resource.parse and Resource.fields on synthetic /proc/self/status text, then the live reader: all five fields present, anon + file + shmem = total, touching 256 MiB raises RssAnon.
 *  - sameRecall4, the tmpfs refusal of the scratch dir.
 *  - FlatIndex serialize and load through Resource for NONE, SQ8 and BINARY: a file is written, the reloaded object returns identical results for 100 queries, the temp file goes away.
 *  - graph and brute force have no serializer (null, with a reason).
 *  - Bench.recall, mixed and build end to end on a small synthetic set: the columns are in the rows, jvm_build_no counts, --reopen 0, a graph row has null disk fields, an index whose
 *    load() returns an empty copy FAILS the run loudly (recall_fail row, IllegalStateException, no recall row, temp file deleted).
 *  - Datasets: sift128m and dbpedia1536m resolve to the 1M directories and load their first rows (reads 100 and 10 rows, not the whole file).
 * Needs OWNVEC_GT, OWNVEC_RESULTS and OWNVEC_SCRATCH (the script sets them under its work dir) and the work dir as args[0]. Prints PASS or FAIL per check and a last line with the counts;
 * exit code 1 on any failure or on fewer checks than expected.
 */
public final class Fix2Test {
    static final int EXPECTED_CHECKS = 65;
    static int checks = 0, failures = 0;

    static void check(String name, boolean ok, String detail) {
        checks++;
        if (ok) System.out.println("PASS " + name);
        else { failures++; System.out.println("FAIL " + name + " " + detail); }
    }

    static void check(String name, boolean ok) { check(name, ok, ""); }

    /** an index whose load() returns an EMPTY copy: its recall after the reload is 0, so Bench.recall must fail the run */
    public static final class Lying implements VecIndex {
        private final int dim;
        private final Metric metric;
        private final BruteForceIndex d;

        public Lying(int dim, Metric metric) { this.dim = dim; this.metric = metric; this.d = new BruteForceIndex(dim, metric); }

        @Override public int dim() { return dim; }
        @Override public Metric metric() { return metric; }
        @Override public void add(long id, float[] v) { d.add(id, v); }
        @Override public boolean delete(long id) { return d.delete(id); }
        @Override public Hit[] search(float[] q, int k, LongPredicate allow) { return d.search(q, k, allow); }
        @Override public int size() { return d.size(); }
        @Override public long bytesHeld() { return d.bytesHeld(); }

        public void serialize(OutputStream os) throws IOException {
            final DataOutputStream o = new DataOutputStream(os);
            o.writeInt(dim);
            o.writeInt(metric.ordinal());
            o.flush();
        }

        public static VecIndex load(InputStream is) throws IOException {
            final DataInputStream in = new DataInputStream(is);
            final int dim = in.readInt();
            return new Lying(dim, Metric.values()[in.readInt()]);
        }
    }

    static List<Map<String, String>> rows(Path f) throws IOException {
        final List<Map<String, String>> out = new ArrayList<>();
        for (final String l : Files.readAllLines(f)) if (!l.isBlank()) out.add(Json.parse(l));
        return out;
    }

    static boolean present(Map<String, String> r, String k) { return r.containsKey(k) && !r.get(k).equals("null"); }

    static long countFiles(Path dir) throws IOException {
        if (!Files.isDirectory(dir)) return 0;
        try (Stream<Path> s = Files.list(dir)) { return s.count(); }
    }

    static void bench(Path res, String... kv) throws Exception {
        final String[] a = new String[kv.length + 2];
        System.arraycopy(kv, 0, a, 0, kv.length);
        a[kv.length] = "--results";
        a[kv.length + 1] = res.toString();
        Bench.main(a);
    }

    public static void main(String[] args) throws Exception {
        final Path w = Paths.get(args[0]);
        final Path scratch = w.resolve("scratch");

        // ---- Resource.parse and Resource.fields on synthetic text
        final Resource.Rss r = Resource.parse(List.of("Name:\tjava", "VmPeak:\t  999 kB", "VmHWM:\t  5000 kB", "VmRSS:\t  4000 kB", "RssAnon:\t  1000 kB", "RssFile:\t  2500 kB", "RssShmem:\t   500 kB", "Threads:\t  12"));
        check("synthetic status: VmRSS", r.total == 4000L * 1024, "" + r.total);
        check("synthetic status: RssAnon", r.anon == 1000L * 1024, "" + r.anon);
        check("synthetic status: RssFile", r.file == 2500L * 1024, "" + r.file);
        check("synthetic status: RssShmem", r.shmem == 500L * 1024, "" + r.shmem);
        check("synthetic status: VmHWM", r.hwm == 5000L * 1024, "" + r.hwm);
        check("synthetic status: anon + file + shmem = total", r.anon + r.file + r.shmem == r.total, "");
        final Resource.Rss m = Resource.parse(List.of("VmRSS:\t 100 kB", "RssAnon:\t 100 MB", "RssFile: abc kB"));
        check("a field the kernel did not print is -1", m.shmem == -1 && m.hwm == -1, m.shmem + " " + m.hwm);
        check("a value not in kB is -1", m.anon == -1, "" + m.anon);
        check("a value that is not a number is -1", m.file == -1, "" + m.file);
        check("a name is matched with its colon (VmRSSX is not VmRSS)", Resource.field(List.of("VmRSSX:\t 7 kB"), "VmRSS") == -1, "");
        final Object[] f = Resource.fields("p", m);
        check("fields: key names", f[0].equals("p_mb") && f[2].equals("p_anon_mb") && f[4].equals("p_file_mb") && f[6].equals("p_shmem_mb"), Arrays.toString(f));
        check("fields: a missing reading is null, not -1", f[3] == null && f[5] == null && f[7] == null, Arrays.toString(f));
        check("fields: a reading is in MiB", f[1] instanceof Double && Math.abs((Double) f[1] - 100 * 1024 / 1048576.0) < 1e-9, "" + f[1]);

        // ---- the live reader
        final Resource.Rss live = Resource.read();
        check("live reading: all five fields are present", live.total > 0 && live.anon > 0 && live.file > 0 && live.shmem >= 0 && live.hwm >= live.total,
            live.total + " " + live.anon + " " + live.file + " " + live.shmem + " " + live.hwm);
        check("live reading: anon + file + shmem is total within 4 MiB", Math.abs(live.anon + live.file + live.shmem - live.total) < (4L << 20),
            (live.anon + live.file + live.shmem) + " vs " + live.total);
        final byte[] blob = new byte[256 << 20];
        Arrays.fill(blob, (byte) 7);
        final Resource.Rss after = Resource.readAfterGc();
        check("live reading: touching 256 MiB raises RssAnon by at least 200 MiB (after a full GC)", after.anon - live.anon >= (200L << 20) && blob[blob.length - 1] == 7, (after.anon - live.anon) + " bytes");

        // ---- equality at four decimals, tmpfs refusal
        check("sameRecall4: 0.9876 and 0.98764 are equal at 4 decimals", Resource.sameRecall4(0.9876, 0.98764));
        check("sameRecall4: 0.9876 and 0.9877 differ", !Resource.sameRecall4(0.9876, 0.9877));
        boolean refusedTmp = false, refusedShm = false, diskOk = true;
        try { Resource.requireDisk(Paths.get("/tmp/x")); } catch (IOException e) { refusedTmp = true; }
        try { Resource.requireDisk(Paths.get("/dev/shm/x")); } catch (IOException e) { refusedShm = true; }
        try { Resource.requireDisk(Paths.get("~/build-scratch/own-vector-20261107/scratch")); } catch (IOException e) { diskOk = false; }
        check("scratch dir under /tmp is refused (tmpfs is RAM)", refusedTmp);
        check("scratch dir under /dev/shm is refused", refusedShm);
        check("a disk path is accepted", diskOk);

        // ---- flat serialize, load, identical results
        final Datasets ds = Datasets.load("synth-cluster-128", 3000, 100);
        for (final String quant : new String[] {"NONE", "SQ8", "BINARY"}) {
            final VecIndex idx = Registry.create("flat", ds.dim, ds.metric, Map.of("quant", quant, "rerankFactor", "5"));
            for (int i = 0; i < ds.base.length; i++) idx.add(i, ds.base[i]);
            Registry.build(idx);
            final Resource.Disk d = Resource.write(idx);
            check("flat " + quant + ": a serializer is found and a file at least the fp32 size is written", d != null && d.bytes > 3000L * ds.dim * 4, d == null ? "no serializer" : "" + d.bytes);
            final VecIndex fresh = Resource.load(d, true, 0);
            boolean same = true;
            String detail = "";
            for (int q = 0; q < ds.queries.length && same; q++) {
                final Hit[] x = idx.search(ds.queries[q], 10, null), y = fresh.search(ds.queries[q], 10, null);
                if (x.length != y.length) { same = false; detail = "query " + q + " lengths " + x.length + " vs " + y.length; break; }
                for (int j = 0; j < x.length; j++) if (x[j].id() != y[j].id()) { same = false; detail = "query " + q + " rank " + j + ": " + x[j].id() + " vs " + y[j].id(); break; }
            }
            check("flat " + quant + ": the reloaded object returns identical results for 100 queries", same, detail);
            check("flat " + quant + ": the reloaded object holds all vectors", fresh.size() == 3000, "" + fresh.size());
            Resource.deleteQuietly(d.file);
            check("flat " + quant + ": the temp file is gone", !Files.exists(d.file));
        }

        // ---- indexes without serialize and load
        final VecIndex g = Registry.create("graph", ds.dim, ds.metric, Map.of());
        check("graph: no serializer, write returns null", Resource.write(g) == null);
        check("graph: the reason names the class", Resource.why(g).contains("GraphIndex"), Resource.why(g));
        check("brute force: no serializer", Resource.write(Registry.create("brute", ds.dim, ds.metric, Map.of())) == null);

        // ---- Bench end to end on a small synthetic set (flat, graph, --reopen 0, mixed, build, a lying index)
        final String tag = System.getenv("OWNVEC_TAG");
        final String[] common = {"--dataset", "synth-cluster-128", "--n", "3000", "--nq", "300"};
        final Path r1 = w.resolve("results").resolve("flat.jsonl");
        bench(r1, cat(common, "recall", "--index", "flat", "--ctor", "quant=SQ8,rerankFactor=5"));
        final List<Map<String, String>> fr = rows(r1);
        final Map<String, String> fh = fr.get(0), fo = fr.get(fr.size() - 1);
        check("flat recall: the header line carries the reopen note", present(fh, "reopen_note") && fh.get("reopen_note").contains("warm page cache"), fh.toString());
        check("flat recall: the row is a recall row with the harness tag of the environment", fo.get("cmd").equals("recall") && (tag == null || tag.equals(fo.get("harness"))), fo.toString());
        check("flat recall: the reload is equal and reload_recall10 equals recall10", fo.get("reload_equal").equals("true") && fo.get("reload_recall10").equals(fo.get("recall10")), fo.get("reload_recall10") + " vs " + fo.get("recall10"));
        check("flat recall: disk_bytes is at least the fp32 size", present(fo, "disk_bytes") && Long.parseLong(fo.get("disk_bytes")) > 3000L * 128 * 4, fo.get("disk_bytes"));
        check("flat recall: load time, first query and 200 next queries are recorded", present(fo, "reopen_load_s") && present(fo, "reopen_first_q_us") && fo.get("reopen_next_n").equals("200") && present(fo, "reopen_next_p50_us"), fo.toString());
        check("flat recall: the RSS split at three points and the peak are recorded", present(fo, "rss_before_build_anon_mb") && present(fo, "rss_after_build_file_mb") && present(fo, "rss_after_sweep_shmem_mb")
            && present(fo, "rss_after_sweep_anon_mb") && present(fo, "rss_hwm_mb"), fo.toString());
        check("flat recall: the first build of the process is jvm_build_no 1", fo.get("jvm_build_no").equals("1"), fo.get("jvm_build_no"));
        check("flat recall: the scratch dir is empty afterwards", countFiles(scratch) == 0, "" + countFiles(scratch));

        final Path r2 = w.resolve("results").resolve("graph.jsonl");
        bench(r2, cat(common, "recall", "--index", "graph", "--sweep", "efSearch=50"));
        final Map<String, String> go = rows(r2).get(1);
        check("graph recall: disk and reopen fields are null with the reason", go.get("disk_bytes").equals("null") && go.get("reopen_why").contains("no serialize/load"), go.toString());
        check("graph recall: the RSS columns are there", present(go, "rss_after_sweep_anon_mb") && present(go, "rss_before_build_mb"), go.toString());
        check("graph recall: reload_equal is null, not true or false", go.get("reload_equal").equals("null"), go.get("reload_equal"));
        check("graph recall: the second build of the process is jvm_build_no 2", go.get("jvm_build_no").equals("2"), go.get("jvm_build_no"));

        final Path r3 = w.resolve("results").resolve("noreopen.jsonl");
        bench(r3, cat(common, "recall", "--index", "flat", "--ctor", "quant=NONE", "--reopen", "0"));
        final Map<String, String> no = rows(r3).get(1);
        check("--reopen 0: no reload, the reason says so", no.get("disk_bytes").equals("null") && no.get("reopen_why").equals("disabled by --reopen 0"), no.toString());

        final Path r4 = w.resolve("results").resolve("mixed.jsonl");
        bench(r4, cat(common, "mixed", "--index", "flat", "--ctor", "quant=SQ8", "--turns", "50"));
        final Map<String, String> mo = rows(r4).get(1);
        check("mixed: the RSS columns are there, and no disk column", present(mo, "rss_after_sweep_anon_mb") && present(mo, "rss_hwm_mb") && !mo.containsKey("disk_bytes"), mo.toString());

        final Path r5 = w.resolve("results").resolve("build.jsonl");
        bench(r5, cat(common, "build", "--index", "flat", "--ctor", "quant=SQ8"));
        final Map<String, String> bo = rows(r5).get(1);
        check("build: two RSS points, no third", present(bo, "rss_before_build_mb") && present(bo, "rss_after_build_anon_mb") && !bo.containsKey("rss_after_sweep_mb"), bo.toString());

        final Path r6 = w.resolve("results").resolve("lying.jsonl");
        String failure = "";
        try { bench(r6, cat(common, "recall", "--index", "com.humemai.vec.harness.Fix2Test$Lying")); }
        catch (IllegalStateException e) { failure = String.valueOf(e.getMessage()); }
        check("an index whose reload loses its vectors fails the run loudly", failure.startsWith("RELOAD MISMATCH"), failure);
        final List<Map<String, String>> lr = rows(r6);
        Map<String, String> fail = null;
        int recallRows = 0;
        for (final Map<String, String> x : lr) { if ("recall_fail".equals(x.get("cmd"))) fail = x; if ("recall".equals(x.get("cmd"))) recallRows++; }
        check("the failed run wrote a recall_fail row with two different recalls", fail != null && Double.parseDouble(fail.get("recall10_before")) != Double.parseDouble(fail.get("recall10_after_reload")), String.valueOf(fail));
        check("the failed run wrote no recall row", recallRows == 0, "" + recallRows);
        check("the failed run left no temp file", countFiles(scratch) == 0, "" + countFiles(scratch));

        // ---- the 1M dataset names (first rows only)
        check("sift128m resolves to the 1M directory", Datasets.dirOf("sift128m").toString().endsWith("/sift128-1000000"), String.valueOf(Datasets.dirOf("sift128m")));
        check("dbpedia1536m resolves to the 1M directory", Datasets.dirOf("dbpedia1536m").toString().endsWith("/dbpedia-openai3-1536-1000000"), String.valueOf(Datasets.dirOf("dbpedia1536m")));
        check("dbpedia768 still resolves to its 100k directory", Datasets.dirOf("dbpedia768").toString().endsWith("/dbpedia-openai3-768-100000"), String.valueOf(Datasets.dirOf("dbpedia768")));
        check("dbpedia256 resolves to its 100k directory", Datasets.dirOf("dbpedia256").toString().endsWith("/dbpedia-openai3-256-100000"), String.valueOf(Datasets.dirOf("dbpedia256")));
        final Datasets s1 = Datasets.load("sift128m", 100, 5);
        check("sift128m: 1000000 rows available, dim 128, L2, 100 rows read", s1.rowsAvailable == 1000000 && s1.dim == 128 && s1.metric == Metric.L2 && s1.base.length == 100 && s1.queries.length == 5,
            s1.rowsAvailable + " " + s1.dim + " " + s1.metric + " " + s1.base.length);
        final Datasets s2 = Datasets.load("dbpedia1536m", 10, 5);
        check("dbpedia1536m: 999000 rows available, dim 1536, cosine, 10 rows read", s2.rowsAvailable == 999000 && s2.dim == 1536 && s2.metric == Metric.COSINE && s2.base.length == 10 && s2.queries.length == 5,
            s2.rowsAvailable + " " + s2.dim + " " + s2.metric + " " + s2.base.length);

        // ---- memory-mapped base (fix2): rows equal the file, across the 1 GiB segment boundary, and the ground truth equals the heap path
        final Path sbase = Datasets.dirOf("sift128m").resolve("base.npy"), dbase = Datasets.dirOf("dbpedia1536m").resolve("base.npy");
        final Datasets mm1 = Datasets.load("sift128m", 1000, 5, true), mh = Datasets.load("sift128m", 1000, 5);
        boolean rowsOk = mm1.base == null && mm1.rowCount() == 1000 && mm1.rowsAvailable == 1000000;
        for (final int i : new int[] {0, 1, 500, 998, 999}) rowsOk &= Arrays.equals(mm1.row(i), Datasets.npyRow(sbase, i)) && Arrays.equals(mm1.row(i), mh.row(i));
        check("mmap sift128m: the base is not in the heap, 1000 rows, rows equal the file and the heap path", rowsOk);
        final Datasets mm2 = Datasets.load("dbpedia1536m", 200000, 5, true);
        boolean segOk = mm2.rowCount() == 200000;
        for (final int i : new int[] {0, 174761, 174762, 199999}) segOk &= Arrays.equals(mm2.row(i), Datasets.npyRow(dbase, i));
        check("mmap dbpedia1536m: rows on both sides of the 1 GiB segment boundary equal the file", segOk);
        final Datasets gm = Datasets.load("sift128m", 2000, 20, true), gh = Datasets.load("sift128m", 2000, 20);
        check("mmap: the exact ground truth equals the heap path (2000 rows, 20 queries)", Arrays.deepEquals(GroundTruth.compute(gm, 2000, 2), GroundTruth.compute(gh, 2000, 2)));
        final Path r7 = w.resolve("results").resolve("mmap.jsonl");
        bench(r7, "recall", "--dataset", "sift128m", "--n", "3000", "--nq", "300", "--index", "flat", "--ctor", "quant=NONE", "--mmap", "1");
        final Map<String, String> mo2 = rows(r7).get(1);
        check("Bench --mmap 1: an exact flat run on sift128m reaches recall 0.999 and its reload is equal", Double.parseDouble(mo2.get("recall10")) >= 0.999 && mo2.get("reload_equal").equals("true"), mo2.toString());

        System.out.println("FIX2 TEST DONE checks=" + checks + " failures=" + failures + " expected_checks=" + EXPECTED_CHECKS);
        System.exit(failures == 0 && checks >= EXPECTED_CHECKS ? 0 : 1);
    }

    /** common args followed by the command and its args: Bench takes the command first, so the command comes first in the result */
    static String[] cat(String[] common, String... cmdAndArgs) {
        final String[] out = new String[cmdAndArgs.length + common.length];
        System.arraycopy(cmdAndArgs, 0, out, 0, cmdAndArgs.length);
        System.arraycopy(common, 0, out, cmdAndArgs.length, common.length);
        return out;
    }
}
