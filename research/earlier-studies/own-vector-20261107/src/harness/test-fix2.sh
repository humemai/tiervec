#!/usr/bin/env bash
# test-fix2.sh (queue line ownvec-fix2-test): compile the whole harness from the CURRENT sources of every tier (build.sh), then compile and run harness-test/Fix2Test.java against those
# classes (Resource: RSS reader, flat serialize and reload, Bench columns end to end, the 1M dataset names; see its header). The test works under its own folder, which this script clears
# first: OWNVEC_GT, OWNVEC_RESULTS and OWNVEC_SCRATCH point into it, so nothing of the real results or ground truth is touched. Never by hand: the queue guard denies javac and java in a session shell.
set -euo pipefail
HERE=$(cd "$(dirname "$0")" && pwd); SRC=$(cd "$HERE/.." && pwd)
JDK=${JDK:-~/build-scratch/exact-scan-micro-20261106/jdk25}
CLASSES=${CLASSES:-~/build-scratch/own-vector-20261107/harness/classes}
TESTOUT=${TESTOUT:-~/build-scratch/own-vector-20261107/harness/test-classes}
JVJ=~/build-scratch/jars-a3a5d12457/arcadedb-lib
CP=$CLASSES:$JVJ/jvector-4.0.2.jar:$JVJ/agrona-1.20.0.jar:$JVJ/slf4j-api-2.0.20.jar:$JVJ/slf4j-jdk14-2.0.20.jar:$JVJ/lz4-java-1.12.1.jar
W=${FIX2_WORK:-~/build-scratch/own-vector-20261107/fix2-test}
case "$W" in */own-vector-20261107/fix2-test) ;; *) echo "test-fix2.sh: refusing to clear $W (must end in /own-vector-20261107/fix2-test)" >&2; exit 2;; esac
bash "$HERE/build.sh"
mkdir -p "$TESTOUT"
systemd-run --user --scope -p MemoryMax=2G -p MemorySwapMax=0 timeout 300 "$JDK/bin/javac" -nowarn --add-modules jdk.incubator.vector -cp "$CP" -d "$TESTOUT" "$SRC/harness-test/Fix2Test.java"
echo "COMPILE ok -> $TESTOUT"
rm -rf "$W" && mkdir -p "$W/gt" "$W/results" "$W/scratch"
export OWNVEC_GT="$W/gt" OWNVEC_RESULTS="$W/results" OWNVEC_SCRATCH="$W/scratch" OWNVEC_TAG=own-vector-20261107-fix2-test
systemd-run --user --scope -p MemoryMax=3G -p MemorySwapMax=0 timeout 900 "$JDK/bin/java" --add-modules jdk.incubator.vector --enable-native-access=ALL-UNNAMED -Djvector.enable_native_vectorization=false -Xmx2g \
  -cp "$TESTOUT:$CP" com.humemai.vec.harness.Fix2Test "$W"
