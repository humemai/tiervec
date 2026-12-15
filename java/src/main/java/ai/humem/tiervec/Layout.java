package ai.humem.tiervec;

/**
 * How a segment is held, and the arithmetic of memory that the choice between the layouts rests on (#325). A segment holds its fp32 vectors
 * in a heap array or in its mapped segment file ({@code mapped}), and SQ8 codes of them on the heap or none ({@code sq8}). Under
 * {@link TieredIndex.VectorStorage#AUTO} a tier holds its segments in one of two layouts: fp32 on the heap, or compact (SQ8 codes on the heap
 * and fp32 mapped); with {@code graph.sq8} the first one has codes too. Every figure here is arithmetic over the rows, the dimension, and
 * {@code M}; none is a measurement. With {@code fp16} (#568) the sealed vectors are an fp16 copy on the heap, 2 * dim bytes a row (the Rust build widens it to fp32 on load and holds 4 * dim), and are never mapped.
 * With {@code codesOnly} ({@code graph.sq8Only}, #562) a sealed row holds its codes and no vector at all, on the heap: no layout is smaller, so a
 * tier of this mode has one layout under any {@code vectorStorage}.
 */
record Layout(boolean sq8, boolean mapped, boolean fp16, boolean codesOnly) {
    /** a layout with its vectors: the fp32 copy, mapped or on the heap, or the fp16 copy */
    Layout(boolean sq8, boolean mapped, boolean fp16) {
        this(sq8, mapped, fp16, false);
    }

    /** the layout of a tier that is configured with {@code graph}, on the heap */
    static Layout onHeap(GraphIndex.Params graph) {
        return new Layout(graph.sq8(), false, graph.fp16(), graph.sq8Only());
    }

    /** the layout that a tier under {@code AUTO} takes when its rows do not fit in fp32 on the heap */
    static Layout compact(GraphIndex.Params graph) {
        if (graph.sq8Only()) return onHeap(graph); // the codes are all there is; nothing is smaller
        // an fp16 copy is never mapped and codes beside it add heap, so its compact layout is the heap layout: no change that grows the heap
        return graph.fp16() ? new Layout(graph.sq8(), true, true) : new Layout(true, true, false);
    }

    /** the bytes of a vector in a graph under construction: fp32, and with SQ8 the codes and their three numbers */
    long graphVectorBytes(int dim) {
        return 4L * dim + (sq8 ? dim + 12L : 0L); // the builder holds the fp32 vector in every mode (#562 too)
    }

    /** the bytes of the full-precision vector of a sealed row on the heap: the fp16 copy, or the fp32 vector unless it is mapped from its file */
    long sealedVectorBytes(int dim) {
        return codesOnly ? 0L : fp16 ? 2L * dim : mapped ? 0L : 4L * dim;
    }

    /**
     * the peak of a build per row: the graph being built and its sealed copy, each with the vector (and codes) and about 12 * M bytes of
     * links, and 200 bytes around them. The sealed copy holds {@link #sealedVectorBytes} in place of the builder's fp32 vector: none when it is
     * mapped from its file, 2 * dim with the fp16 copy
     */
    long buildBytesPerRow(int dim, int m) {
        return 2L * (graphVectorBytes(dim) + 12L * m) + 200L - 4L * dim + sealedVectorBytes(dim);
    }

    /** one block of the graph builder, which allocates its slots {@value GraphIndex#CHUNK} at a time; per slot also id, state, degree, links */
    long buildBlockBytes(int dim) {
        return (long) GraphIndex.CHUNK * (graphVectorBytes(dim) + 20L);
    }

    /**
     * the estimate of a build of {@code rows} rows; no rows, no build. It counts rows only: the visited-stamp array that every build thread
     * holds, the single one too ({@code int[] stamp} of the builder's scratch, 1,024 entries at the start and doubled as it grows, so up to
     * about 8 bytes per row per thread), is not in it, as in the Rust build. At 768 dimensions and M 16 that is at most about 0.12 percent
     * per thread; it matters only at small dimensions and for builds of a few hundred rows.
     */
    long buildBytes(long rows, int dim, int m) {
        return rows <= 0 ? 0L : rows * buildBytesPerRow(dim, m) + buildBlockBytes(dim);
    }

    /** the heap that a row of a sealed segment holds: the vector unless it is mapped, the codes, and the links, ids, and versions */
    long rowBytes(int dim, int m) {
        return sealedVectorBytes(dim) + (sq8 ? dim + 12L : 0L) + 12L * m + 100L;
    }

    /**
     * what a tier of {@code rows} rows needs to stay in this layout: the rows, and room for one more build of at most {@code part} rows with
     * the free heap that G1 wants above it (7/4 of the estimate, issue 13)
     */
    long tierBytes(long rows, long part, int dim, int m) {
        return rows * rowBytes(dim, m) + (buildBytes(Math.min(rows, part), dim, m) / 4) * 7;
    }
}
