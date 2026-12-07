// REMOVE WHEN: the exact-scan-microbench-20261106 study (README.md in the folder above) is reported or dropped.
// ScanBench KIND N THREADS DIM BASE_NPY Q_NPY IDS_OUT: ONE process = one cell. KIND: scalar | vec | graph. Brute-force top-10 over N in-memory float vectors (768-d: the first 768 coordinates of the
// 1536-d dbpedia-openai3 cell, renormalised in double, as exact-vs-graph-agent-memory-20261101/am_exact.py data does; 1536-d: as stored). WRITTEN 2026-11-06, NOT COMPILED, NOT RUN (the dry run compiles it).
//   scalar : a plain Java loop (no jvector, no Vector API call of ours). metrics cos (dot, |a|^2, |b|^2 in one pass) and dot.
//   vec    : jvector VectorUtil.cosine / VectorUtil.dotProduct over VectorFloat (the provider jvector picked is printed: PanamaVectorizationProvider = Vector API; DefaultVectorizationProvider = scalar).
//            THREADS > 1 splits the rows into THREADS equal ranges on a fixed pool (per-thread top-10, merged); THREADS = 1 runs inline on the main thread.
//   graph  : jvector in-memory graph (GraphIndexBuilder with the java-layer parameters M 32, beam 100, overflow 1.2, alpha 1.2), GraphSearcher.search with exact float scores, topK 10, rerankK 100 (ArcadeDB's efSearch).
// Output: lines INFO / PHASE / RESULT / CHECK on stdout. PHASE lines carry an epoch (ms) and /proc/self/status VmRSS, RssAnon, RssFile, VmHWM, Java heap used (after System.gc() on the phases named *_gc).
import io.github.jbellis.jvector.graph.*;
import io.github.jbellis.jvector.graph.similarity.*;
import io.github.jbellis.jvector.util.Bits;
import io.github.jbellis.jvector.vector.VectorSimilarityFunction;
import io.github.jbellis.jvector.vector.VectorUtil;
import io.github.jbellis.jvector.vector.VectorizationProvider;
import io.github.jbellis.jvector.vector.types.VectorFloat;
import io.github.jbellis.jvector.vector.types.VectorTypeSupport;
import java.io.*;
import java.lang.management.ManagementFactory;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.nio.channels.FileChannel;
import java.nio.file.*;
import java.util.*;
import java.util.concurrent.*;
import java.util.stream.IntStream;

public class ScanBench {
  static final int K = 10;
  static final VectorTypeSupport VTS = VectorizationProvider.getInstance().getVectorTypeSupport();

  static String status(String key) {
    try { for (String l : Files.readAllLines(Paths.get("/proc/self/status"))) if (l.startsWith(key + ":")) return l.substring(key.length() + 1).trim().split("\\s+")[0]; } catch (IOException e) { }
    return "NA";
  }
  static void phase(String name, boolean gc) {
    if (gc) System.gc();
    Runtime rt = Runtime.getRuntime();
    System.out.println("PHASE " + name + " epoch_ms " + System.currentTimeMillis() + " vmrss_kb " + status("VmRSS") + " rssanon_kb " + status("RssAnon") + " rssfile_kb " + status("RssFile") + " vmhwm_kb " + status("VmHWM")
        + " heap_used_mb " + (rt.totalMemory() - rt.freeMemory()) / 1048576 + " heap_committed_mb " + rt.totalMemory() / 1048576 + (gc ? " after_gc 1" : " after_gc 0"));
    System.out.flush();
  }
  static void hwmReset() { try { Files.write(Paths.get("/proc/self/clear_refs"), "5".getBytes()); } catch (IOException e) { } }

