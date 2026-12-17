import java.lang.foreign.Arena;
import java.lang.foreign.FunctionDescriptor;
import java.lang.foreign.Linker;
import java.lang.foreign.MemorySegment;
import java.lang.foreign.SymbolLookup;
import java.lang.foreign.ValueLayout;
import java.lang.invoke.MethodHandle;
import java.nio.file.Path;
import java.util.Arrays;

/**
 * Issue #649: the cost of one FFM downcall into the tiervec C library, on HotSpot and in a GraalVM native image. Plain javac, no build tool.
 * Prints one JSON line per case. Usage: FfmBench -Dffm.libdir=DIR ROWS HARNESS_LABEL [SEARCH_ITERS]
 */
public final class FfmBench {
    static final int DIM = 768, K = 10, BATCH = 100;
    static final ValueLayout.OfInt I = ValueLayout.JAVA_INT;
    static final ValueLayout.OfLong L = ValueLayout.JAVA_LONG;
    static final ValueLayout.OfFloat F = ValueLayout.JAVA_FLOAT;
    static final java.lang.foreign.AddressLayout P = ValueLayout.ADDRESS;

    static final Linker LINKER = Linker.nativeLinker();
    // static final, so the JIT and the native-image compiler see the handles as constants (a handle in a plain field is a much slower call)
    static final SymbolLookup TV = SymbolLookup.libraryLookup(Path.of(System.getProperty("ffm.libdir"), "libtiervec_c.so"), Arena.global());
    static final SymbolLookup SHIM = SymbolLookup.libraryLookup(Path.of(System.getProperty("ffm.libdir"), "libffmshim.so"), Arena.global());
    static final MethodHandle EMPTY = h(SHIM, "ffm_empty", FunctionDescriptor.of(I));
    static final MethodHandle EMPTY_CRIT = h(SHIM, "ffm_empty", FunctionDescriptor.of(I), Linker.Option.critical(false));

    /** the handle without an address: built when the class is initialized (at image build time for native image), the address comes with each call */
    static final class Late {
        static final MethodHandle EMPTY_ADDR = Linker.nativeLinker().downcallHandle(FunctionDescriptor.of(ValueLayout.JAVA_INT));
        static final MethodHandle RERANK = D(ValueLayout.JAVA_INT, ValueLayout.ADDRESS, ValueLayout.JAVA_LONG, ValueLayout.ADDRESS, ValueLayout.JAVA_LONG, ValueLayout.JAVA_LONG, ValueLayout.ADDRESS, ValueLayout.ADDRESS);
        static final MethodHandle FLAT_NEW = D(ValueLayout.JAVA_INT, ValueLayout.JAVA_LONG, ValueLayout.JAVA_INT, ValueLayout.JAVA_INT, ValueLayout.JAVA_LONG, ValueLayout.JAVA_INT, ValueLayout.ADDRESS);
        static final MethodHandle FLAT_ADD = D(ValueLayout.JAVA_INT, ValueLayout.ADDRESS, ValueLayout.JAVA_LONG, ValueLayout.ADDRESS, ValueLayout.JAVA_LONG);
        static final MethodHandle FLAT_SEARCH = D(ValueLayout.JAVA_INT, ValueLayout.ADDRESS, ValueLayout.ADDRESS, ValueLayout.JAVA_LONG, ValueLayout.JAVA_LONG, ValueLayout.ADDRESS, ValueLayout.ADDRESS, ValueLayout.ADDRESS, ValueLayout.ADDRESS);
        static final MethodHandle FLAT_SIZE = D(ValueLayout.JAVA_LONG, ValueLayout.ADDRESS);
        static final MethodHandle FLAT_FREE = Linker.nativeLinker().downcallHandle(FunctionDescriptor.ofVoid(ValueLayout.ADDRESS));

        /** a handle that takes the function address as its first argument */
        static MethodHandle D(java.lang.foreign.MemoryLayout ret, java.lang.foreign.MemoryLayout... args) {
            return Linker.nativeLinker().downcallHandle(FunctionDescriptor.of(ret, args));
        }
    }

