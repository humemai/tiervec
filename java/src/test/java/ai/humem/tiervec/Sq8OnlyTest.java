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
import static org.junit.jupiter.api.Assertions.assertThrows;
import static org.junit.jupiter.api.Assertions.assertTrue;

import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.HashMap;
import java.util.Map;
import java.util.Set;
import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.io.TempDir;
import org.junit.jupiter.params.ParameterizedTest;
import org.junit.jupiter.params.provider.EnumSource;
import org.junit.jupiter.params.provider.ValueSource;

/** The SQ8-only mode (#562): no fp32 copy and no rerank, the codes are the only copy of a sealed row. */
class Sq8OnlyTest {

    @TempDir
    Path tmp;

    private static GraphIndex.Params only() {
        return params(true).withSq8Only(true);
    }

    @Test
    void theParametersRefuseWhatTheModeCannotDo() {
        assertThrows(IllegalArgumentException.class, () -> new GraphIndex.Params(16, 100, 100, 1.0f, false, 1L, 0, false, true));
        assertThrows(IllegalArgumentException.class, () -> new GraphIndex.Params(16, 100, 100, 1.0f, true, 1L, 0, true, true));
        GraphIndex.Params p = GraphIndex.Params.defaults().withSq8Only(true);
        assertTrue(p.sq8() && p.sq8Only() && !p.fp16());
        assertFalse(p.withSq8(false).sq8Only());
        assertFalse(p.withFp16(true).sq8Only());
        // a text configuration says the same
        assertThrows(IllegalArgumentException.class, () -> TieredIndex.Config.fromMap(Map.of("graph.sq8Only", "true")));
        TieredIndex.Config c = TieredIndex.Config.fromMap(Map.of("graph.sq8Only", "true", "graph.sq8", "true"));
        assertTrue(c.graph().sq8Only());
        assertEquals("true", c.toMap().get("graph.sq8Only"));
        assertEquals("false", TieredIndex.Config.defaults().toMap().get("graph.sq8Only"));
        // the definition of a codes-only index is not that of the same index with vectors; the default text is unchanged
        assertTrue(c.fingerprint(8, Metric.L2).text().contains("graph.sq8Only=true"));
        assertFalse(TieredIndex.Config.defaults().fingerprint(8, Metric.L2).text().contains("sq8Only"));
    }

    @Test
    void aSealedGraphHoldsOnlyItsCodesAndScoresOnThem() {
        final int n = 1500,
            dim = 24;
        float[][] data = vectors(n, dim, 31);
        SealedGraph g = graph(data, Metric.L2, only());
        SealedGraph full = graph(data, Metric.L2, params(true));
        assertTrue(g.vectors instanceof SealedVectors.Codes);
        assertEquals(0L, g.vectors.heapBytes());
        assertEquals(full.bytesHeld() - 4L * n * dim, g.bytesHeld());
        Map<Long, float[]> byId = new HashMap<>();
        for (int i = 0; i < n; i++) byId.put(idOf(i), data[i]);
        Map<Long, float[]> decodedById = new HashMap<>();
        for (int r = 0; r < n; r++) decodedById.put(g.idAt(r), g.rawVector(r));
        double worst = 0;
        for (float[] q : vectors(40, dim, 77)) {
            for (Hit h : g.search(q, 5, null)) {
                float[] decoded = decodedById.get(h.id());
                double onCodes = 0,
                    onOriginal = 0;
                for (int j = 0; j < dim; j++) {
                    double a = q[j] - decoded[j],
                        b = q[j] - byId.get(h.id())[j];
                    onCodes += a * a;
                    onOriginal += b * b;
                }
                assertEquals(-onCodes, h.score(), 1e-3, "the score of " + h.id() + " is the distance to its decoded codes");
                worst = Math.max(worst, Math.abs(-onOriginal - h.score()));
            }
        }
        assertTrue(worst < 0.1, "the largest score error is " + worst);
    }

