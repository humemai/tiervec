#!/usr/bin/env python3
"""Copy JVector's VectorUtil.java and make its distance methods count their calls (issue #249).

The merge comparison (java/src/bench/jvector/.../CompactorMerges.java) reports the distance computations of a JVector merge. JVector has no such
counter, so the comparison compiles this copy of VectorUtil.java and puts it on the class path before the JVector jar, where it replaces the
class of the jar. Every score that JVector's graph code computes on float vectors or on codes goes through this class (the similarity
functions, the score providers, the compactor, the product quantization). One line is added at the top of each method that scores, which adds
to ai.humem.tiervec.JvCount (java/src/bench/jvector). The script fails when a method is not there exactly once, and when the class has a public
static method that it does not know, so that a new scoring method of a newer JVector cannot go uncounted without notice.

usage: instrument_jvector.py VECTORUTIL_JAVA OUT
    VECTORUTIL_JAVA is io/github/jbellis/jvector/vector/VectorUtil.java of the JVector sources (the sources jar of the release, or a checkout).
    OUT is a directory; the copy is written to OUT/io/github/jbellis/jvector/vector/VectorUtil.java.
"""

import re
import sys
from pathlib import Path

C = "ai.humem.tiervec.JvCount."

# the first line of a method (without its indentation) -> the line that goes under it
COUNTED = {
    "public static float dotProduct(VectorFloat<?> a, VectorFloat<?> b) {": C + "full(1);",
    "public static float cosine(VectorFloat<?> a, VectorFloat<?> b) {": C + "full(1);",
    "public static float squareL2Distance(VectorFloat<?> a, VectorFloat<?> b) {": C + "full(1);",
    "public static void dotProductMulti(VectorFloat<?> vector, VectorFloat<?>[] queries, int count, float[] out) {": C
    + "full(count);",
    "public static float dotProduct(VectorFloat<?> a, int aoffset, VectorFloat<?> b, int boffset, int length) {": C
    + "sub(length);",
    "public static float squareL2Distance(VectorFloat<?> a, int aoffset, VectorFloat<?> b, int boffset, int length) {": C
    + "sub(length);",
    "public static int tryClosestCentroid(VectorFloat<?> point, int pointOffset,": C
    + "sub((long) centroidCount * dimension);",
    "public static void calculatePartialSums(VectorFloat<?> codebook, int codebookIndex, int size, int clusterCount, VectorFloat<?> query, int offset, VectorSimilarityFunction vsf, VectorFloat<?> partialSums) {": C
    + "sub((long) size * clusterCount);",
    "public static float assembleAndSum(VectorFloat<?> data, int dataBase, ByteSequence<?> dataOffsets) {": C
    + "codes(1);",
    "public static float assembleAndSum(VectorFloat<?> data, int dataBase, ByteSequence<?> dataOffsets, int dataOffsetsOffset, int dataOffsetsLength) {": C
    + "codes(1);",
    "public static float assembleAndSumPQ(VectorFloat<?> data, int subspaceCount, ByteSequence<?> dataOffsets1, int dataOffsetsOffset1, ByteSequence<?> dataOffsets2, int dataOffsetsOffset2, int clusterCount) {": C
    + "codes(1);",
    "public static float dotProduct(ByteSequence<?> a, ByteSequence<?> b) {": C + "codes(1);",
    "public static float squareL2Distance(ByteSequence<?> a, ByteSequence<?> b) {": C + "codes(1);",
    "public static float cosine(ByteSequence<?> a, ByteSequence<?> b) {": C + "codes(1);",
    "public static int hammingDistance(long[] v1, long[] v2) {": C + "codes(1);",
    "public static float pqDecodedCosineSimilarity(ByteSequence<?> encoded, int clusterCount, VectorFloat<?> partialSums, VectorFloat<?> aMagnitude, float bMagnitude) {": C
    + "codes(1);",
    "public static float pqDecodedCosineSimilarity(ByteSequence<?> encoded, int encodedOffset, int encodedLength, int clusterCount, VectorFloat<?> partialSums, VectorFloat<?> aMagnitude, float bMagnitude) {": C
    + "codes(1);",
    "public static float nvqDotProduct8bit(VectorFloat<?> vector, ByteSequence<?> bytes, float growthRate, float midpoint, float minValue, float maxValue) {": C
    + "codes(1);",
    "public static float nvqSquareL2Distance8bit(VectorFloat<?> vector, ByteSequence<?> bytes, float growthRate, float midpoint, float minValue, float maxValue) {": C
    + "codes(1);",
}
# methods that newer JVector has (main after 4.1.0-rc.1): the scores of one query against many vectors, and the score of two codes. A method of
# this table may be absent; one that is there is counted. 4.1.0-rc.2 adds the scores of vectors at native addresses (the `long` overloads).
OPTIONAL = {
    "public static void dotProduct(VectorFloat<?> q, VectorFloat<?>[] targets, int count, float[] results) {": C
    + "full(count);",
    "public static void cosine(VectorFloat<?> q, VectorFloat<?>[] targets, int count, float[] results) {": C
    + "full(count);",
    "public static void squareL2Distance(VectorFloat<?> q, VectorFloat<?>[] targets, int count, float[] results) {": C
    + "full(count);",
    "public static float pqCodePairSimilarity(boolean dot, VectorFloat<?> codebooks, int clusterCount,": C
    + "codes(1);",
    "public static float dotProduct(VectorFloat<?> a, long b, ByteOrder bOrder) {": C
    + "full(1);",
    "public static float dotProduct(VectorFloat<?> a, int aoffset, long b, ByteOrder bOrder, int length) {": C
    + "sub(length);",
    "public static float cosine(VectorFloat<?> a, long b, ByteOrder bOrder) {": C
    + "full(1);",
    "public static float squareL2Distance(VectorFloat<?> a, long b, ByteOrder bOrder) {": C
    + "full(1);",
    "public static float squareL2Distance(VectorFloat<?> a, int aoffset, long b, ByteOrder bOrder, int length) {": C
    + "sub(length);",
    "public static float dotProduct(long a, long b, ByteOrder order, int length) {": C
    + "sub(length);",
    "public static float cosine(long a, long b, ByteOrder order, int length) {": C
    + "sub(length);",
    "public static float squareL2Distance(long a, long b, ByteOrder order, int length) {": C
    + "sub(length);",
    "public static void dotProduct(VectorFloat<?> q, long[] targets, ByteOrder targetOrder, int count, float[] results) {": C
    + "full(count);",
    "public static void cosine(VectorFloat<?> q, long[] targets, ByteOrder targetOrder, int count, float[] results) {": C
    + "full(count);",
    "public static void squareL2Distance(VectorFloat<?> q, long[] targets, ByteOrder targetOrder, int count, float[] results) {": C
    + "full(count);",
    "public static float pqDecodedCosineSimilarity(ByteSequence<?> encoded, int encodedOffset, int encodedLength, int clusterCount, VectorFloat<?> partialSums, VectorFloat<?> aMagnitude, float bMagnitude, int[] scratch) {": C
    + "codes(1);",
    "public static float assembleAndSum(VectorFloat<?> data, int dataBase, ByteSequence<?> dataOffsets, int dataOffsetsOffset, int dataOffsetsLength, int[] scratch) {": C
    + "codes(1);",
    "public static float pqDecodeAndCompare(VectorFloat<?> codebooks, int clusterCount, int width, int subspaces,": C
    + "codes(1);",
    "public static float pqScratchDot(Object scratch, int offset1, int offset2, int length) {": C
    + "codes(1);",
    "public static float pqScratchSquareDistance(Object scratch, int offset1, int offset2, int length) {": C
    + "codes(1);",
    "public static int int8DotProduct(byte[] a, int aOffset, byte[] b, int bOffset, int length) {": C
    + "codes(1);",
    "public static void int8DotProducts(byte[] query, int queryOffset, byte[] rows, int stride, int count, int length, int[] out) {": C
    + "codes(count);",
    "public static void calculatePartialSumsTransposed(VectorFloat<?> transposed, int[] subspaceSizes, int[] subspaceOffsets,": C
    + "sub((long) java.util.Arrays.stream(subspaceSizes).sum() * clusterCount);",
    "public static float closestCentroidsTransposed(VectorFloat<?> transposed, int[] subspaceSizes, int[] subspaceOffsets,": C
    + "sub((long) java.util.Arrays.stream(subspaceSizes).sum() * clusterCount);",
}

