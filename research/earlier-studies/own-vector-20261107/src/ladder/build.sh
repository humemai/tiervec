#!/usr/bin/env bash
# Build the ladder (queue lines ownvec-ladder-test and the run lines; ladder.sh rebuilds before every run so a stale copy never runs).
#  1. the native kernels, twice from native/ladder.c with gcc: libladder_vec.so (-O3 -mavx2 -mfma) and the scalar twin libladder_scalar.so
#     (-O2 -fno-tree-vectorize -fno-tree-slp-vectorize -mno-avx). The flavors are verified in the object code with objdump (the vec library must contain
#     vfmadd, the scalar library no ymm register), not assumed from the flags.
#  2. the Java sources with JDK 25 into $BASE/classes: src/common, src/harness (all of it, with the jvector jars on the class path, as harness/build.sh
#     does), src/graph (not its tests) and src/ladder (with its test). No other tier is needed.
# Self-contained: absolute JDK path, timeouts. Exit status nonzero on any failure.
set -uo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
SRC="$(cd "$HERE/.." && pwd)"
JDK25=~/build-scratch/exact-scan-micro-20261106/jdk25
BASE=~/build-scratch/own-vector-20261107/ladder
JVJ=~/build-scratch/jars-a3a5d12457/arcadedb-lib
CP="$JVJ/jvector-4.0.2.jar:$JVJ/agrona-1.20.0.jar:$JVJ/slf4j-api-2.0.20.jar:$JVJ/slf4j-jdk14-2.0.20.jar:$JVJ/lz4-java-1.12.1.jar"
mkdir -p "$BASE/native" || exit 1

echo "gcc: $(command -v gcc) $(timeout 60 gcc --version 2>&1 | head -1)"
timeout 300 gcc -O3 -mavx2 -mfma -shared -fPIC -fno-math-errno -Wall -Wextra -o "$BASE/native/libladder_vec.so" "$HERE/native/ladder.c" || { echo "GCC BUILD FAILED (vec)"; exit 1; }
timeout 300 gcc -O2 -fno-tree-vectorize -fno-tree-slp-vectorize -mno-avx -shared -fPIC -fno-math-errno -Wall -Wextra -o "$BASE/native/libladder_scalar.so" "$HERE/native/ladder.c" || { echo "GCC BUILD FAILED (scalar)"; exit 1; }
if command -v objdump > /dev/null 2>&1; then
  fma=$(objdump -d "$BASE/native/libladder_vec.so" | grep -c 'vfmadd')
  ymm=$(objdump -d "$BASE/native/libladder_scalar.so" | grep -c 'ymm')
  echo "objdump: vec library vfmadd instructions: $fma; scalar library ymm references: $ymm"
  [ "$fma" -gt 0 ] || { echo "VEC LIBRARY HAS NO FMA: wrong flavor"; exit 1; }
  [ "$ymm" -eq 0 ] || { echo "SCALAR LIBRARY USES YMM: not a scalar twin"; exit 1; }
else
  echo "objdump missing: flavor check skipped"
fi

OUT="$BASE/classes"
rm -rf "$OUT"; mkdir -p "$OUT" || exit 1
FILES=$(find "$SRC/common" "$SRC/harness" "$SRC/ladder" -name '*.java'; find "$SRC/graph" -maxdepth 1 -name '*.java')
# shellcheck disable=SC2086
timeout 600 "$JDK25/bin/javac" -nowarn --add-modules jdk.incubator.vector -cp "$CP" -d "$OUT" $FILES || { echo "JAVAC FAILED"; exit 1; }
for c in LadK LadGraph LadBase LadSearch1 LadSearch2 LadNative LadSearch3 LadSearch4 Ladder LadderTest GraphIndex SealedGraph Kern Heap; do
  [ -f "$OUT/com/humemai/vec/$c.class" ] || { echo "MISSING class $c in $OUT"; exit 1; }
done
echo "built $OUT with $("$JDK25/bin/javac" -version 2>&1); native libraries in $BASE/native"
exit 0