    @Test
    void recallIsClose() {
        final int n = 2000,
            dim = 32;
        float[][] data = vectors(n, dim, 33);
        for (Metric metric : new Metric[] { Metric.L2, Metric.COSINE }) {
            SealedGraph g = graph(data, metric, only());
            double r = 0;
            float[][] qs = vectors(100, dim, 99);
            for (float[] q : qs) r += recall(g.search(q, 10, null), exactTopK(data, q, 10, metric));
            r /= qs.length;
            assertTrue(r > 0.9, metric + ": recall " + r);
        }
    }

    @Test
    void theFileHasNoVectorAndReadsBackWhateverTheStorage() throws IOException {
        final int n = 900,
            dim = 20;
        float[][] data = vectors(n, dim, 9);
        SealedGraph g = graph(data, Metric.COSINE, only());
        SealedGraph full = graph(data, Metric.COSINE, params(true));
        long[] vers = versOf(n);
        Path f = tmp.resolve("only.tvs"),
            f32 = tmp.resolve("full.tvs");
        SegmentInfo w = SegmentWriter.write(g, vers, f);
        SegmentWriter.write(full, vers, f32);
        assertEquals(w, SegmentReader.inspect(f));
        assertNull(w.section(SegmentFormat.S_VEC));
        assertNull(w.section(SegmentFormat.S_VEC16));
        assertNotNull(w.section(SegmentFormat.S_SQ8_CODES));
        // a new major: a release that does not know the mode stops on the file (unsupported) and never serves an older checkpoint instead
        assertEquals(SegmentFormat.MAJOR_CODES_ONLY, w.major());
        assertEquals(0, w.minor());
        assertEquals(SegmentFormat.MAJOR, SegmentReader.inspect(f32).major());
        assertTrue(w.params().sq8Only());
        assertTrue(Files.size(f) < Files.size(f32) - 3L * n * dim);
        for (TieredIndex.VectorStorage storage : TieredIndex.VectorStorage.values()) {
            SegmentReader.Loaded l = SegmentReader.readFull(f, true, storage);
            assertTrue(l.graph().vectors instanceof SealedVectors.Codes, storage.name());
            assertTrue(l.graph().params.sq8Only());
            assertArrayEquals(vectorsOf(g), vectorsOf(l.graph()));
            assertEquals(g.bytesHeld(), l.graph().bytesHeld());
            for (float[] q : vectors(30, dim, 3)) {
                Hit[] a = g.search(q, 10, null),
                    b = l.graph().search(q, 10, null);
                assertEquals(a.length, b.length);
                for (int i = 0; i < a.length; i++) {
                    assertEquals(a[i].id(), b[i].id());
                    assertEquals(Float.floatToIntBits(a[i].score()), Float.floatToIntBits(b[i].score()));
                }
            }
        }
        // the same file written again from the loaded graph is the same bytes
        Path again = tmp.resolve("again.tvs");
        SegmentWriter.write(SegmentReader.read(f, true), vers, again);
        assertArrayEquals(Files.readAllBytes(f), Files.readAllBytes(again));
    }

    @Test
    void aFlagWithoutCodesIsDamage() throws IOException {
        float[][] data = vectors(300, 12, 2);
        Path f = tmp.resolve("only.tvs");
        SegmentWriter.write(graph(data, Metric.L2, only()), versOf(300), f);
        // footer flags: SQ8 bit cleared while the codes-only bit stays
        SegmentInfo si = SegmentReader.inspect(f);
        byte[] bytes = Files.readAllBytes(f);
        java.nio.ByteBuffer b = java.nio.ByteBuffer.wrap(bytes).order(java.nio.ByteOrder.LITTLE_ENDIAN);
        long footerOff = b.getLong(bytes.length - 32 + 8);
        int flagsAt = (int) footerOff + SegmentFormat.F_FLAGS;
        assertEquals(1 | 8, b.getInt(flagsAt));
        b.putInt(flagsAt, 8);
        java.util.zip.CRC32C crc = new java.util.zip.CRC32C();
        int footerLen = b.getInt(bytes.length - 32 + 16);
        crc.update(bytes, (int) footerOff, footerLen);
        b.putInt(bytes.length - 32 + 20, (int) crc.getValue());
        Path bad = tmp.resolve("bad.tvs");
        Files.write(bad, bytes);
        assertThrows(SegmentFormat.CorruptException.class, () -> SegmentReader.inspect(bad));
        assertEquals(si.n(), 300);
    }

