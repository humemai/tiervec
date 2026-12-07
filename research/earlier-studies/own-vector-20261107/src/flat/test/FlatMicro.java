package com.humemai.vec;

import java.io.ByteArrayInputStream;
import java.io.ByteArrayOutputStream;
import java.util.Arrays;
import java.util.HashSet;
import java.util.Locale;
import java.util.Random;
import java.util.Set;

/**
 * Throughput micro report, one jsonl row per (quant, sq8 kernel, rerank, n, dim). Single thread, cosine, k=10, random normalized vectors
 * (seed fixed), 100 distinct queries cycled; warm-up 20 queries; the timed loop stops after 1.5 s or 300 queries (at least 30).
 * Descriptive only: laptop, not the timed-study protocol. recall is against the exact fp32 index on the same random data (isotropic random
 * data is a hard case for quantizers; real embeddings are easier). Args: [dims, comma list] [ns, comma list]. The scalar twin is measured
 * by running the same class with -Dhumemai.vec.scalar=true (the row says vector=false).
 */
public final class FlatMicro {
    public static void main(String[] args) throws Exception {
        int[] dims = args.length > 0 ? Arrays.stream(args[0].split(",")).mapToInt(Integer::parseInt).toArray() : new int[] {128, 768};
        int[] ns = args.length > 1 ? Arrays.stream(args[1].split(",")).mapToInt(Integer::parseInt).toArray() : new int[] {10000, 100000};
        int k = 10, nq = 100;
        for (int dim : dims) {
            for (int n : ns) {
                Random r = new Random(1234L + dim * 31L + n);
                float[][] qs = new float[nq][];
                for (int i = 0; i < nq; i++) qs[i] = FlatCorrectnessTest.unit(r, dim);
                Hit[][] truth = new Hit[nq][];
                FlatIndex exact = build(dim, n, Quant.NONE, 0, Sq8Kernel.DEFAULT);
                for (int i = 0; i < nq; i++) truth[i] = exact.search(qs[i], k, null);
                row("NONE", "-", exact, qs, truth, n, dim, k, 0);
                exact = null;
                for (Sq8Kernel kv : Sq8Kernel.values()) row("SQ8", kv.name(), build(dim, n, Quant.SQ8, 5, kv), qs, truth, n, dim, k, 5);
                row("BINARY", "-", build(dim, n, Quant.BINARY, 10, Sq8Kernel.DEFAULT), qs, truth, n, dim, k, 10);
                row("BINARY", "-", build(dim, n, Quant.BINARY, 40, Sq8Kernel.DEFAULT), qs, truth, n, dim, k, 40);
            }
        }
        // serialize and load throughput, one row
        int sd = 128, sn = 100000;
        FlatIndex idx = build(sd, sn, Quant.SQ8, 5, Sq8Kernel.DEFAULT);
        ByteArrayOutputStream bos = new ByteArrayOutputStream(sn * (sd * 4 + 8) + 1024);
        long t0 = System.nanoTime();
        idx.serialize(bos);
        long t1 = System.nanoTime();
        FlatIndex back = FlatIndex.load(new ByteArrayInputStream(bos.toByteArray()));
        long t2 = System.nanoTime();
        System.out.println(String.format(Locale.ROOT,
                "{\"index\":\"flat\",\"op\":\"serialize_load\",\"quant\":\"SQ8\",\"n\":%d,\"dim\":%d,\"bytes\":%d,\"serialize_ms\":%.1f,\"load_ms\":%.1f,\"loaded_size\":%d,\"vector\":%b}",
                sn, sd, bos.size(), (t1 - t0) / 1e6, (t2 - t1) / 1e6, back.size(), Kernels.VECTOR));
        // compaction time, one row: 100k slots, 70% dead
        for (int i = 0; i < sn; i++) if (i % 10 < 7) idx.delete(i);
        long c0 = System.nanoTime();
        idx.compact();
        System.out.println(String.format(Locale.ROOT,
                "{\"index\":\"flat\",\"op\":\"compact\",\"quant\":\"SQ8\",\"slots_before\":%d,\"live\":%d,\"compact_ms\":%.1f,\"vector\":%b}", sn, idx.size(),
                (System.nanoTime() - c0) / 1e6, Kernels.VECTOR));
    }

    /** same seed per (dim, n) so every index holds the same vectors */
    static FlatIndex build(int dim, int n, Quant qt, int rerank, Sq8Kernel kv) {
        Random r = new Random(99L + dim * 31L + n);
        FlatIndex idx = new FlatIndex(dim, Metric.COSINE, qt, rerank, kv);
        for (int i = 0; i < n; i++) idx.add(i, FlatCorrectnessTest.unit(r, dim));
        return idx;
    }

    static void row(String name, String kernel, FlatIndex idx, float[][] qs, Hit[][] truth, int n, int dim, int k, int rerank) {
        int nq = qs.length;
        for (int i = 0; i < 20; i++) idx.search(qs[i % nq], k, null);
        long[] lat = new long[300];
        int cnt = 0;
        long t0 = System.nanoTime();
        while (cnt < 300 && (cnt < 30 || System.nanoTime() - t0 < 1_500_000_000L)) {
            long a = System.nanoTime();
            idx.search(qs[cnt % nq], k, null);
            lat[cnt++] = System.nanoTime() - a;
        }
        long total = System.nanoTime() - t0;
        double rec = 0;
        for (int i = 0; i < nq; i++) {
            Set<Long> t = new HashSet<>();
            for (Hit h : truth[i]) t.add(h.id());
            int hit = 0;
            for (Hit h : idx.search(qs[i], k, null)) if (t.contains(h.id())) hit++;
            rec += hit / (double) k;
        }
        rec /= nq;
        long[] s = Arrays.copyOf(lat, cnt);
        Arrays.sort(s);
        System.out.println(String.format(Locale.ROOT,
                "{\"index\":\"flat\",\"quant\":\"%s\",\"sq8_kernel\":\"%s\",\"rerank_factor\":%d,\"n\":%d,\"dim\":%d,\"k\":%d,\"metric\":\"cosine\",\"vector\":%b,\"queries\":%d,\"qps\":%.1f,\"ns_per_vec\":%.3f,\"p50_us\":%.1f,\"p99_us\":%.1f,\"recall_at_10\":%.4f,\"bytes_held\":%d,\"data\":\"random-normal-unit\"}",
                name, kernel, rerank, n, dim, k, Kernels.VECTOR, cnt, cnt / (total / 1e9), (double) total / cnt / n, s[cnt / 2] / 1e3, s[Math.min(cnt - 1, (int) (cnt * 0.99))] / 1e3, rec, idx.bytesHeld()));
        System.out.flush();
    }
}
