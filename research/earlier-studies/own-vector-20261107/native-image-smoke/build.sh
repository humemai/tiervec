#!/usr/bin/env bash
# Compile Toy.java (JDK 25) and build the native image with the GraalVM CE the engine native build uses today.
# usage: build.sh VARIANT
#   v3        Vector API on (the GraalVM 25.2+ default), -march=x86-64-v3
#   v3-novec  -H:-VectorAPISupport, what native/scripts/build-image.sh passes today (oracle/graal#14751), -march=x86-64-v3
#   compat    Vector API on, -march=compatibility (the wheel's baseline x86-64)
# Called by run_all.sh under: systemd-run --user --scope -p MemoryMax=6G -p MemorySwapMax=0 timeout 900 bash build.sh VARIANT
set -euo pipefail
HERE=$(cd "$(dirname "$0")" && pwd)
OUT=~/build-scratch/own-vector-20261107/ni-smoke
JDK=~/build-scratch/exact-scan-micro-20261106/jdk25
G=~/build-scratch/graalvm-dl-25.4.4.1.1/graalvm-community-25.4.4.1.1+1.1
V=${1:?variant}
case "$V" in
  v3) FLAGS="-march=x86-64-v3" ;;
  v3-novec) FLAGS="-march=x86-64-v3 -H:-VectorAPISupport" ;;
  compat) FLAGS="-march=compatibility" ;;
  *) echo "unknown variant $V" >&2; exit 2 ;;
esac
mkdir -p "$OUT/classes"
"$JDK/bin/javac" --add-modules jdk.incubator.vector -d "$OUT/classes" "$HERE/Toy.java" 2>&1 | tee "$OUT/javac.log"
export JAVA_HOME=$G PATH=$G/bin:$PATH
# -O3 and -J-Xmx as in native/scripts/build-image.sh. No -H:PriorityForceInline: the toy keeps Vector objects inside one method.
# shellcheck disable=SC2086
"$G/bin/native-image" -cp "$OUT/classes" --add-modules jdk.incubator.vector --no-fallback -O3 $FLAGS -J-Xmx5g -H:NumberOfThreads=2 \
  -o "$OUT/toy-$V" Toy > "$OUT/build-$V.log" 2>&1
echo "built $OUT/toy-$V ($FLAGS)"
grep -a -i -E 'vector|warn|error|Finished generating' "$OUT/build-$V.log" | head -20 || true