# public static methods that compute no score of two vectors (arithmetic on one vector, the NVQ helpers that do not score, checks)
NOT_SCORES = {
    "tryScaleTo",
    "trySubtractAddInPlace",
    "tryUpdateKMeansDistances",
    "l2normalize",
    "sum",
    "scale",
    "addInPlace",
    "subInPlace",
    "sub",
    "minInPlace",
    "calculatePartialSelfMagnitudes",
    "max",
    "min",
    "nvqMin",
    "nvqScale",
    "nvqSub",
    "supportsNvqCosine8bitPacked",
    "nvqCosine8bitPacked",
    "nvqCosine8bit",
    "nvqShuffleQueryInPlace8bit",
    "nvqQuantize8bit",
    "nvqLoss",
    "tryNvqGrowthRate",
    "nvqUniformLoss",
    # 4.1.0-rc.2: the k-means training helpers (as tryUpdateKMeansDistances), scratch handling and the decode of a PQ code, none of which scores
    "tryClosestCentroids",
    "tryClosestCentroidsAnisotropic",
    "tryUpdateMinima",
    "gatherScratch",
    "gatherScratchLength",
    "pqCodePairStride",
    "pqCodePairUsesTable",
    "pqDecodeSupported",
    "pqDecodeScratch",
    "pqDecode",
    "pqScratchClear",
    # a capability flag (JVector 4.1.0-rc.2): whether the provider scores vectors at native addresses
    "supportsInPlaceScoring",
}