    @Test
    void theMajorAndTheFlagSayTheSameThing() throws IOException {
        float[][] data = vectors(300, 12, 2);
        long[] vers = versOf(300);
        SealedGraph only = graph(data, Metric.L2, only()),
            plain = graph(data, Metric.L2, params(true));
        // codes only in a file of major 1: damage; a file of major 2 that is not codes only: a format this reader does not know
        Path flagInMajor1 = tmp.resolve("flag-in-1.tvs"),
            major2 = tmp.resolve("major-2.tvs");
        SegmentWriter.write(only, vers, flagInMajor1, SegmentFormat.MAJOR, 0, java.util.List.of());
        SegmentWriter.write(plain, vers, major2, SegmentFormat.MAJOR_CODES_ONLY, 0, java.util.List.of());
        assertThrows(SegmentFormat.CorruptException.class, () -> SegmentReader.inspect(flagInMajor1));
        assertThrows(SegmentFormat.UnsupportedException.class, () -> SegmentReader.inspect(major2));
    }

    @Test
    void aMajor2FileWithoutTheFlagIsUnsupportedWhateverSectionsItHolds() throws IOException {
        float[][] data = vectors(300, 12, 2);
        Path f = tmp.resolve("only-2.tvs");
        SegmentWriter.write(graph(data, Metric.L2, only()), versOf(300), f);
        byte[] bytes = Files.readAllBytes(f);
        java.nio.ByteBuffer b = java.nio.ByteBuffer.wrap(bytes).order(java.nio.ByteOrder.LITTLE_ENDIAN);
        long footerOff = b.getLong(bytes.length - 32 + 8);
        int flagsAt = (int) footerOff + SegmentFormat.F_FLAGS;
        // the codes-only flag cleared in a CRC-valid footer: major 2, no VEC and no VEC16; a format this reader does not know, never damage
        b.putInt(flagsAt, 1);
        java.util.zip.CRC32C crc = new java.util.zip.CRC32C();
        crc.update(bytes, (int) footerOff, b.getInt(bytes.length - 32 + 16));
        b.putInt(bytes.length - 32 + 20, (int) crc.getValue());
        Path bad = tmp.resolve("major2-no-flag.tvs");
        Files.write(bad, bytes);
        assertThrows(SegmentFormat.UnsupportedException.class, () -> SegmentReader.inspect(bad));
        assertEquals(SegmentFormat.MAJOR_CODES_ONLY, SegmentReader.inspect(f).major());
    }

    @Test
    void theExternalVectorsFlagBesideCodesOnlyIsDamage() throws IOException {
        float[][] data = vectors(300, 12, 2);
        Path f = tmp.resolve("only.tvs");
        SegmentWriter.write(graph(data, Metric.L2, only()), versOf(300), f);
        byte[] bytes = Files.readAllBytes(f);
        java.nio.ByteBuffer b = java.nio.ByteBuffer.wrap(bytes).order(java.nio.ByteOrder.LITTLE_ENDIAN);
        long footerOff = b.getLong(bytes.length - 32 + 8);
        int flagsAt = (int) footerOff + SegmentFormat.F_FLAGS;
        b.putInt(flagsAt, 1 | 4 | 8);
        java.util.zip.CRC32C crc = new java.util.zip.CRC32C();
        crc.update(bytes, (int) footerOff, b.getInt(bytes.length - 32 + 16));
        b.putInt(bytes.length - 32 + 20, (int) crc.getValue());
        Path bad = tmp.resolve("bad-external.tvs");
        Files.write(bad, bytes);
        assertThrows(SegmentFormat.CorruptException.class, () -> SegmentReader.inspect(bad));
    }