    static MethodHandle h(SymbolLookup lk, String name, FunctionDescriptor fd, Linker.Option... o) {
        return LINKER.downcallHandle(lk.find(name).orElseThrow(() -> new IllegalStateException("no symbol " + name)), fd, o);
    }

    /** splitmix64 of seed + i, the same generator as the Rust side (bench/ffm-downcall/rust/src/lib.rs). */
    static void gen(long seed, MemorySegment seg, long floatOffset) {
        long s = seed * 0x9E3779B97F4A7C15L;
        for (int i = 0; i < DIM; i++) {
            s += 0x9E3779B97F4A7C15L;
            long z = s;
            z = (z ^ (z >>> 30)) * 0xBF58476D1CE4E5B9L;
            z = (z ^ (z >>> 27)) * 0x94D049BB133111EBL;
            z ^= z >>> 31;
            seg.setAtIndex(F, floatOffset + i, ((float) (z >>> 40)) / 8388608.0f - 1.0f);
        }
    }

    static void report(String harness, String rows, String cse, long[] ns, int per) {
        Arrays.sort(ns);
        double med = ns[ns.length / 2] / (double) per;
        double p99 = ns[Math.min(ns.length - 1, ns.length * 99 / 100)] / (double) per;
        System.out.printf(java.util.Locale.ROOT, "{\"harness\":\"%s\",\"case\":\"%s\",\"rows\":%s,\"samples\":%d,\"per_sample_calls\":%d,\"median_ns\":%.1f,\"p99_ns\":%.1f}%n",
                harness, cse, rows, ns.length, per, med, p99);
        System.out.flush();
    }