def main(src: Path, out: Path) -> None:
    lines = src.read_text(encoding="utf-8").split("\n")
    table = {**COUNTED, **OPTIONAL}
    # every public static method is a signature of the table (an overload of a known name is not enough) or a method that does not score
    for line in lines:
        m = re.match(r"\s*public static (?:<[^>]*> )?\S+ (\w+)\(", line)
        if m and line.strip() not in table and m.group(1) not in NOT_SCORES:
            sys.exit(
                f"{src}: the public static method {line.strip()} is not known to this script; decide whether it scores, then add it"
            )
    result = []
    found = {k: 0 for k in table}
    i = 0
    while i < len(lines):
        line = lines[i]
        result.append(line)
        key = line.strip()
        if key in table:
            found[key] += 1
            indent = line[: len(line) - len(line.lstrip())] + "  "
            # a signature on several lines: the count goes under the line that opens the body
            while not lines[i].rstrip().endswith("{"):
                i += 1
                if i >= len(lines) or "public static" in lines[i]:
                    sys.exit(f"{src}: the signature of {key} has no body")
                result.append(lines[i])
            result.append(indent + table[key])
        i += 1
    bad = {k: n for k, n in found.items() if n != 1 and not (k in OPTIONAL and n == 0)}
    if bad:
        sys.exit(f"{src}: these methods are not there exactly once: {bad}")
    dst = out / "io/github/jbellis/jvector/vector/VectorUtil.java"
    dst.parent.mkdir(parents=True, exist_ok=True)
    dst.write_text("\n".join(result), encoding="utf-8")
    print(f"wrote {dst}: {sum(found.values())} methods count")


if __name__ == "__main__":
    if len(sys.argv) != 3:
        sys.exit(__doc__)
    main(Path(sys.argv[1]), Path(sys.argv[2]))