    @ParameterizedTest
    @EnumSource(TieredIndex.MergeMode.class)
    void aTierKeepsOnlyCodesThroughSealMergeCheckpointAndOpen(TieredIndex.MergeMode mode) throws IOException {
        final int n = 3000,
            dim = 24;
        float[][] data = vectors(n, dim, 12);
        TieredIndex.Config cfg = new TieredIndex.Config(1 << 20, 0L, 10, 8, 4, 0.3, 0, 4, Quant.NONE, only(), 1).withMergeMode(mode);
        Path dir = tmp.resolve("tier");
        float[][] qs = vectors(20, dim, 4);
        Hit[][] before = new Hit[qs.length][];
        Set<Long>[] exact = new Set[qs.length];
        for (int i = 0; i < qs.length; i++) exact[i] = exactTopK(data, qs[i], 10, Metric.L2);
        try (TieredIndex t = new TieredIndex(dim, Metric.L2, cfg)) {
            for (int i = 0; i < n / 2; i++) t.add(idOf(i), data[i]);
            t.sealNow();
            for (int i = n / 2; i < n; i++) t.add(idOf(i), data[i]);
            t.sealNow();
            assertTrue(t.awaitIdle(60_000));
            assertEquals(2, t.segmentCount());
            t.mergeNow();
            assertTrue(t.awaitIdle(60_000));
            assertEquals(1, t.segmentCount());
            double r = 0;
            for (int i = 0; i < qs.length; i++) {
                before[i] = t.search(qs[i], 10, null, 100);
                r += recall(before[i], exact[i]);
            }
            assertTrue(r / qs.length > 0.9, "recall after the merge " + r / qs.length);
            t.checkpoint(dir);
        }
        try (var s = Files.list(dir)) {
            for (Path p : (Iterable<Path>) s::iterator) {
                if (!p.getFileName().toString().endsWith(".tvs")) continue;
                SegmentInfo si = SegmentReader.inspect(p);
                assertNull(si.section(SegmentFormat.S_VEC));
                assertNull(si.section(SegmentFormat.S_VEC16));
                assertTrue(si.params().sq8Only());
            }
        }
        for (TieredIndex.VectorStorage storage : TieredIndex.VectorStorage.values()) {
            try (TieredIndex t = TieredIndex.open(dir, cfg.withVectorStorage(storage))) {
                assertTrue(t.awaitIdle(60_000));
                assertEquals(n, t.size());
                for (int i = 0; i < qs.length; i++) {
                    Hit[] got = t.search(qs[i], 10, null, 100);
                    assertEquals(before[i].length, got.length);
                    for (int j = 0; j < got.length; j++) assertEquals(before[i][j].id(), got[j].id(), storage.name());
                }
            }
        }
        // the mode is set at creation: a configuration without it does not open these segments, in either direction
        TieredIndex.Config plain = TieredIndex.Config.defaults().withGraph(params(true));
        assertThrows(SegmentFormat.MismatchException.class, () -> TieredIndex.open(dir, plain));
    }

