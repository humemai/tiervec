package ai.humem.tiervec;

import java.nio.file.Files;
import java.nio.file.Path;
import java.util.concurrent.Executor;

/**
 * The arithmetic of the memory budget and the constants of the host contract, written as lines for the Rust test {@code java_budget_arithmetic_is_equal}
 * (issue #418, phase 6): the automatic segment limit {@code automaticRowCap}, the layout choice {@code wantsCompact}, the seal threshold of a hosted tier
 * {@code effectiveTailLimit}, the contract version and the names of the capabilities. Lines are tab separated: {@code contract}, {@code capability},
 * {@code cap dim M sq8 mapped budget held result}, {@code compact dim M sq8 maxSegmentRows rows room compactNow result} and
 * {@code tail dim tailLimit budget result}.
 */
public final class HostProbe {
    private static HostEnv env(long budget) {
        Executor now = Runnable::run;
        return new HostEnv() {
            public Executor executor() { return now; }
            public Permit acquireBuild(BuildKind kind, long bytes) { return () -> {}; }
            public long memoryBudgetBytes() { return budget; }
        };
    }

    public static void main(String[] a) throws Exception {
        StringBuilder sb = new StringBuilder();
        sb.append("contract\t").append(TieredIndex.contractVersion()).append('\n');
        for (Capability c : TieredIndex.capabilities()) sb.append("capability\t").append(c.name()).append('\n');
        long[] budgets = {1_000_000L, 100_000_000L, 3_000_000_000L, 50_000_000_000L, Long.MAX_VALUE};
        long[] helds = {0L, 50_000_000L, 4_000_000_000L};
        Path dir = Files.createTempDirectory("host-probe");
        for (int dim : new int[]{12, 128, 768, 1536}) {
            for (int m : new int[]{8, 16, 32}) {
                for (boolean sq8 : new boolean[]{false, true}) {
                    for (boolean mapped : new boolean[]{false, true}) {
                        TieredIndex.Config cfg = TieredIndex.Config.defaults().withGraph(GraphIndex.Params.defaults().withM(m).withSq8(sq8))
                                .withVectorStorage(mapped ? TieredIndex.VectorStorage.MAPPED : TieredIndex.VectorStorage.HEAP);
                        try (TieredIndex t = new TieredIndex(dim, Metric.L2, cfg)) {
                            if (mapped) t.checkpoint(Files.createTempDirectory(dir, "d"));
                            for (long budget : budgets) for (long held : helds) {
                                sb.append("cap\t").append(dim).append('\t').append(m).append('\t').append(sq8).append('\t').append(mapped).append('\t')
                                        .append(budget).append('\t').append(held).append('\t').append(t.automaticRowCap(budget, held)).append('\n');
                            }
                        }
                    }
                }
                for (boolean sq8 : new boolean[]{false, true}) {
                    for (int maxRows : new int[]{0, 50_000, 5_000_000}) {
                        TieredIndex.Config cfg = TieredIndex.Config.defaults().withGraph(GraphIndex.Params.defaults().withM(m).withSq8(sq8)).withMaxSegmentRows(maxRows);
                        for (long rows : new long[]{1_000L, 100_000L, 1_000_000L, 10_000_000L}) for (long room : budgets) for (boolean now : new boolean[]{false, true}) {
                            sb.append("compact\t").append(dim).append('\t').append(m).append('\t').append(sq8).append('\t').append(maxRows).append('\t')
                                    .append(rows).append('\t').append(room).append('\t').append(now).append('\t').append(TieredIndex.wantsCompact(cfg, dim, rows, 0L, room, now)).append('\n');
                        }
                    }
                }
            }
            for (int limit : new int[]{2000, 100, 64, 10}) for (long budget : budgets) {
                TieredIndex.Config cfg = TieredIndex.Config.defaults().withTail(limit, 0);
                try (TieredIndex t = new TieredIndex(dim, Metric.L2, cfg, env(budget))) {
                    sb.append("tail\t").append(dim).append('\t').append(limit).append('\t').append(budget).append('\t').append(t.effectiveTailLimit()).append('\n');
                }
            }
        }
        System.out.print(sb);
    }
}
