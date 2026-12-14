package ai.humem.tiervec;

import static ai.humem.tiervec.SegmentTestSupport.vectors;
import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertTrue;

import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.regex.Matcher;
import java.util.regex.Pattern;
import org.junit.jupiter.api.Test;

/**
 * The estimate that a tier gives {@link HostEnv#acquireBuild} (issue #13): its value for known inputs, the kind of build that receives each
 * estimate, and the live peaks measured in results/13, which stay at or below it.
 */
class BuildEstimateTest {

    private static final Pattern FIELD = Pattern.compile("(\\w+)=(\\S+)");

    /** a host that runs every task on the calling thread and records the estimate of each permit it is asked for */
    private static final class Host implements HostEnv {

        final List<BuildKind> kinds = new ArrayList<>();
        final List<Long> estimates = new ArrayList<>();

        @Override
        public java.util.concurrent.Executor executor() {
            return Runnable::run;
        }

        @Override
        public Permit acquireBuild(BuildKind kind, long estimatedPeakBytes) {
            kinds.add(kind);
            estimates.add(estimatedPeakBytes);
            return () -> {};
        }
    }

    /** the settings of the runs in results/13: M 16, efConstruction 200, and a tail that never seals on its own */
    private static TieredIndex tier(int dim, boolean sq8, HostEnv env) {
        GraphIndex.Params graph = GraphIndex.Params.defaults().withSq8(sq8);
        TieredIndex.Config cfg = new TieredIndex.Config(1 << 26, 0L, 0, 64, 4, 0.3, 0, 4, Quant.NONE, graph, 4, false, 0.0);
        return new TieredIndex(dim, Metric.COSINE, cfg, env);
    }

    @Test
    void theEstimateOfKnownInputs() {
        TieredIndex t384 = tier(384, false, new Host());
        TieredIndex sq384 = tier(384, true, new Host());
        TieredIndex t128 = tier(128, false, new Host());
        TieredIndex t768 = tier(768, false, new Host());
        try {
            // per row twice the vector and 12 * M bytes of links, and 200 bytes; one block of 1,024 slots of the builder; a rebuild 4 * dim more per row
            assertEquals(38_153_344L, t384.estimatedBuildBytes(10_000));
            assertEquals(53_513_344L, t384.estimatedRebuildBytes(10_000));
            assertEquals(2_003_296L, sq384.estimatedBuildBytes(1), "one row of 384 dimensions with SQ8 codes still needs a whole block");
            assertEquals(2_004_832L, sq384.estimatedRebuildBytes(1));
            assertEquals(80_944_768L, t128.estimatedBuildBytes(50_000));
            assertEquals(22_766_208L, t768.estimatedRebuildBytes(2_000));
            assertEquals(0L, t384.estimatedBuildBytes(0), "no rows, no build");
            assertEquals(0L, t384.estimatedRebuildBytes(0));
        } finally {
            t384.close();
            sq384.close();
            t128.close();
            t768.close();
        }
    }

    @Test
    void aSealAndAMergeAskWithTheBuildEstimateAndARebuildWithTheRebuildEstimate() {
        final int dim = 16;
        float[][] data = vectors(600, dim, 31);
        Host host = new Host();
        TieredIndex t = tier(dim, false, host);
        try {
            for (int i = 0; i < 300; i++) t.add(i, data[i]);
            t.sealNow();
            for (int i = 300; i < 600; i++) t.add(i, data[i]);
            t.sealNow();
            t.mergeNow();
            List<TieredIndex.IdVector> src = new ArrayList<>();
            for (int i = 0; i < 500; i++) src.add(new TieredIndex.IdVector(i, data[i]));
            t.rebuildFrom(src);
            assertEquals(List.of(HostEnv.BuildKind.SEAL, HostEnv.BuildKind.SEAL, HostEnv.BuildKind.MERGE, HostEnv.BuildKind.REBUILD), host.kinds);
            assertEquals(
                List.of(t.estimatedBuildBytes(300), t.estimatedBuildBytes(300), t.estimatedBuildBytes(600), t.estimatedRebuildBytes(500)),
                host.estimates
            );
        } finally {
            t.close();
        }
    }