  /** rows [0, n) of a C-order float32 .npy of width srcDim, first dim coordinates, renormalised in double when dim != srcDim. */
  static float[][] load(String path, int n, int dim) throws IOException {
    try (FileChannel ch = FileChannel.open(Paths.get(path), StandardOpenOption.READ)) {
      ByteBuffer h = ByteBuffer.allocate(4096); ch.read(h, 0); h.flip();
      if (h.get(0) != (byte) 0x93 || h.get(1) != 'N') throw new IOException("not an npy file: " + path);
      int hlen = (h.get(8) & 0xff) | ((h.get(9) & 0xff) << 8); int off = 10 + hlen;
      byte[] hb = new byte[hlen]; h.position(10); h.get(hb); String hs = new String(hb);
      if (!hs.contains("<f4") || hs.contains("'fortran_order': True")) throw new IOException("need little-endian float32 C order: " + hs);
      java.util.regex.Matcher m = java.util.regex.Pattern.compile("\\((\\d+),\\s*(\\d+)\\)").matcher(hs); if (!m.find()) throw new IOException("no shape in " + hs);
      long rows = Long.parseLong(m.group(1)); int srcDim = Integer.parseInt(m.group(2));
      if (n > rows || dim > srcDim) throw new IOException("need " + n + " x " + dim + ", file has " + rows + " x " + srcDim);
      float[][] out = new float[n][]; int chunk = 1000; ByteBuffer bb = ByteBuffer.allocate(chunk * srcDim * 4).order(ByteOrder.LITTLE_ENDIAN); float[] row = new float[srcDim];
      for (int s = 0; s < n; s += chunk) {
        int c = Math.min(chunk, n - s); bb.clear(); bb.limit(c * srcDim * 4); long pos = off + (long) s * srcDim * 4;
        while (bb.hasRemaining()) if (ch.read(bb, pos + bb.position()) < 0) throw new IOException("short read");
        bb.flip(); java.nio.FloatBuffer fb = bb.asFloatBuffer();
        for (int i = 0; i < c; i++) {
          fb.get(row); float[] v = new float[dim];
          if (dim == srcDim) System.arraycopy(row, 0, v, 0, dim);
          else { double sq = 0; for (int j = 0; j < dim; j++) sq += (double) row[j] * row[j]; double nr = Math.sqrt(sq); for (int j = 0; j < dim; j++) v[j] = (float) (row[j] / nr); }
          out[s + i] = v;
        }
      }
      return out;
    }
  }

  // ---- top-K: sorted descending arrays, insertion only when better than the current worst
  static final class Top { final float[] s = new float[K]; final int[] id = new int[K]; int n = 0;
    void reset() { n = 0; }
    void offer(float sc, int i) {
      if (n == K && sc <= s[K - 1]) return;
      int p = n < K ? n++ : K - 1;
      while (p > 0 && s[p - 1] < sc) { s[p] = s[p - 1]; id[p] = id[p - 1]; p--; }
      s[p] = sc; id[p] = i;
    } }

  interface Scorer { float score(int row); }
  static void scan(Scorer sc, int from, int to, Top t) { for (int i = from; i < to; i++) t.offer(sc.score(i), i); }

  static float scalarCos(float[] a, float[] b) { float d = 0, na = 0, nb = 0; for (int i = 0; i < a.length; i++) { float x = a[i], y = b[i]; d += x * y; na += x * x; nb += y * y; } return (na == 0 || nb == 0) ? 0f : (float) (d / Math.sqrt((double) na * nb)); }
  static float scalarDot(float[] a, float[] b) { float d = 0; for (int i = 0; i < a.length; i++) d += a[i] * b[i]; return d; }

