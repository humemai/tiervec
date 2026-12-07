#!/usr/bin/env bash
# test-tier-diag.sh (queue line ownvec-tier-diag-test): (1) the tier sources and the existing tier tests in quick mode, because TieredIndex.Stats gained the segmentSizes component and the
# tier is the code under diagnosis; (2) the whole harness from the CURRENT sources of every tier (build.sh: TierShims and Bench changed); (3) compile and run harness-test/TierDiagTest.java
# against those classes (statistics accessor, mergeNow equality of the top-10 sets, the sealEvery, noFinalSeal and mergeAll knobs, the tier_* row columns; see its header). Synthetic data only.
# Never by hand: the queue guard denies javac and java in a session shell. The three diagnostic queue lines wait for this line's .done marker.
set -euo pipefail
HERE=$(cd "$(dirname "$0")" && pwd); SRC=$(cd "$HERE/.." && pwd)
JDK=${JDK:-~/build-scratch/exact-scan-micro-20261106/jdk25}
CLASSES=${CLASSES:-~/build-scratch/own-vector-20261107/harness/classes}
TESTOUT=${TESTOUT:-~/build-scratch/own-vector-20261107/harness/test-classes}
JVJ=~/build-scratch/jars-a3a5d12457/arcadedb-lib
CP=$CLASSES:$JVJ/jvector-4.0.2.jar:$JVJ/agrona-1.20.0.jar:$JVJ/slf4j-api-2.0.20.jar:$JVJ/slf4j-jdk14-2.0.20.jar:$JVJ/lz4-java-1.12.1.jar
echo "=== 1/3 tier build and the existing tier tests, quick ($(date -u +%FT%TZ)) ==="
bash "$SRC/tier/build.sh"
bash "$SRC/tier/test.sh"
echo "=== 2/3 harness build from the current sources ($(date -u +%FT%TZ)) ==="
bash "$HERE/build.sh"
mkdir -p "$TESTOUT"
systemd-run --user --scope -p MemoryMax=2G -p MemorySwapMax=0 timeout 300 "$JDK/bin/javac" -nowarn --add-modules jdk.incubator.vector -cp "$CP" -d "$TESTOUT" "$SRC/harness-test/TierDiagTest.java"
echo "COMPILE ok -> $TESTOUT"
echo "=== 3/3 TierDiagTest ($(date -u +%FT%TZ)) ==="
systemd-run --user --scope -p MemoryMax=3G -p MemorySwapMax=0 timeout 900 "$JDK/bin/java" --add-modules jdk.incubator.vector --enable-native-access=ALL-UNNAMED -Djvector.enable_native_vectorization=false -Xmx2g \
  -cp "$TESTOUT:$CP" com.humemai.vec.harness.TierDiagTest
