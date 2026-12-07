package ai.humem.tiervec;

/**
 * Starter of the study tiervec-vkern-order-ab-20261112 (in the STUDY folder, never in the tiervec repo): the first bench of GraphTest.main in mode "bench",
 * bench(20000, 1), the same calls in the same order, so the BENCH lines are the ones tvm-bench produced. The 8-thread benches of that mode are left out.
 * The IDENT line names the VKern.class this JVM loaded.
 */
public final class BenchMain {
    public static void main(String[] a) throws Exception {
        System.out.println(VKernMicro.ident());
        System.out.println("jdk " + System.getProperty("java.version") + " lanes=" + Kern.lanes());
        GraphT.run("bench 20000 1 thread", () -> {
            try {
                GraphTest.bench(20000, 1);
            } catch (Exception e) {
                throw new RuntimeException(e);
            }
        });
        System.out.printf("RESULT checks=%d failures=%d%n", GraphT.checks, GraphT.failures);
        if (GraphT.failures == 0) System.out.println("CHECK ok vkern-bench");
        System.exit(GraphT.failures == 0 ? 0 : 1);
    }
}
