#!/usr/bin/env bash
# test-tier-p99-warm.sh (queue line ownvec-tier-p99-warm-test; README, "Tier p99 warm-up control: rule T21"): (1) the whole harness from the CURRENT sources (Bench.mixed gained --warmTurns; every tier is rebuilt);
# (2) the python side: suite.sh syntax, the classifier selftest and the arm and throttle check of tier-p99 (unchanged files, the regression of this change), then the warm report's selftest (14 checks) and its suite.sh check
# (the group tier-p99-warm with its four arms, --warmTurns, the fix6w tag; the group tier-p99 intact); (3) compile of the old TierP99Test and the new TierP99WarmTest against the harness classes; (4) TierP99Test again
# with the GC log requested through JAVA_TOOL_OPTIONS, through systemd-run like run.sh does (the regression: Bench.mixed --p99 without --warmTurns is the fix6 behaviour); (5) TierP99WarmTest: Bench.mixed --p99 1
# --warmTurns 5 end to end on sift128 n=3000, the same run without it, the refusals.
# Never by hand: the queue guard denies javac and java in a session shell. The run lines wait for this line's marker (.done or .fail) and run only after .done.
set -euo pipefail
HERE=$(cd "$(dirname "$0")" && pwd); SRC=$(cd "$HERE/.." && pwd)
JDK=${JDK:-~/build-scratch/exact-scan-micro-20261106/jdk25}
CLASSES=${CLASSES:-~/build-scratch/own-vector-20261107/harness/classes}
TESTOUT=${TESTOUT:-~/build-scratch/own-vector-20261107/harness/test-classes-p99warm}
TESTRES=${TESTRES:-~/build-scratch/own-vector-20261107/harness/test-results-p99warm}
JVJ=~/build-scratch/jars-a3a5d12457/arcadedb-lib
CP=$CLASSES:$JVJ/jvector-4.0.2.jar:$JVJ/agrona-1.20.0.jar:$JVJ/slf4j-api-2.0.20.jar:$JVJ/slf4j-jdk14-2.0.20.jar:$JVJ/lz4-java-1.12.1.jar
echo "=== 1/5 harness build from the current sources ($(date -u +%FT%TZ)) ==="
bash "$HERE/build.sh"
echo "=== 2/5 python: suite.sh syntax, tier_p99_report selftest and check, tier_p99_warm_report selftest and check ($(date -u +%FT%TZ)) ==="
bash -n "$HERE/suite.sh"
(cd "$HERE" && uv run --no-project python -I tier_p99_report.py --selftest)
for DS in sift128 dbpedia768; do (cd "$HERE" && uv run --no-project python -I tier_p99_report.py --check suite.sh --dataset "$DS"); done
(cd "$HERE" && uv run --no-project python -I tier_p99_warm_report.py --selftest)
for DS in sift128 dbpedia768; do (cd "$HERE" && uv run --no-project python -I tier_p99_warm_report.py --check suite.sh --dataset "$DS"); done
echo "=== 3/5 compile TierP99Test and TierP99WarmTest ($(date -u +%FT%TZ)) ==="
rm -rf "$TESTOUT"; mkdir -p "$TESTOUT"
systemd-run --user --scope -p MemoryMax=2G -p MemorySwapMax=0 timeout 300 "$JDK/bin/javac" -nowarn --add-modules jdk.incubator.vector -cp "$CP" -d "$TESTOUT" "$SRC/harness-test/TierP99Test.java" "$SRC/harness-test/TierP99WarmTest.java"
echo "COMPILE ok -> $TESTOUT"
echo "=== 4/5 TierP99Test with the GC log through JAVA_TOOL_OPTIONS, the regression of the default path ($(date -u +%FT%TZ)) ==="
rm -rf "$TESTRES"; mkdir -p "$TESTRES/p99" "$TESTRES/warm"
(
  export OWNVEC_TEST_DIR="$TESTRES/p99" OWNVEC_GCLOG="$TESTRES/p99/gc.log" OWNVEC_TAG=own-vector-20261107-fix6-test
  export JAVA_TOOL_OPTIONS="-Xlog:gc*,safepoint:file=$OWNVEC_GCLOG:uptimenanos,tags:filecount=0"
  systemd-run --user --scope -p MemoryMax=3G -p MemorySwapMax=0 timeout 1200 "$JDK/bin/java" --add-modules jdk.incubator.vector --enable-native-access=ALL-UNNAMED -Djvector.enable_native_vectorization=false -Xmx2g \
    -cp "$TESTOUT:$CP" com.humemai.vec.harness.TierP99Test
)
echo "=== 5/5 TierP99WarmTest ($(date -u +%FT%TZ)) ==="
(
  export OWNVEC_TEST_DIR="$TESTRES/warm" OWNVEC_TAG=own-vector-20261107-fix6w-test
  systemd-run --user --scope -p MemoryMax=3G -p MemorySwapMax=0 timeout 1200 "$JDK/bin/java" --add-modules jdk.incubator.vector --enable-native-access=ALL-UNNAMED -Djvector.enable_native_vectorization=false -Xmx2g \
    -cp "$TESTOUT:$CP" com.humemai.vec.harness.TierP99WarmTest
)
echo "TEST DONE ($(date -u +%FT%TZ))"
