package ai.humem.tiervec;

import static ai.humem.tiervec.SegmentTestSupport.exactTopK;
import static ai.humem.tiervec.SegmentTestSupport.graph;
import static ai.humem.tiervec.SegmentTestSupport.idOf;
import static ai.humem.tiervec.SegmentTestSupport.params;
import static ai.humem.tiervec.SegmentTestSupport.recall;
import static ai.humem.tiervec.SegmentTestSupport.vectors;
import static ai.humem.tiervec.SegmentTestSupport.vectorsOf;
import static ai.humem.tiervec.SegmentTestSupport.versOf;
import static org.junit.jupiter.api.Assertions.assertArrayEquals;
import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertNotNull;
import static org.junit.jupiter.api.Assertions.assertNull;
import static org.junit.jupiter.api.Assertions.assertTrue;

import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.HashMap;
import java.util.Map;
import java.util.Set;
import java.util.stream.Stream;
import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.io.TempDir;
import org.junit.jupiter.params.ParameterizedTest;
import org.junit.jupiter.params.provider.EnumSource;

/** The fp16 copy of the full-precision vectors for the SQ8 rerank (#568): the format, the rerank, the recall, old files, and a tier. */
class Fp16CopyTest {

    @TempDir
    Path tmp;

    private static GraphIndex.Params fp16(boolean sq8) {
        return params(sq8).withFp16(true);
    }

    private static float round(float x) {
        return Float.float16ToFloat(Float.floatToFloat16(x));
    }

    @Test
    void theCopyHoldsTheRoundedVectorsInHalfTheBytes() {
        final int n = 1200,
            dim = 24;
        float[][] data = vectors(n, dim, 5);
        SealedGraph half = graph(data, Metric.L2, fp16(true));
        SealedGraph full = graph(data, Metric.L2, params(true));
        assertTrue(half.vectors instanceof SealedVectors.Half);
        assertFalse(full.vectors instanceof SealedVectors.Half);
        assertTrue(half.params.fp16());
        assertFalse(full.params.fp16());
        assertEquals(2L * n * dim, half.vectors.heapBytes());
        assertEquals(4L * n * dim, full.vectors.heapBytes());
        assertEquals(full.bytesHeld() - 2L * n * dim, half.bytesHeld());
        Map<Long, float[]> byId = new HashMap<>();
        for (int i = 0; i < n; i++) byId.put(idOf(i), data[i]);
        for (int r = 0; r < n; r++) {
            float[] v = byId.get(half.idAt(r));
            float[] got = half.rawVector(r);
            for (int j = 0; j < dim; j++) assertEquals(round(v[j]), got[j], "row " + r + " element " + j);
        }
        // the codes are made from the fp32 vectors that the build was given, so they are those of the fp32 copy
        assertArrayEquals(full.codes, half.codes);
        assertArrayEquals(full.qbase, half.qbase);
    }

    @Test
    void theRerankReadsTheFp16Copy() {
        final int n = 1500,
            dim = 24;
        float[][] data = vectors(n, dim, 6);
        SealedGraph half = graph(data, Metric.L2, fp16(true));
        Map<Long, float[]> byId = new HashMap<>();
        for (int i = 0; i < n; i++) byId.put(idOf(i), data[i]);
        int differs = 0,
            checked = 0;
        for (float[] q : vectors(40, dim, 77)) {
            for (Hit h : half.search(q, 5, null)) {
                float[] v = byId.get(h.id());
                double onCopy = 0,
                    onOriginal = 0;
                for (int j = 0; j < dim; j++) {
                    double a = q[j] - round(v[j]),
                        b = q[j] - v[j];
                    onCopy += a * a;
                    onOriginal += b * b;
                }
                assertEquals(-onCopy, h.score(), 2e-5, "the score of " + h.id() + " is the distance to the fp16 copy");
                if (Math.abs(-onOriginal - h.score()) > 5e-5) differs++;
                checked++;
            }
        }
        assertTrue(checked >= 200, "hits checked: " + checked);
        assertTrue(differs > 0, "no score told the fp16 copy from the fp32 vector in " + checked + " hits");
    }

