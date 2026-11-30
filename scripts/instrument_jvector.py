#!/usr/bin/env python3
"""Copy JVector's VectorUtil.java and make its distance methods count their calls (issue #249).

The merge comparison (src/bench/jvector/.../CompactorMerges.java) reports the distance computations of a JVector merge. JVector has no such
counter, so the comparison compiles this copy of VectorUtil.java and puts it on the class path before the JVector jar, where it replaces the
class of the jar. Every score that JVector's graph code computes on float vectors or on codes goes through this class (the similarity
functions, the score providers, the compactor, the product quantization). One line is added at the top of each method that scores, which adds
to ai.humem.tiervec.JvCount (src/bench/jvector). The script fails when a method is not there exactly once, and when the class has a public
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
    "public static void dotProductMulti(VectorFloat<?> vector, VectorFloat<?>[] queries, int count, float[] out) {": C + "full(count);",
    "public static float dotProduct(VectorFloat<?> a, int aoffset, VectorFloat<?> b, int boffset, int length) {": C + "sub(length);",
    "public static float squareL2Distance(VectorFloat<?> a, int aoffset, VectorFloat<?> b, int boffset, int length) {": C + "sub(length);",
    "public static int tryClosestCentroid(VectorFloat<?> point, int pointOffset,": None,  # signature on two lines, see below
    "public static void calculatePartialSums(VectorFloat<?> codebook, int codebookIndex, int size, int clusterCount, VectorFloat<?> query, int offset, VectorSimilarityFunction vsf, VectorFloat<?> partialSums) {":
        C + "sub((long) size * clusterCount);",
    "public static float assembleAndSum(VectorFloat<?> data, int dataBase, ByteSequence<?> dataOffsets) {": C + "codes(1);",
    "public static float assembleAndSum(VectorFloat<?> data, int dataBase, ByteSequence<?> dataOffsets, int dataOffsetsOffset, int dataOffsetsLength) {": C + "codes(1);",
    "public static float assembleAndSumPQ(VectorFloat<?> data, int subspaceCount, ByteSequence<?> dataOffsets1, int dataOffsetsOffset1, ByteSequence<?> dataOffsets2, int dataOffsetsOffset2, int clusterCount) {": C + "codes(1);",
    "public static float dotProduct(ByteSequence<?> a, ByteSequence<?> b) {": C + "codes(1);",
    "public static float squareL2Distance(ByteSequence<?> a, ByteSequence<?> b) {": C + "codes(1);",
    "public static float cosine(ByteSequence<?> a, ByteSequence<?> b) {": C + "codes(1);",
    "public static int hammingDistance(long[] v1, long[] v2) {": C + "codes(1);",
    "public static float pqDecodedCosineSimilarity(ByteSequence<?> encoded, int clusterCount, VectorFloat<?> partialSums, VectorFloat<?> aMagnitude, float bMagnitude) {": C + "codes(1);",
    "public static float pqDecodedCosineSimilarity(ByteSequence<?> encoded, int encodedOffset, int encodedLength, int clusterCount, VectorFloat<?> partialSums, VectorFloat<?> aMagnitude, float bMagnitude) {": C + "codes(1);",
    "public static float nvqDotProduct8bit(VectorFloat<?> vector, ByteSequence<?> bytes, float growthRate, float midpoint, float minValue, float maxValue) {": C + "codes(1);",
    "public static float nvqSquareL2Distance8bit(VectorFloat<?> vector, ByteSequence<?> bytes, float growthRate, float midpoint, float minValue, float maxValue) {": C + "codes(1);",
}
CLOSEST_SECOND = "VectorFloat<?> centroids, int centroidCount, int dimension) {"

# public static methods that compute no score of two vectors (arithmetic on one vector, the NVQ helpers that do not score, checks)
NOT_SCORES = {
    "tryScaleTo", "trySubtractAddInPlace", "tryUpdateKMeansDistances", "l2normalize", "sum", "scale", "addInPlace", "subInPlace", "sub",
    "minInPlace", "calculatePartialSelfMagnitudes", "max", "min", "nvqMin", "nvqScale", "nvqSub", "supportsNvqCosine8bitPacked",
    "nvqCosine8bitPacked", "nvqCosine8bit", "nvqShuffleQueryInPlace8bit", "nvqQuantize8bit", "nvqLoss", "tryNvqGrowthRate", "nvqUniformLoss",
}


def main(src: Path, out: Path) -> None:
    lines = src.read_text(encoding="utf-8").split("\n")
    known = {re.match(r"public static \S+ (\w+)\(", k).group(1) for k in COUNTED}
    for line in lines:
        m = re.match(r"\s*public static (?:<[^>]*> )?\S+ (\w+)\(", line)
        if m and m.group(1) not in known and m.group(1) not in NOT_SCORES:
            sys.exit(f"{src}: public static method {m.group(1)} is not known to this script; decide whether it scores, then add it")
    result = []
    found = {k: 0 for k in COUNTED}
    i = 0
    while i < len(lines):
        line = lines[i]
        result.append(line)
        key = line.strip()
        if key in COUNTED:
            found[key] += 1
            indent = line[: len(line) - len(line.lstrip())] + "  "
            if COUNTED[key] is None:
                i += 1
                if i >= len(lines) or lines[i].strip() != CLOSEST_SECOND:
                    sys.exit(f"{src}: the signature of tryClosestCentroid does not end as expected")
                result.append(lines[i])
                result.append(indent + C + "sub((long) centroidCount * dimension);")
            else:
                result.append(indent + COUNTED[key])
        i += 1
    bad = {k: n for k, n in found.items() if n != 1}
    if bad:
        sys.exit(f"{src}: these methods are not there exactly once: {bad}")
    dst = out / "io/github/jbellis/jvector/vector/VectorUtil.java"
    dst.parent.mkdir(parents=True, exist_ok=True)
    dst.write_text("\n".join(result), encoding="utf-8")
    print(f"wrote {dst}: {len(COUNTED)} methods count")


if __name__ == "__main__":
    if len(sys.argv) != 3:
        sys.exit(__doc__)
    main(Path(sys.argv[1]), Path(sys.argv[2]))
