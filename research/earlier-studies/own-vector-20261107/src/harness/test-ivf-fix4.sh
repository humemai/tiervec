#!/usr/bin/env bash
# test-ivf-fix4.sh (queue line ownvec-ivf-fix4-test): (1) the whole harness from the CURRENT sources of every tier (build.sh: TierShims, Resource and Bench changed); (2) compile and run
# harness-test/IvfFix4Test.java against those classes (the int of search(q, k, allow, int) is an nprobe after setNprobe and an ef clamped to k after setEfSearch, stub index, no dataset).
# Never by hand: the queue guard denies javac and java in a session shell. The three IVF queue lines wait for this line's marker and run only when its .done exists.
set -euo pipefail
HERE=$(cd "$(dirname "$0")" && pwd); SRC=$(cd "$HERE/.." && pwd)
JDK=${JDK:-~/build-scratch/exact-scan-micro-20261106/jdk25}
CLASSES=${CLASSES:-~/build-scratch/own-vector-20261107/harness/classes}
TESTOUT=${TESTOUT:-~/build-scratch/own-vector-20261107/harness/test-classes}
JVJ=~/build-scratch/jars-a3a5d12457/arcadedb-lib
CP=$CLASSES:$JVJ/jvector-4.0.2.jar:$JVJ/agrona-1.20.0.jar:$JVJ/slf4j-api-2.0.20.jar:$JVJ/slf4j-jdk14-2.0.20.jar:$JVJ/lz4-java-1.12.1.jar
echo "=== 1/2 harness build from the current sources ($(date -u +%FT%TZ)) ==="
bash "$HERE/build.sh"
mkdir -p "$TESTOUT"
systemd-run --user --scope -p MemoryMax=2G -p MemorySwapMax=0 timeout 300 "$JDK/bin/javac" -nowarn --add-modules jdk.incubator.vector -cp "$CP" -d "$TESTOUT" "$SRC/harness-test/IvfFix4Test.java"
echo "COMPILE ok -> $TESTOUT"
echo "=== 2/2 IvfFix4Test ($(date -u +%FT%TZ)) ==="
systemd-run --user --scope -p MemoryMax=1G -p MemorySwapMax=0 timeout 120 "$JDK/bin/java" --add-modules jdk.incubator.vector --enable-native-access=ALL-UNNAMED -Djvector.enable_native_vectorization=false -Xmx256m \
  -cp "$TESTOUT:$CP" com.humemai.vec.harness.IvfFix4Test