    private static Map<Long, float[]> decodedRows(Path dir) throws IOException {
        Map<Long, float[]> rows = new HashMap<>();
        try (var s = Files.list(dir)) {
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
    void aMergeDoesNotDriftTheCodes(TieredIndex.MergeMode mode) throws IOException {
        final int n = 3000,
            dim = 32;
        float[][] data = vectors(n, dim, 21);
        for (Metric metric : new Metric[] { Metric.L2, Metric.COSINE }) {
            TieredIndex.Config cfg = new TieredIndex.Config(1 << 20, 0L, 10, 8, 4, 0.3, 0, 4, Quant.NONE, only(), 1).withMergeMode(mode);
            Path before = tmp.resolve("before-" + metric + mode),
                after = tmp.resolve("after-" + metric + mode);
            try (TieredIndex t = new TieredIndex(dim, metric, cfg)) {
                for (int i = 0; i < n / 2; i++) t.add(idOf(i), data[i]);
                t.sealNow();
                for (int i = n / 2; i < n; i++) t.add(idOf(i), data[i]);
                t.sealNow();
                assertTrue(t.awaitIdle(60_000));
                assertEquals(2, t.segmentCount());
                t.checkpoint(before);
                t.mergeNow();
                assertTrue(t.awaitIdle(60_000));
                assertEquals(1, t.segmentCount());
                t.checkpoint(after);
            }
            Map<Long, float[]> a = decodedRows(before),
                b = decodedRows(after);
            assertEquals(n, a.size());
            assertEquals(a.keySet(), b.keySet());
            double worst = 0;
            for (Map.Entry<Long, float[]> e : a.entrySet()) {
                float[] y = b.get(e.getKey());
                for (int j = 0; j < dim; j++) worst = Math.max(worst, Math.abs(e.getValue()[j] - y[j]));
            }
            // one step of the codes is about 1/255 of the range of a row (about 0.02 here): the decoded rows agree far below it
            assertTrue(worst < 1e-5, metric + " " + mode + ": the largest change of a decoded element is " + worst);
        }
    }

    @Test
    void aWithVectorsDirectoryDoesNotOpenAsCodesOnly() throws IOException {
        final int dim = 12;
        float[][] data = vectors(400, dim, 5);
        Path dir = tmp.resolve("plain");
        TieredIndex.Config plain = TieredIndex.Config.defaults().withGraph(params(true));
        try (TieredIndex t = new TieredIndex(dim, Metric.L2, plain)) {
            for (int i = 0; i < 400; i++) t.add(idOf(i), data[i]);
            t.sealNow();
            assertTrue(t.awaitIdle(60_000));
            t.checkpoint(dir);
        }
        TieredIndex.Config codes = TieredIndex.Config.defaults().withGraph(only());
        assertThrows(SegmentFormat.MismatchException.class, () -> TieredIndex.open(dir, codes));
        // with the records at hand, the open builds the index again in the mode of the configuration
        try (
            TieredIndex t = TieredIndex.open(dir, dim, Metric.L2, codes, () -> {
                java.util.List<TieredIndex.IdVector> rows = new java.util.ArrayList<>();
                for (int i = 0; i < 400; i++) rows.add(new TieredIndex.IdVector(idOf(i), data[i]));
                return rows;
            })
        ) {
            assertTrue(t.awaitIdle(60_000));
            assertEquals(400, t.size());
            assertTrue(t.openFallbackCause() instanceof SegmentFormat.MismatchException);
        }
    }

    @ParameterizedTest
    @ValueSource(booleans = { false, true })
    void aTailOnlyCheckpointRecordsTheMode(boolean only) throws IOException {
        final int dim = 12;
        float[][] data = vectors(200, dim, 6);
        Path dir = tmp.resolve("tail-only-" + only);
        TieredIndex.Config mine = TieredIndex.Config.defaults().withGraph(only ? only() : params(true)),
            other = TieredIndex.Config.defaults().withGraph(only ? params(true) : only());
        try (TieredIndex t = new TieredIndex(dim, Metric.L2, mine)) {
            for (int i = 0; i < 200; i++) t.add(idOf(i), data[i]);
            assertEquals(0, t.segmentLayouts().size(), "no sealed segment, only a tail");
            t.checkpoint(dir);
        }
        // nothing but the manifest says the mode: refused under the other setting, opened under its own
        SegmentFormat.MismatchException refused = assertThrows(SegmentFormat.MismatchException.class, () -> TieredIndex.open(dir, other));
        assertTrue(refused.getMessage().contains("sq8Only"), refused.getMessage());
        try (TieredIndex t = TieredIndex.open(dir, mine)) {
            assertEquals(200, t.size());
        }
    }
}
