package com.humemai.vec;

import com.humemai.vec.harness.Datasets;
import com.humemai.vec.harness.GroundTruth;
import com.humemai.vec.harness.Json;

import java.io.IOException;
import java.lang.foreign.Arena;
import java.lang.foreign.FunctionDescriptor;
import java.lang.foreign.Linker;
import java.lang.foreign.MemorySegment;
import java.lang.foreign.SymbolLookup;
import java.lang.foreign.ValueLayout;
import java.lang.invoke.MethodHandle;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.Paths;
import java.util.Arrays;
import java.util.HashMap;
import java.util.Map;
import java.util.Optional;

/**
 * The launcher of the Rust smoke test (README, "Rust smoke: rule T22"). It adds NO code to the ladder classes and edits none of them: LadNative already
 * loads whatever library -Dladder.lib names, as long as it exports the symbols of ladder.c, and libladder_rs_{vec,scalar}.so does. What this class adds is
 *   1. the arm names L4r, L3br, L3pr (the Rust library, whole search or kernel only) next to L4, L3b, L3p (the C library) and L1 (Java), all run through
 *      THIS one code path (Ladder.make, Ladder.measure, the same warm-up and passes as Ladder.run), so a C row and a Rust row differ only by the library;
 *   2. a check of the arm against the library itself (verify the arm, not the file name): a Rust arm needs a library that exports lad_rust_marker with the
 *      value 0x52555354, a C arm refuses such a library;
 *   3. the first-pass top-10 ids of every (arm, ef) written to a small binary file (the "ids" option) and named in the row, so the report can compute the
 *      same-top-10-set fraction between a Rust arm and its C counterpart on the real graph (rule T22a).
 * Usage: LadderRs run --dataset D --n N --nq NQ --arm L1|L3p|L3b|L4|L3pr|L3br|L4r --flavor vec|scalar --pack FILE --rep R [--efs 50:100] [--warm 5]
 *        [--passes 5] [--results FILE] [--ids DIR]      with -Dladder.lib=... for the native arms (and -Dladder.critical=false for ordinary downcalls)
 * Rows have the fields of Ladder.row plus impl (rust, c, java), base_arm, lib and ids_file; cmd is "ladder", so ladder report code reads them unchanged.
 */
public final class LadderRs {
    private LadderRs() {}

    static final int RUST_MARKER = 0x52555354;

    /** 2 = the library exports lad_rust_marker with the expected value (the Rust build), 1 = it has no such symbol (the C build), -1 = wrong value */
    static int libraryImpl() throws Throwable {
        if (System.getProperty("ladder.lib") == null) throw new IllegalStateException("-Dladder.lib=<library> is required for the native arms");
        final SymbolLookup lk = SymbolLookup.libraryLookup(Path.of(System.getProperty("ladder.lib")), Arena.global());
        final Optional<MemorySegment> sym = lk.find("lad_rust_marker");
        if (sym.isEmpty()) return 1;
        final MethodHandle h = Linker.nativeLinker().downcallHandle(sym.get(), FunctionDescriptor.of(ValueLayout.JAVA_INT));
        final int v = (int) h.invokeExact();
        return v == RUST_MARKER ? 2 : -1;
    }

    public static void main(String[] argv) throws Throwable {
        if (argv.length == 0 || !argv[0].equals("run")) {
            System.err.println("usage: LadderRs run --key value ... (see LadderRs.java header)");
            System.exit(2);
        }
        final Map<String, String> a = new HashMap<>();
        for (int i = 1; i + 1 < argv.length; i += 2) a.put(argv[i].replaceFirst("^--", ""), argv[i + 1]);
        run(a);
    }

    static String baseArm(String arm) {
        switch (arm) {
            case "L1": case "L3p": case "L3b": case "L4": return arm;
            case "L3pr": case "L3br": case "L4r": return arm.substring(0, arm.length() - 1);
            default: throw new IllegalArgumentException("unknown arm " + arm + " (L1, L3p, L3b, L4, L3pr, L3br, L4r)");
        }
    }

