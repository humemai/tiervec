package ai.humem.tiervec;

import static ai.humem.tiervec.SegmentTestSupport.graph;
import static ai.humem.tiervec.SegmentTestSupport.params;
import static ai.humem.tiervec.SegmentTestSupport.vectors;
import static ai.humem.tiervec.SegmentTestSupport.versOf;
import static org.junit.jupiter.api.Assertions.assertArrayEquals;
import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertInstanceOf;
import static org.junit.jupiter.api.Assertions.assertTrue;

import java.io.IOException;
import java.nio.FloatBuffer;
import java.nio.file.Path;
import java.util.Random;
import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.io.TempDir;
import org.junit.jupiter.params.ParameterizedTest;
import org.junit.jupiter.params.provider.ValueSource;

/**
 * The heap vectors of a sealed segment are several arrays, none of them humongous for G1 under any region size (#367): the geometry of the
 * arrays, that every reader of the vectors gives what one flat array gave, and that a built, a written, and a loaded segment all hold them
 * this way. The gate bar at 2,000 rows is in {@link SealedHeapRegionsTest}.
 */
class OnHeapVectorsTest {
    /** G1 treats an object of half a region or more as humongous, and the smallest region the JVM picks is 1 MiB */
    private static final int HUMONGOUS_BELOW = 512 << 10;

    @TempDir
    Path tmp;

    @ParameterizedTest
    @ValueSource(ints = {1, 3, 24, 64, 384, 512, 768, 1024, 1536, 3072, 4096, 16384, 65536})
    void anArrayIsTheLargestPowerOfTwoOfRowsThatFitsTheTarget(int dim) {
        final int rows = SealedVectors.OnHeap.rowsPerChunk(dim);
        assertEquals(1, Integer.bitCount(rows), "a power of two, so that a row is found with a shift and a mask");
        assertTrue(
                rows == 1 || 4L * rows * dim <= SealedVectors.OnHeap.CHUNK_BYTES,
                "rows " + rows + " of dim " + dim + " fit the target");
        assertTrue(
                4L * 2 * rows * dim > SealedVectors.OnHeap.CHUNK_BYTES,
                "twice the rows would not fit, so this is the largest");
        assertTrue(
                4L * rows * dim + 16 < HUMONGOUS_BELOW,
                "an array of " + rows + " rows of dim " + dim + " and its header are below half of a 1 MiB region");
    }

    @Test
    void theTwoDimensionsOfTheGateHaveTheStatedGeometry() {
        assertEquals(64, SealedVectors.OnHeap.rowsPerChunk(768)); // 196,608 bytes
        assertEquals(32, SealedVectors.OnHeap.rowsPerChunk(1536)); // 196,608 bytes
        // 2,000 rows: 31 full arrays and one of 16 rows (768), 62 and one of 16 rows (1,536)
        assertEquals(32, SealedVectors.OnHeap.allocate(2000, 768).chunks());
        assertEquals(63, SealedVectors.OnHeap.allocate(2000, 1536).chunks());
        assertEquals(64 * 768 * 4, SealedVectors.OnHeap.allocate(2000, 768).maxChunkBytes());
        assertEquals(32 * 1536 * 4, SealedVectors.OnHeap.allocate(2000, 1536).maxChunkBytes());
    }

    @ParameterizedTest
    @ValueSource(ints = {0, 1, 63, 64, 65, 127, 128, 129, 1000})
    void everyReaderGivesWhatOneFlatArrayGave(int n) {
        final int dim = 768;
        final float[] flat = new float[n * dim];
        final Random r = new Random(n);
        for (int i = 0; i < flat.length; i++) flat[i] = r.nextFloat() - 0.5f;
        final SealedVectors.OnHeap v = SealedVectors.OnHeap.of(flat, dim);
        assertEquals(flat.length, v.length());
        assertEquals(4L * flat.length, v.heapBytes());
        assertEquals((n + 63) / 64, v.chunks());
        final float[] q = new float[dim];
        for (int i = 0; i < dim; i++) q[i] = r.nextFloat() - 0.5f;
        final float[] into = new float[dim + 5];
        for (int row = 0; row < n; row++) {
            final float[] want = java.util.Arrays.copyOfRange(flat, row * dim, (row + 1) * dim);
            assertArrayEquals(want, v.row(row), "row " + row);
            v.copy(row, into, 5);
            assertArrayEquals(want, java.util.Arrays.copyOfRange(into, 5, dim + 5), "copy of row " + row);
            assertEquals(Kern.l2(q, 0, flat, row * dim, dim), v.l2(q, row, null), "l2 of row " + row);
            assertEquals(Kern.dot(q, 0, flat, row * dim, dim), v.dot(q, row, null), "dot of row " + row);
        }
        // put: every start and length, among them the ones that cross the end of an array in the middle of a row
        for (int from : new int[] {0, 1, dim - 1, 64 * dim - 3, 64 * dim, 64 * dim + 7}) {
            for (int count : new int[] {0, 1, dim, 64 * dim + 5, flat.length}) {
                if (from + count > flat.length) continue;
                final FloatBuffer b = FloatBuffer.allocate(count);
                v.put(b, from, count);
                assertArrayEquals(
                        java.util.Arrays.copyOfRange(flat, from, from + count),
                        b.array(),
                        "put from " + from + " count " + count);
            }
        }
    }

    @ParameterizedTest
    @ValueSource(ints = {768, 1536})
    void aBuiltAWrittenAndALoadedSegmentHoldTheirVectorsInSmallArrays(int dim) throws IOException {
        final int n = 2000;
        final SealedGraph built = graph(vectors(n, dim, 5), Metric.COSINE, params(false));
        final SealedVectors.OnHeap b = assertInstanceOf(SealedVectors.OnHeap.class, built.vectors);
        assertTrue(b.maxChunkBytes() + 16 < HUMONGOUS_BELOW, "built: arrays of " + b.maxChunkBytes() + " bytes");
        assertEquals(4L * n * dim, b.heapBytes());

        final Path file = tmp.resolve("seg-" + dim + ".tvs");
        SegmentWriter.write(built, versOf(n), file);
        final SealedGraph loaded = SealedGraph.load(file);
        final SealedVectors.OnHeap l = assertInstanceOf(SealedVectors.OnHeap.class, loaded.vectors);
        assertTrue(l.maxChunkBytes() + 16 < HUMONGOUS_BELOW, "loaded: arrays of " + l.maxChunkBytes() + " bytes");
        for (int row = 0; row < n; row++) assertArrayEquals(built.rawVector(row), loaded.rawVector(row), "row " + row);

        final SealedVectors.OnHeap copy = assertInstanceOf(SealedVectors.OnHeap.class, loaded.heapCopy());
        assertEquals(l.chunks(), copy.chunks());
        for (int row = 0; row < n; row += 97)
            assertArrayEquals(built.rawVector(row), copy.row(row), "copy of row " + row);
    }
}