    @Test
    void theLivePeaksMeasuredInResults13StayAtOrBelowTheEstimate() throws IOException {
        Path runs = Path.of("..", "results", "13", "runs");
        Map<String, TieredIndex> tiers = new HashMap<>();
        int lines = 0;
        double highest = 0;
        String where = "";
        try {
            for (String kind : List.of("seal", "merge", "rebuild", "rebuild-held")) {
                for (String line : Files.readAllLines(runs.resolve("peak-" + kind + ".txt"))) {
                    Map<String, String> f = new HashMap<>();
                    Matcher m = FIELD.matcher(line);
                    while (m.find()) f.put(m.group(1), m.group(2));
                    assertEquals(kind, f.get("kind"), line);
                    int dim = Integer.parseInt(f.get("dim"));
                    boolean sq8 = f.get("sq8").equals("1");
                    long rows = Long.parseLong(f.get("rows"));
                    long above = Long.parseLong(f.get("peak")) - Long.parseLong(f.get("base"));
                    TieredIndex t = tiers.computeIfAbsent(dim + "/" + sq8, k -> tier(dim, sq8, new Host()));
                    long estimate = kind.startsWith("rebuild") ? t.estimatedRebuildBytes(rows) : t.estimatedBuildBytes(rows);
                    assertTrue(above <= estimate, line + ": live peak " + above + " bytes above the estimate " + estimate);
                    if ((double) above / estimate > highest) {
                        highest = (double) above / estimate;
                        where = line;
                    }
                    lines++;
                }
            }
        } finally {
            for (TieredIndex t : tiers.values()) t.close();
        }
        assertEquals(4 * 4 * 5, lines, "four kinds, four shapes, five sizes");
        System.out.printf("highest live peak / estimate %.4f in %s%n", highest, where);
    }

    /** the fp16 copy (#568) is a heap copy of 2 * dim bytes a row in a sealed segment, mapped or not; the fp32 mapped segment keeps no vector */
    @Test
    void theFp16CopyIsInTheEstimateAndTheRetainedRow() {
        final int dim = 768,
            m = 16;
        Layout heap = new Layout(false, false, false),
            mapped = new Layout(false, true, false),
            heap16 = new Layout(false, false, true),
            mapped16 = new Layout(false, true, true),
            sq16 = new Layout(true, true, true);
        long fp32Row = 2L * (4L * dim + 12L * m) + 200L;
        assertEquals(fp32Row, heap.buildBytesPerRow(dim, m));
        assertEquals(fp32Row - 4L * dim, mapped.buildBytesPerRow(dim, m), "a mapped fp32 sealed copy holds no vector");
        assertEquals(fp32Row - 2L * dim, heap16.buildBytesPerRow(dim, m), "the sealed copy holds fp16 in place of fp32");
        assertEquals(mapped.buildBytesPerRow(dim, m) + 2L * dim, mapped16.buildBytesPerRow(dim, m), "mapped with fp16 still holds the copy on the heap");
        assertEquals(368_766_208L, mapped.buildBytes(100_000, dim, m));
        assertEquals(368_766_208L + 100_000L * 2L * dim, mapped16.buildBytes(100_000, dim, m));
        assertEquals(4L * dim + 12L * m + 100L, heap.rowBytes(dim, m));
        assertEquals(12L * m + 100L, mapped.rowBytes(dim, m));
        assertEquals(2L * dim + 12L * m + 100L, heap16.rowBytes(dim, m));
        assertEquals(2L * dim + 12L * m + 100L, mapped16.rowBytes(dim, m));
        assertEquals(2L * dim + dim + 12L + 12L * m + 100L, sq16.rowBytes(dim, m));
    }
}