    @Test
    void recallEqualsTheFp32Copy() {
        final int n = 2000,
            dim = 32;
        float[][] data = vectors(n, dim, 8);
        for (Metric metric : new Metric[] { Metric.L2, Metric.COSINE }) {
            SealedGraph half = graph(data, metric, fp16(true));
            SealedGraph full = graph(data, metric, params(true));
            double r16 = 0,
                r32 = 0;
            float[][] qs = vectors(100, dim, 99);
            for (float[] q : qs) {
                Set<Long> exact = exactTopK(data, q, 10, metric);
                r16 += recall(half.search(q, 10, null), exact);
                r32 += recall(full.search(q, 10, null), exact);
            }
            r16 /= qs.length;
            r32 /= qs.length;
            assertTrue(r32 > 0.8, metric + ": the fp32 copy has recall " + r32);
            assertEquals(r32, r16, 0.005, metric + ": recall of the fp16 copy " + r16 + ", of the fp32 copy " + r32);
        }
    }

    @Test
    void theFileHasTheCopyInsteadOfTheFp32Vectors() throws IOException {
        final int n = 900,
            dim = 20;
        float[][] data = vectors(n, dim, 9);
        SealedGraph half = graph(data, Metric.COSINE, fp16(true));
        SealedGraph full = graph(data, Metric.COSINE, params(true));
        long[] vers = versOf(n);
        Path f16 = tmp.resolve("half.tvs"),
            f32 = tmp.resolve("full.tvs");
        SegmentInfo w16 = SegmentWriter.write(half, vers, f16);
        SegmentInfo w32 = SegmentWriter.write(full, vers, f32);
        assertEquals(w16, SegmentReader.inspect(f16));
        assertNotNull(w16.section(SegmentFormat.S_VEC16));
        assertNull(w16.section(SegmentFormat.S_VEC));
        assertEquals(2L * n * dim, w16.section(SegmentFormat.S_VEC16).length());
        assertEquals(SegmentFormat.MINOR_FP16, w16.minor());
        assertTrue(w16.params().fp16());
        // the default is the file it always was
        assertNotNull(w32.section(SegmentFormat.S_VEC));
        assertNull(w32.section(SegmentFormat.S_VEC16));
        assertEquals(SegmentFormat.MINOR, w32.minor());
        assertFalse(w32.params().fp16());
        assertTrue(Files.size(f16) < Files.size(f32));

        // every storage reads the copy to the heap, with the same bits and the same answers
        for (TieredIndex.VectorStorage storage : TieredIndex.VectorStorage.values()) {
            SegmentReader.Loaded l = SegmentReader.readFull(f16, true, storage);
            assertTrue(l.graph().vectors instanceof SealedVectors.Half, storage.name());
            assertTrue(l.graph().params.fp16());
            assertArrayEquals(vectorsOf(half), vectorsOf(l.graph()));
            assertArrayEquals(vers, l.vers());
            assertEquals(half.bytesHeld(), l.graph().bytesHeld());
            for (float[] q : vectors(30, dim, 3)) {
                Hit[] a = half.search(q, 10, null),
                    b = l.graph().search(q, 10, null);
                assertEquals(a.length, b.length);
                for (int i = 0; i < a.length; i++) {
                    assertEquals(a[i].id(), b[i].id());
                    assertEquals(Float.floatToIntBits(a[i].score()), Float.floatToIntBits(b[i].score()));
                }
            }
        }
        // a file of the fp32 copy is read as before, and a heap copy of the fp16 graph writes the same bytes
        SealedGraph old = SegmentReader.readFull(f32, true).graph();
        assertFalse(old.params.fp16());
        assertFalse(old.vectors instanceof SealedVectors.Half);
        Path again = tmp.resolve("again.tvs");
        SealedGraph viaFp32Params = half.as(half.heapCopy(), true);
        SegmentWriter.write(viaFp32Params, vers, again);
        assertArrayEquals(Files.readAllBytes(f16), Files.readAllBytes(again));
    }

