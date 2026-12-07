package com.humemai.vec;

import java.lang.foreign.Arena;
import java.lang.foreign.FunctionDescriptor;
import java.lang.foreign.Linker;
import java.lang.foreign.MemoryLayout;
import java.lang.foreign.MemorySegment;
import java.lang.foreign.SymbolLookup;
import java.lang.foreign.ValueLayout;
import java.lang.invoke.MethodHandle;
import java.nio.file.Path;

/**
 * The FFM side of rungs L3 and L4: downcall handles for src/ladder/native/ladder.c. The handles are static finals so the JIT treats them as constants
 * (an instance field would add the cost of an unresolved method handle to every call and flatter C). One library and one critical setting per JVM:
 *   -Dladder.lib=/path/libladder_vec.so (or libladder_scalar.so)   required
 *   -Dladder.critical=false                                        ordinary downcalls for the kernel handles (default: Linker.Option.critical)
 * Linker.Option.critical is looked up by reflection (with the allowHeapAccess parameter of JDK 23 and later, then without) because the JDK here has no
 * src.zip to check the API against; CRITICAL_USED says whether it was applied. Only native segments are ever passed.
 * lad_search (L4) is always an ordinary downcall: a call that runs for 100 us to 1 ms must not be critical (it would hold up safepoints).
 */
final class LadNative {
    private LadNative() {}

    static final String LIB = System.getProperty("ladder.lib");
    static final boolean CRITICAL_REQUESTED = !"false".equals(System.getProperty("ladder.critical"));
    static final boolean CRITICAL_USED;
    private static final MethodHandle[] H;
    static {
        final boolean[] used = new boolean[1];
        H = init(used);
        CRITICAL_USED = used[0];
    }

    static final MethodHandle L2P = H[0], DOTP = H[1], L2B = H[2], DOTB = H[3], CTX_NEW = H[4], CTX_FREE = H[5], SEARCH = H[6],
        NOOP0 = H[7], EPAIR = H[8], EBATCH = H[9], FLAVOR = H[10];
    /** 1 = the AVX2 and FMA build, 0 = the scalar twin (read from the library itself, not from its file name) */
    static final int FLAVOR_CODE = flavorCode();

    private static int flavorCode() {
        try { return (int) FLAVOR.invokeExact(); } catch (Throwable t) { throw new AssertionError(t); }
    }

    private static Linker.Option criticalOption() {
        try {
            return (Linker.Option) Linker.Option.class.getMethod("critical", boolean.class).invoke(null, Boolean.FALSE);
        } catch (ReflectiveOperationException e1) {
            try {
                return (Linker.Option) Linker.Option.class.getMethod("critical").invoke(null);
            } catch (ReflectiveOperationException e2) {
                return null;
            }
        }
    }

    private static MemorySegment sym(SymbolLookup lk, String name) {
        return lk.find(name).orElseThrow(() -> new IllegalStateException("missing symbol " + name + " in " + LIB));
    }

    private static MethodHandle[] init(boolean[] used) {
        if (LIB == null) throw new IllegalStateException("-Dladder.lib=<path to libladder_vec.so or libladder_scalar.so> is required for the native rungs");
        final Linker linker = Linker.nativeLinker();
        final SymbolLookup lk = SymbolLookup.libraryLookup(Path.of(LIB), Arena.global());
        final Linker.Option crit = CRITICAL_REQUESTED ? criticalOption() : null;
        used[0] = crit != null;
        final Linker.Option[] kopt = crit == null ? new Linker.Option[0] : new Linker.Option[] { crit };
        final Linker.Option[] none = new Linker.Option[0];
        final MemoryLayout A = ValueLayout.ADDRESS;
        final MemoryLayout I = ValueLayout.JAVA_INT;
        final MemoryLayout J = ValueLayout.JAVA_LONG;
        final MemoryLayout F = ValueLayout.JAVA_FLOAT;
        final MethodHandle[] h = new MethodHandle[11];
        h[0] = linker.downcallHandle(sym(lk, "lad_l2_pair"), FunctionDescriptor.of(F, A, A, J, I), kopt);
        h[1] = linker.downcallHandle(sym(lk, "lad_dot_pair"), FunctionDescriptor.of(F, A, A, J, I), kopt);
        h[2] = linker.downcallHandle(sym(lk, "lad_l2_batch"), FunctionDescriptor.ofVoid(A, A, A, I, I, A), kopt);
        h[3] = linker.downcallHandle(sym(lk, "lad_dot_batch"), FunctionDescriptor.ofVoid(A, A, A, I, I, A), kopt);
        h[4] = linker.downcallHandle(sym(lk, "lad_ctx_new"), FunctionDescriptor.of(A, A, A, A, A, A, I, I, I, I, I, I, I), none);
        h[5] = linker.downcallHandle(sym(lk, "lad_ctx_free"), FunctionDescriptor.ofVoid(A), none);
        h[6] = linker.downcallHandle(sym(lk, "lad_search"), FunctionDescriptor.of(I, A, A, I, A, A), none);
        h[7] = linker.downcallHandle(sym(lk, "lad_noop0"), FunctionDescriptor.ofVoid(), kopt);
        h[8] = linker.downcallHandle(sym(lk, "lad_empty_pair"), FunctionDescriptor.of(F, A, A, J, I), kopt);
        h[9] = linker.downcallHandle(sym(lk, "lad_empty_batch"), FunctionDescriptor.ofVoid(A, A, A, I, I, A), kopt);
        h[10] = linker.downcallHandle(sym(lk, "lad_flavor_code"), FunctionDescriptor.of(I), none);
        return h;
    }
}
