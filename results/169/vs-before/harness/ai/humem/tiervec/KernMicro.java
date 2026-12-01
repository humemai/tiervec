package ai.humem.tiervec;

import java.io.InputStream;
import java.lang.management.GarbageCollectorMXBean;
import java.lang.management.ManagementFactory;
import java.nio.file.Files;
import java.nio.file.Path;
import java.security.MessageDigest;
import java.util.Arrays;
import java.util.HexFormat;
import java.util.Locale;
import java.util.Random;

/**
 * Kernel micro of the study vkern169 (tiervec#169, PREREG.md). It lives in the study kit and never in the repository; it is in package ai.humem.tiervec
 * only because VKern is package-private. One JVM per run. The arm is the library class directory on the class path. For the three kernels at n = 768 and
 * 128: a warm-up in rotation, then timed blocks in rotation. The offsets of the vectors change with every call, so every 4-byte alignment of both arguments
 * is used inside one JVM (CYCLE calls cover them) and does not differ from one JVM to the next. The value of a cell in a run is the total time of its
 * timed blocks divided by the calls, so garbage collection inside the timed region is in it.
 * Properties: m.warm (warm-up rotations of CHUNK calls per cell), m.blocks, m.b768, m.b128 (calls per timed block).
 */
public final class KernMicro {
    static final int[] SIZES = {768, 128};
    static final String[] KERN = {"dot", "l2", "dotq8"};
    static final int CHUNK = 1024;
    static final int CYCLE = 256;
    static final int QUERIES = 8;
    static int sink; // the blackhole: the xor of the bits of every result, printed at the end

    static final class Data {
        final int n;
        final float[] a, b;
        final byte[] c;
        final float[][] q;
        final byte[][] pad; // kept alive: the pads move the query copies to different addresses

        Data(int n, long seed) {
            Random r = new Random(seed);
            this.n = n;
            a = new float[n + 16];
            b = new float[n + 16];
            c = new byte[n + 64];
            for (int i = 0; i < a.length; i++) {
                a[i] = r.nextFloat() - 0.5f;
                b[i] = r.nextFloat() - 0.5f;
            }
            for (int i = 0; i < c.length; i++) c[i] = (byte) (r.nextInt(255) - 127);
            float[] base = new float[n];
            for (int i = 0; i < n; i++) base[i] = r.nextFloat() - 0.5f;
            q = new float[QUERIES][];
            pad = new byte[QUERIES][];
            for (int j = 0; j < QUERIES; j++) {
                pad[j] = new byte[8 * j];
                q[j] = base.clone();
            }
        }
    }

    static int dot(Data d, int calls) {
        float[] a = d.a, b = d.b;
        int n = d.n, x = 0;
        for (int i = 0; i < calls; i++) x ^= Float.floatToRawIntBits(VKern.dot(a, i & 15, b, (i >>> 4) & 15, n));
        return x;
    }

    static int l2(Data d, int calls) {
        float[] a = d.a, b = d.b;
        int n = d.n, x = 0;
        for (int i = 0; i < calls; i++) x ^= Float.floatToRawIntBits(VKern.l2(a, i & 15, b, (i >>> 4) & 15, n));
        return x;
    }

    static int q8(Data d, int calls) {
        float[][] q = d.q;
        byte[] c = d.c;
        int n = d.n, x = 0;
        for (int i = 0; i < calls; i++) x ^= Float.floatToRawIntBits(VKern.dotQ8(q[i & (QUERIES - 1)], c, (i * 5) & 63, n));
        return x;
    }

    static int run(int k, Data d, int calls) {
        return k == 0 ? dot(d, calls) : k == 1 ? l2(d, calls) : q8(d, calls);
    }

    static String sha(Class<?> c) throws Exception {
        try (InputStream in = c.getResourceAsStream(c.getSimpleName() + ".class")) {
            return HexFormat.of().formatHex(MessageDigest.getInstance("SHA-256").digest(in.readAllBytes()));
        }
    }

    static String cpusAllowed() {
        try {
            for (String line : Files.readAllLines(Path.of("/proc/self/status"))) {
                if (line.startsWith("Cpus_allowed_list:")) return line.substring(line.indexOf(':') + 1).trim();
            }
        } catch (Exception e) {
            return "unknown";
        }
        return "unknown";
    }

