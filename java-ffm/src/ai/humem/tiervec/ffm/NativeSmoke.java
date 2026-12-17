package ai.humem.tiervec.ffm;

import java.lang.foreign.Arena;
import java.lang.foreign.FunctionDescriptor;
import java.lang.foreign.Linker;
import java.lang.foreign.MemorySegment;
import java.lang.foreign.SymbolLookup;
import java.lang.foreign.ValueLayout;
import java.lang.invoke.MethodHandle;

/** Loads the library of this platform from the class path and runs a flat index through downcalls: new, add 100 vectors, search. */
public final class NativeSmoke {
    private static final Linker LINKER = Linker.nativeLinker();
    private static final ValueLayout.OfLong I64 = ValueLayout.JAVA_LONG;

    private static MethodHandle fn(SymbolLookup lib, String name, FunctionDescriptor d) {
        return LINKER.downcallHandle(lib.find(name).orElseThrow(() -> new IllegalStateException("missing symbol " + name)), d);
    }

    public static void main(String[] args) throws Throwable {
        SymbolLookup lib = TiervecNative.load();
        System.out.println("platform " + TiervecNative.platform());
        int version = (int) fn(lib, "tv_api_version", FunctionDescriptor.of(ValueLayout.JAVA_INT)).invokeExact();
        System.out.println("tv_api_version 0x" + Integer.toHexString(version));

        var ADDR = ValueLayout.ADDRESS;
        var INT = ValueLayout.JAVA_INT;
        var SIZE = ValueLayout.JAVA_LONG; // size_t on the 64-bit targets
        MethodHandle flatNew = fn(lib, "tv_flat_new", FunctionDescriptor.of(INT, SIZE, INT, INT, SIZE, INT, ADDR));
        MethodHandle flatAdd = fn(lib, "tv_flat_add", FunctionDescriptor.of(INT, ADDR, I64, ADDR, SIZE));
        MethodHandle flatSearch = fn(lib, "tv_flat_search", FunctionDescriptor.of(INT, ADDR, ADDR, SIZE, SIZE, ADDR, ADDR, ADDR, ADDR));
        MethodHandle flatFree = fn(lib, "tv_flat_free", FunctionDescriptor.ofVoid(ADDR));

        final int dim = 8;
        try (Arena arena = Arena.ofConfined()) {
            MemorySegment out = arena.allocate(ADDR);
            // metric 2 = TV_METRIC_L2, quant 0 = TV_QUANT_NONE, sq8 2 = TV_SQ8_F8X4
            check((int) flatNew.invokeExact((long) dim, 2, 0, 0L, 2, out));
            MemorySegment h = out.get(ADDR, 0);
            MemorySegment v = arena.allocate(4L * dim);
            for (int id = 0; id < 100; id++) {
                fill(v, id, dim);
                check((int) flatAdd.invokeExact(h, (long) id, v, (long) dim));
            }
            fill(v, 42, dim);
            MemorySegment ids = arena.allocate(5 * 8L), scores = arena.allocate(5 * 4L), n = arena.allocate(8);
            check((int) flatSearch.invokeExact(h, v, (long) dim, 5L, MemorySegment.NULL, ids, scores, n));
            long first = ids.get(I64, 0);
            System.out.println("search: n=" + n.get(I64, 0) + " first=" + first + " score=" + scores.get(ValueLayout.JAVA_FLOAT, 0));
            flatFree.invokeExact(h);
            if (n.get(I64, 0) != 5 || first != 42) throw new AssertionError("the nearest vector of vector 42 must be 42");
        }
        System.out.println("OK");
    }

    private static void fill(MemorySegment v, int id, int dim) {
        for (int j = 0; j < dim; j++) v.setAtIndex(ValueLayout.JAVA_FLOAT, j, (float) Math.sin(id * 0.37 + j * 1.3));
    }

    private static void check(int rc) {
        if (rc != 0) throw new AssertionError("tiervec status " + rc);
    }
}