  public static void main(String[] a) throws Exception {
    final String kind = a[0]; final int n = Integer.parseInt(a[1]), threads = Integer.parseInt(a[2]), dim = Integer.parseInt(a[3]); final String basePath = a[4], qPath = a[5], idsOut = a[6];
    final int NQ = 200, MAXQ = Integer.getInteger("sb.maxq", 1000); final double WARM_S = Double.parseDouble(System.getProperty("sb.warm_s", "3")), BUDGET_S = Double.parseDouble(System.getProperty("sb.budget_s", "8"));
    info(kind, n, threads, dim);
    hwmReset(); phase("start", false);
    long t0 = System.nanoTime(); final float[][] base = load(basePath, n, dim); final float[][] qf = load(qPath, NQ, dim);
    System.out.println("INFO load_s " + (System.nanoTime() - t0) / 1e9); phase("loaded_gc", true);
    final VectorFloat<?>[] bv = new VectorFloat<?>[n], qv = new VectorFloat<?>[NQ];
    if (!kind.equals("scalar")) { for (int i = 0; i < n; i++) bv[i] = VTS.createFloatVector(base[i]); for (int i = 0; i < NQ; i++) qv[i] = VTS.createFloatVector(qf[i]); }
    phase("prepared_gc", true);
    final PrintWriter ids = new PrintWriter(new FileWriter(idsOut));
    boolean ok = true;
    if (kind.equals("graph")) {
      final VectorSimilarityFunction VSF = VectorSimilarityFunction.COSINE; final List<VectorFloat<?>> list = Arrays.asList(bv);
      final RandomAccessVectorValues ravv = new ListRandomAccessVectorValues(list, dim);
      final int cpus = Runtime.getRuntime().availableProcessors(); final ForkJoinPool pool = new ForkJoinPool(cpus);
      hwmReset(); phase("build_start", false); long b0 = System.nanoTime(); long c0 = cpuNs();
      final BuildScoreProvider bsp = BuildScoreProvider.randomAccessScoreProvider(ravv, VSF);
      final GraphIndexBuilder builder = new GraphIndexBuilder(bsp, dim, 32, 100, 1.2f, 1.2f, false, true, pool, pool);
      pool.submit(() -> IntStream.range(0, n).parallel().forEach(i -> builder.addGraphNode(i, bv[i]))).join();
      pool.submit(builder::cleanup).join();
      final ImmutableGraphIndex graph = builder.getGraph(); double bs = (System.nanoTime() - b0) / 1e9;
      System.out.println("RESULT build_s " + bs + " s"); System.out.println("RESULT build_cpu_s " + (cpuNs() - c0) / 1e9 + " s"); System.out.println("INFO build_pool_cpus " + cpus);
      phase("build_end", false); phase("built_gc", true);
      final GraphSearcher gs = new GraphSearcher(graph);
      Scorer unused = null;
      ok &= run("graph", n, 1, qv.length, ids, q -> {
        final VectorFloat<?> qq = qv[q]; final ScoreFunction.ExactScoreFunction fp = o -> VSF.compare(qq, bv[o]);
        final SearchResult r = gs.search(new DefaultSearchScoreProvider(fp), K, 100, 0.0f, 0.0f, Bits.ALL); final SearchResult.NodeScore[] ns = r.getNodes();
        final int[] out = new int[K]; Arrays.fill(out, -1); for (int i = 0; i < ns.length && i < K; i++) out[i] = ns[i].node; return out; }, WARM_S, BUDGET_S, MAXQ, null);
    } else {
      final String[] metrics = {"cos", "dot"};
      for (String metric : metrics) {
        final boolean cos = metric.equals("cos");
        final Top[] tops = new Top[threads]; for (int i = 0; i < threads; i++) tops[i] = new Top();
        final ExecutorService ex = threads > 1 ? Executors.newFixedThreadPool(threads) : null;
        final int per = (n + threads - 1) / threads;
        java.util.function.IntFunction<int[]> query = q -> {
          final float[] qa = qf[q]; final VectorFloat<?> qb = qv[q];
          final java.util.function.IntFunction<Scorer> mk = q2 -> kind.equals("scalar")
              ? (cos ? (r -> scalarCos(qa, base[r])) : (r -> scalarDot(qa, base[r])))
              : (cos ? (r -> VectorUtil.cosine(qb, bv[r])) : (r -> VectorUtil.dotProduct(qb, bv[r])));
          final Scorer sc = mk.apply(q);
          if (threads == 1) { tops[0].reset(); scan(sc, 0, n, tops[0]); return copy(tops[0]); }
          try {
            List<Callable<Object>> jobs = new ArrayList<>();
            for (int t = 0; t < threads; t++) { final int tt = t; jobs.add(() -> { tops[tt].reset(); scan(sc, Math.min(n, tt * per), Math.min(n, (tt + 1) * per), tops[tt]); return null; }); }
            for (Future<Object> f : ex.invokeAll(jobs)) f.get();
          } catch (Exception e) { throw new RuntimeException(e); }
          Top m = new Top(); for (Top t : tops) for (int i = 0; i < t.n; i++) m.offer(t.s[i], t.id[i]); return copy(m);
        };
        ok &= run(metric, n, threads, NQ, ids, q -> query.apply(q), WARM_S, BUDGET_S, MAXQ, metric);
        if (ex != null) ex.shutdownNow();
      }
    }
    ids.close(); phase("end_gc", true);
    System.out.println(ok ? "CHECK ok " + kind + " n " + n + " t " + threads + " dim " + dim : "CHECK FAIL " + kind);
    System.out.flush(); System.exit(ok ? 0 : 1);
  }
  static int[] copy(Top t) { int[] o = new int[K]; Arrays.fill(o, -1); System.arraycopy(t.id, 0, o, 0, t.n); return o; }
  static long cpuNs() { return ((com.sun.management.OperatingSystemMXBean) ManagementFactory.getOperatingSystemMXBean()).getProcessCpuTime(); }