    @Test
    void aTierKeepsTheCopyThroughSealCheckpointAndOpen() throws IOException {
        final int n = 600,
            dim = 16;
        float[][] data = vectors(n, dim, 12);
        TieredIndex.Config cfg = TieredIndex.Config.defaults().withGraph(fp16(true));
        Path dir = tmp.resolve("tier");
        float[][] qs = vectors(20, dim, 4);
        Hit[][] before = new Hit[qs.length][];
        try (TieredIndex t = new TieredIndex(dim, Metric.L2, cfg)) {
            for (int i = 0; i < n; i++) t.add(idOf(i), data[i]);
            t.sealNow();
            assertTrue(t.awaitIdle(60_000));
            for (int i = 0; i < qs.length; i++) before[i] = t.search(qs[i], 10, null, 100);
            t.checkpoint(dir);
        }
        int files = 0;
        try (Stream<Path> s = Files.list(dir)) {
            for (Path p : (Iterable<Path>) s::iterator) {
                if (!p.getFileName().toString().endsWith(".tvs")) continue;
                SegmentInfo si = SegmentReader.inspect(p);
                assertNotNull(si.section(SegmentFormat.S_VEC16), p.getFileName().toString());
                assertNull(si.section(SegmentFormat.S_VEC));
                files++;
            }
        }
        assertTrue(files >= 1);
        // opened with the same option and with the default: the segment is read as the file says
        for (TieredIndex.Config c : new TieredIndex.Config[] { cfg, TieredIndex.Config.defaults().withGraph(params(true)) }) {
            try (TieredIndex t = TieredIndex.open(dir, c)) {
                assertTrue(t.awaitIdle(60_000));
                assertEquals(n, t.size());
                for (int i = 0; i < qs.length; i++) {
                    Hit[] got = t.search(qs[i], 10, null, 100);
                    assertEquals(before[i].length, got.length);
                    for (int j = 0; j < got.length; j++) assertEquals(before[i][j].id(), got[j].id());
                }
            }
        }
    }

    private static Map<Long, float[]> storedRows(Path dir) throws IOException {
        Map<Long, float[]> rows = new HashMap<>();
        try (Stream<Path> s = Files.list(dir)) {
            for (Path p : (Iterable<Path>) s::iterator) {
                if (!p.getFileName().toString().endsWith(".tvs")) continue;
                SealedGraph g = SegmentReader.read(p, true);
                for (int r = 0; r < g.rowCount(); r++) rows.put(g.idAt(r), g.rawVector(r));
            }
        }
        return rows;
    }

    @ParameterizedTest
    @EnumSource(TieredIndex.MergeMode.class)
    void aCosineMergeKeepsTheStoredHalfWordsBitForBit(TieredIndex.MergeMode mode) throws IOException {
        final int n = 3000,
            dim = 32;
        float[][] data = vectors(n, dim, 21);
        // a row whose unit form moves by one half-float step when it is normalized a second time (found by a check of the arithmetic, #570)
        data[0] = new float[dim];
        data[0][0] = -3f;
        data[0][1] = -3f;
        data[0][2] = -1f;
        TieredIndex.Config cfg = new TieredIndex.Config(1 << 20, 0L, 10, 8, 4, 0.3, 0, 4, Quant.NONE, fp16(true), 1).withMergeMode(mode);
        try (TieredIndex t = new TieredIndex(dim, Metric.COSINE, cfg)) {
            for (int i = 0; i < n / 2; i++) t.add(idOf(i), data[i]);
            t.sealNow();
            for (int i = n / 2; i < n; i++) t.add(idOf(i), data[i]);
            t.sealNow();
            assertTrue(t.awaitIdle(60_000));
            assertEquals(2, t.segmentCount());
            t.checkpoint(tmp.resolve("before"));
            t.mergeNow();
            assertTrue(t.awaitIdle(60_000));
            assertEquals(1, t.segmentCount());
            t.checkpoint(tmp.resolve("after"));
        }
        Map<Long, float[]> before = storedRows(tmp.resolve("before")),
            after = storedRows(tmp.resolve("after"));
        assertEquals(n, before.size());
        assertEquals(before.keySet(), after.keySet());
        for (Map.Entry<Long, float[]> e : before.entrySet()) {
            float[] a = e.getValue(),
                b = after.get(e.getKey());
            for (int j = 0; j < dim; j++) assertEquals(Float.floatToFloat16(a[j]), Float.floatToFloat16(b[j]), "id " + e.getKey() + " element " + j);
        }
    }
}