    static void run(Map<String, String> a) throws Throwable {
        final String arm = Ladder.need(a, "arm"), flavor = a.getOrDefault("flavor", "vec");
        final String base = baseArm(arm);
        final boolean rust = !base.equals(arm), nat = base.startsWith("L3") || base.equals("L4");
        // verify the arm against the library BEFORE anything else is loaded
        if (nat) {
            final int impl = libraryImpl();
            if (rust && impl != 2) throw new IllegalStateException("arm " + arm + " needs the Rust library but " + System.getProperty("ladder.lib") + " is not it (impl code " + impl + ")");
            if (!rust && impl != 1) throw new IllegalStateException("arm " + arm + " needs the C library but " + System.getProperty("ladder.lib") + " is not it (impl code " + impl + ")");
        } else if (rust) {
            throw new IllegalStateException("arm " + arm + " is not a native arm");
        }
        final int rep = Ladder.geti(a, "rep", 1), n = Ladder.geti(a, "n", 100000), nq = Ladder.geti(a, "nq", 1000);
        final int warm = Ladder.geti(a, "warm", 5), passes = Ladder.geti(a, "passes", 5);
        final int[] efs = Ladder.parseEfs(a.getOrDefault("efs", "50:100"), rep);
        int maxEf = 0;
        for (final int e : efs) maxEf = Math.max(maxEf, e);
        final Datasets ds = Datasets.load(a.getOrDefault("dataset", "sift128"), n, nq);
        final int[][] gt = GroundTruth.get(ds, n, 4);
        final boolean scalar = flavor.equals("scalar");
        if (nat) {
            if (LadNative.FLAVOR_CODE != (scalar ? 0 : 1))
                throw new IllegalStateException("flavor " + flavor + " requested but the loaded library reports flavor code " + LadNative.FLAVOR_CODE + " (" + LadNative.LIB + ")");
            if (!base.equals("L4") && LadNative.CRITICAL_REQUESTED && !LadNative.CRITICAL_USED)
                System.err.println("WARN critical downcalls were requested but Linker.Option.critical could not be applied: this arm ran with ordinary downcalls");
        }
        final LadGraph lg = LadGraph.read(Paths.get(Ladder.need(a, "pack")));
        if (lg.n != n || lg.dim != ds.dim) throw new IllegalStateException("pack file " + a.get("pack") + " holds n=" + lg.n + " dim=" + lg.dim + ", asked n=" + n + " dim=" + ds.dim);
        final String fp = Long.toHexString(lg.fingerprint());
        final LadSearcher s = Ladder.make(base, scalar, lg, maxEf);
        final String label = arm + s.label().substring(base.length());
        System.err.println("INFO arm " + arm + " label " + label + " fp " + fp + " efs " + Arrays.toString(efs) + " lib " + (nat ? LadNative.LIB : "none"));
        final Path idsDir = a.containsKey("ids") ? Paths.get(a.get("ids")) : null;
        final String impl = !nat ? "java" : rust ? "rust" : "c";
        for (final int ef : efs) {
            final Ladder.Res r = Ladder.measure(s, ds.queries, gt, ef, warm, passes);
            final String idsFile = idsDir == null ? "" : dumpIds(idsDir, ds.name + "-" + arm + "-" + flavor + "-ef" + ef + "-rep" + rep + ".i32", s, ds.queries, ef);
            Ladder.emit(a, "ladder.jsonl", row(ds, n, arm, base, label, flavor, rep, fp, r, nq, warm, passes, impl, nat, idsFile));
        }
        s.close();
    }

    /** One untimed pass after the measurement (the search is deterministic): the top-10 ids of every query, little-endian int32, -1 padded. */
    static String dumpIds(Path dir, String name, LadSearcher s, float[][] queries, int ef) throws IOException {
        final ByteBuffer b = ByteBuffer.allocate(queries.length * 10 * 4).order(ByteOrder.LITTLE_ENDIAN);
        for (final float[] q : queries) {
            final Hit[] h = s.search(q, 10, ef);
            for (int j = 0; j < 10; j++) b.putInt(j < h.length ? (int) h[j].id() : -1);
        }
        Files.createDirectories(dir);
        final Path f = dir.resolve(name);
        Files.write(f, b.array());
        return f.toString();
    }

    static String row(Datasets ds, int n, String arm, String base, String label, String flavor, int rep, String fp, Ladder.Res r, int nq, int warm, int passes,
                      String impl, boolean nat, String idsFile) {
        return Json.row("cmd", "ladder", "dataset", ds.name, "n", n, "dim", ds.dim, "metric", ds.metric.name(), "arm", arm, "base_arm", base, "impl", impl,
            "label", label, "flavor", flavor, "native_flavor", nat ? (LadNative.FLAVOR_CODE == 1 ? "avx2" : "scalar") : "none",
            "critical", nat ? LadNative.CRITICAL_USED : false, "lib", nat ? String.valueOf(LadNative.LIB) : "none",
            "rep", rep, "ef", r.ef, "recall10", r.recall, "p50_us", r.p50, "p99_us", r.p99, "mean_us", r.mean, "qps", 1e6 / r.mean, "nq", nq, "warm", warm, "passes", passes,
            "ffm_calls_per_query", r.callsPerQuery, "fp", fp, "build_s", 0.0, "note", "", "ids_file", idsFile,
            "jdk", System.getProperty("java.version"), "cpu", Ladder.cpuModel(), "isa", Ladder.isaFlags(),
            "cpus", Runtime.getRuntime().availableProcessors(), "ts", java.time.OffsetDateTime.now().toString());
    }
}