  interface Q { int[] q(int i); }
  /** warm-up for WARM_S seconds (at least 5 queries), then up to MAXQ timed queries or BUDGET_S seconds (at least 20 timed queries, so a 1M scan cell still gets 20); prints RESULT <prefix>_... lines and the ids of the first 50 timed queries. */
  static boolean run(String name, int n, int threads, int nq, PrintWriter ids, Q q, double warmS, double budgetS, int maxq, String metric) {
    String p = metric == null ? name : metric; long w0 = System.nanoTime(); int w = 0;
    while (w < 5 || (System.nanoTime() - w0) / 1e9 < warmS) { q.q(w % nq); w++; }
    hwmReset(); phase(p + "_timed_start", false);
    long[] lat = new long[maxq]; int cnt = 0; long c0 = cpuNs(), s0 = System.nanoTime(); int[][] first = new int[50][];
    while (cnt < maxq && ((System.nanoTime() - s0) / 1e9 < budgetS || cnt < 20)) { long a = System.nanoTime(); int[] r = q.q(cnt % nq); lat[cnt] = System.nanoTime() - a; if (cnt < 50) first[cnt] = r; cnt++; }
    long wall = System.nanoTime() - s0, cpu = cpuNs() - c0; phase(p + "_timed_end", false);
    long[] l = Arrays.copyOf(lat, cnt); Arrays.sort(l);
    System.out.println("RESULT " + p + "_queries " + cnt + " n");
    System.out.println("RESULT " + p + "_lat_p50_us " + l[cnt / 2] / 1e3 + " us"); System.out.println("RESULT " + p + "_lat_p95_us " + l[(int) Math.min(cnt - 1, Math.floor(cnt * 0.95))] / 1e3 + " us");
    System.out.println("RESULT " + p + "_lat_p99_us " + l[(int) Math.min(cnt - 1, Math.floor(cnt * 0.99))] / 1e3 + " us");
    System.out.println("RESULT " + p + "_qps " + cnt / (wall / 1e9) + " q/s"); System.out.println("RESULT " + p + "_us_per_row_p50 " + l[cnt / 2] / 1e3 / n + " us");
    System.out.println("RESULT " + p + "_cpu_s_per_query " + cpu / 1e9 / cnt + " s"); System.out.println("RESULT " + p + "_threads " + threads + " n");
    for (int i = 0; i < 50 && first[i] != null; i++) ids.println(p + " " + i + " " + Arrays.toString(first[i]).replaceAll("[\\[\\] ]", ""));
    return cnt >= 20;
  }

  static void info(String kind, int n, int threads, int dim) {
    System.out.println("INFO cell kind " + kind + " n " + n + " threads " + threads + " dim " + dim + " raw_mb " + (long) n * dim * 4 / 1048576.0);
    System.out.println("INFO java " + System.getProperty("java.vm.name") + " " + System.getProperty("java.runtime.version") + " vendor " + System.getProperty("java.vendor") + " os_arch " + System.getProperty("os.arch"));
    System.out.println("INFO jvm_args " + ManagementFactory.getRuntimeMXBean().getInputArguments());
    System.out.println("INFO cpus_seen " + Runtime.getRuntime().availableProcessors() + " affinity " + status("Cpus_allowed_list"));
    System.out.println("INFO jvector_provider " + VectorizationProvider.getInstance().getClass().getName());
    try { jdk.incubator.vector.VectorSpecies<Float> sp = jdk.incubator.vector.FloatVector.SPECIES_PREFERRED; System.out.println("INFO vector_api_species_preferred " + sp + " lanes " + sp.length() + " bits " + sp.vectorBitSize()); }
    catch (Throwable t) { System.out.println("INFO vector_api_species_preferred UNAVAILABLE " + t); }
    try { com.sun.management.HotSpotDiagnosticMXBean hs = ManagementFactory.getPlatformMXBean(com.sun.management.HotSpotDiagnosticMXBean.class);
      for (String f : new String[] {"UseAVX", "UseSSE", "MaxVectorSize", "UseSuperWord", "UseFMA", "TieredStopAtLevel", "UseCompactObjectHeaders", "UseParallelGC", "UseG1GC", "UseSerialGC", "UseZGC"}) { try { System.out.println("INFO vmflag " + f + " " + hs.getVMOption(f).getValue()); } catch (Throwable t) { } } }
    catch (Throwable t) { System.out.println("INFO vmflags UNAVAILABLE " + t); }
    try { for (String l : Files.readAllLines(Paths.get("/proc/cpuinfo"))) if (l.startsWith("model name")) { System.out.println("INFO cpu_" + l.replace("\t", "").replace(": ", " ")); break; }
      for (String l : Files.readAllLines(Paths.get("/proc/cpuinfo"))) if (l.startsWith("flags") || l.startsWith("Features")) { StringBuilder sb = new StringBuilder(); for (String f : l.split("\\s+")) if (f.matches("avx.*|fma|sse4.*|asimd|neon|sve.*|amx.*")) sb.append(f).append(' '); System.out.println("INFO cpu_isa " + sb); break; } }
    catch (IOException e) { }
  }
}