    public static void main(String[] a) throws Throwable {
        int rows = Integer.parseInt(a[0]);
        String label = a[1];
        int iters = a.length > 2 ? Integer.parseInt(a[2]) : 300;
        try (Arena arena = Arena.ofConfined()) {

            MemorySegment A_RERANK = SHIM.find("ffm_rerank").orElseThrow(), A_NEW = TV.find("tv_flat_new").orElseThrow(), A_ADD = TV.find("tv_flat_add").orElseThrow(),
                    A_SEARCH = TV.find("tv_flat_search").orElseThrow(), A_SIZE = TV.find("tv_flat_size").orElseThrow(), A_FREE = TV.find("tv_flat_free").orElseThrow();

            // segments, allocated once
            MemorySegment hOut = arena.allocate(8);
            MemorySegment vec = arena.allocate(4L * DIM, 64);
            int nq = 64;
            MemorySegment queries = arena.allocate(4L * DIM * nq, 64);
            for (int q = 0; q < nq; q++) gen(1_000_000_000L + q, queries, (long) q * DIM);
            MemorySegment q = arena.allocate(4L * DIM, 64);
            MemorySegment batch = arena.allocate(4L * DIM * BATCH, 64);
            for (int i = 0; i < BATCH; i++) gen(7_000_000L + i, batch, (long) i * DIM);
            MemorySegment ids = arena.allocate(8L * K, 8);
            MemorySegment scores = arena.allocate(4L * K, 4);
            MemorySegment outN = arena.allocate(8, 8);

            // the clock itself: two back-to-back nanoTime calls
            long[] s = new long[20000];
            for (int r = 0; r < 120000; r++) {
                long t0 = System.nanoTime();
                long t1 = System.nanoTime();
                if (r >= 100000) s[r - 100000] = t1 - t0;
            }
            report(label, "0", "nanotime_pair", s, 1);

            // (a) empty downcall, batches of 1000 (the clock costs about as much as the call)
            // two loops that name the static final handles directly: a handle chosen through a local variable is not a constant
            for (int variant = 0; variant < 2; variant++) {
                long[] e = new long[2000];
                int sink = 0;
                for (int r = 0; r < 2100; r++) {
                    long t0 = System.nanoTime();
                    if (variant == 0) for (int j = 0; j < 1000; j++) sink += (int) EMPTY.invokeExact();
                    else for (int j = 0; j < 1000; j++) sink += (int) EMPTY_CRIT.invokeExact();
                    long t1 = System.nanoTime();
                    if (r >= 100) e[r - 100] = t1 - t0;
                }
                if (sink != 0) throw new IllegalStateException();
                report(label, "0", variant == 0 ? "empty" : "empty_critical", e, 1000);
            }

            // (a2) the same empty call through a handle built before run time, with the address as the first argument
            MemorySegment emptyAddr = SHIM.find("ffm_empty").orElseThrow();
            long[] e2 = new long[2000];
            int sink2 = 0;
            for (int r = 0; r < 2100; r++) {
                long t0 = System.nanoTime();
                for (int j = 0; j < 1000; j++) sink2 += (int) Late.EMPTY_ADDR.invokeExact(emptyAddr);
                long t1 = System.nanoTime();
                if (r >= 100) e2[r - 100] = t1 - t0;
            }
            if (sink2 != 0) throw new IllegalStateException();
            report(label, "0", "empty_addr_arg", e2, 1000);

            // build the index through the C interface: 1M adds of 768 floats, SQ8, cosine
            int rc = (int) Late.FLAT_NEW.invokeExact(A_NEW, (long) DIM, 0, 1, 0L, 2, hOut);
            if (rc != 0) throw new IllegalStateException("tv_flat_new " + rc);
            MemorySegment idx = hOut.get(P, 0);
            long b0 = System.nanoTime();
            for (int i = 0; i < rows; i++) {
                gen(i, vec, 0);
                rc = (int) Late.FLAT_ADD.invokeExact(A_ADD, idx, (long) i, vec, (long) DIM);
                if (rc != 0) throw new IllegalStateException("tv_flat_add " + rc);
            }
            System.err.printf("built %d rows in %.1f s%n", rows, (System.nanoTime() - b0) / 1e9);
            long size = (long) Late.FLAT_SIZE.invokeExact(A_SIZE, idx);
            if (size != rows) throw new IllegalStateException("size " + size);

            // (b) flat search: 768-float query, k = 10, ids and scores out
            long[] ss = new long[iters];
            for (int r = 0; r < 30 + iters; r++) {
                MemorySegment.copy(queries, (long) (r % nq) * DIM * 4, q, 0, 4L * DIM);
                long t0 = System.nanoTime();
                rc = (int) Late.FLAT_SEARCH.invokeExact(A_SEARCH, idx, q, (long) DIM, (long) K, MemorySegment.NULL, ids, scores, outN);
                long t1 = System.nanoTime();
                if (rc != 0 || outN.get(L, 0) != K) throw new IllegalStateException("search " + rc);
                if (r >= 30) ss[r - 30] = t1 - t0;
            }
            long top = ids.get(L, 0);
            report(label, Integer.toString(rows), "search_flat_sq8", ss, 1);

            // (c) rerank-sized call: one query and 100 vectors of 768 floats in one segment, top 10 out (shim stand-in)
            long[] rr = new long[20000];
            for (int r = 0; r < 22000; r++) {
                MemorySegment.copy(queries, (long) (r % nq) * DIM * 4, q, 0, 4L * DIM);
                long t0 = System.nanoTime();
                rc = (int) Late.RERANK.invokeExact(A_RERANK, q, (long) DIM, batch, (long) BATCH, (long) K, ids, scores);
                long t1 = System.nanoTime();
                if (rc != K) throw new IllegalStateException("rerank " + rc);
                if (r >= 2000) rr[r - 2000] = t1 - t0;
            }
            report(label, "0", "rerank_100x768", rr, 1);

            Late.FLAT_FREE.invokeExact(A_FREE, idx);
            System.err.println("last top id of the search check: " + top);
        }
    }
}