    /** the IDENT line: the JVM, the cores, the lane count, whether the Vector API kernels are the ones in use, and the VKern.class this JVM loaded */
    static String ident() throws Exception {
        return "IDENT jdk=" + Runtime.version() + " cpus=" + cpusAllowed() + " lanes=" + VKern.L + " vector=" + Kernels.JVM_VECTOR
            + " q8vk=" + (Kernels.JVM_QUANT_VK && VKern.Q8_OK) + " vkern_sha256=" + sha(VKern.class);
    }

    static long[] gc() {
        long count = 0, ms = 0;
        for (GarbageCollectorMXBean g : ManagementFactory.getGarbageCollectorMXBeans()) {
            count += Math.max(0, g.getCollectionCount());
            ms += Math.max(0, g.getCollectionTime());
        }
        return new long[] {count, ms};
    }

    public static void main(String[] args) throws Exception {
        int warm = Integer.getInteger("m.warm", 2000), blocks = Integer.getInteger("m.blocks", 15);
        int b768 = Integer.getInteger("m.b768", 102_400), b128 = Integer.getInteger("m.b128", 409_600);
        if (b768 % CYCLE != 0 || b128 % CYCLE != 0 || blocks < 1 || warm < 1) throw new IllegalArgumentException("bad block sizes");
        com.sun.management.ThreadMXBean threads = (com.sun.management.ThreadMXBean) ManagementFactory.getThreadMXBean();
        long me = Thread.currentThread().threadId();
        System.out.println(ident());
        System.out.println("PARAMS warm=" + warm + " chunk=" + CHUNK + " blocks=" + blocks + " b768=" + b768 + " b128=" + b128);
        int nk = KERN.length, ns = SIZES.length;
        Data[] d = new Data[ns];
        for (int s = 0; s < ns; s++) d[s] = new Data(SIZES[s], 700 + s);
        int[][] first = new int[nk][ns], warmBits = new int[nk][ns], last = new int[nk][ns];
        for (int s = 0; s < ns; s++) for (int k = 0; k < nk; k++) first[k][s] = run(k, d[s], CYCLE);
        for (int r = 0; r < warm; r++) for (int s = 0; s < ns; s++) for (int k = 0; k < nk; k++) sink ^= run(k, d[s], CHUNK);
        for (int s = 0; s < ns; s++) for (int k = 0; k < nk; k++) warmBits[k][s] = run(k, d[s], CYCLE);
        double[][][] block = new double[nk][ns][blocks];
        long[][] total = new long[nk][ns], alloc = new long[nk][ns];
        long[] gc0 = gc();
        for (int b = 0; b < blocks; b++) {
            for (int j = 0; j < nk * ns; j++) {
                int cell = (j + b) % (nk * ns), k = cell % nk, s = cell / nk;
                int calls = SIZES[s] >= 768 ? b768 : b128;
                long a0 = threads.getThreadAllocatedBytes(me);
                long t0 = System.nanoTime();
                int x = run(k, d[s], calls);
                long dt = System.nanoTime() - t0;
                long a1 = threads.getThreadAllocatedBytes(me);
                sink ^= x;
                block[k][s][b] = (double) dt / calls;
                total[k][s] += dt;
                alloc[k][s] += a1 - a0;
            }
        }
        long[] gc1 = gc();
        for (int s = 0; s < ns; s++) for (int k = 0; k < nk; k++) last[k][s] = run(k, d[s], CYCLE);
        for (int s = 0; s < ns; s++) {
            for (int k = 0; k < nk; k++) {
                System.out.println(String.format(Locale.ROOT, "BITS kernel=%s n=%d first=%08x warm=%08x last=%08x", KERN[k], SIZES[s], first[k][s], warmBits[k][s], last[k][s]));
            }
        }
        for (int s = 0; s < ns; s++) {
            for (int k = 0; k < nk; k++) {
                long calls = (long) blocks * (SIZES[s] >= 768 ? b768 : b128);
                double[] v = block[k][s].clone();
                Arrays.sort(v);
                double med = blocks % 2 == 1 ? v[blocks / 2] : (v[blocks / 2 - 1] + v[blocks / 2]) / 2;
                System.out.println(String.format(Locale.ROOT, "MICRO kernel=%s n=%d ns=%.5f ns_med=%.5f ns_min=%.5f ns_max=%.5f calls=%d alloc_b_per_call=%.2f",
                    KERN[k], SIZES[s], (double) total[k][s] / calls, med, v[0], v[blocks - 1], calls, (double) alloc[k][s] / calls));
            }
        }
        System.out.println("GC timed_collections=" + (gc1[0] - gc0[0]) + " timed_ms=" + (gc1[1] - gc0[1]));
        System.out.println("SINK " + sink);
        System.out.println("END ok");
    }
}
