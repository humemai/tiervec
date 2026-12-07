#!/usr/bin/env bash
# test-tier-p99.sh (queue line ownvec-tier-p99-test; README, "Tier p99 under heavy inserts: rules T13 to T16"): (1) the tier sources and the existing tier tests in quick mode (TieredIndex.Stats gained the task log, a seal
# throttle was added); (2) the whole harness from the CURRENT sources of every tier (TierShims and Bench changed); (3) the python classifier: syntax, its selftest on synthetic rows, the suite.sh arm list and the throttle values
# recomputed from the tier-diag reports; (4) the TieredIndex source of the commit BEFORE fix5 (OLD_SHA, git show, renamed TieredIndexV0) compiled with harness-test/TierPolicyTest.java and TierP99Test.java;
# (5) TierPolicyTest again (the default path still equals the old code bit for bit, Bench.mixed without --p99 still works: the regression of this change); (6) TierP99Test with the GC log requested through JAVA_TOOL_OPTIONS and
# OWNVEC_GCLOG, through systemd-run like run.sh does; (7) the classifier on the REAL rows, trace and GC log of that run (tier_p99_report.py --check-real: trace counts, GC log parse, clock calibration with the harness' System.gc() marks).
# Never by hand: the queue guard denies javac and java in a session shell. The run lines wait for this line's marker (.done or .fail) and run only after .done.
set -euo pipefail
HERE=$(cd "$(dirname "$0")" && pwd); SRC=$(cd "$HERE/.." && pwd)
NOTES=$(cd "$SRC/../../../.." && pwd)   # the .notes repo (its own git, no remote)
OLD_SHA=${OLD_SHA:-dc46fe44f}           # the commit that holds TieredIndex.java as it was before fix5
OLD_PATH=bench/repros/own-vector-20261107/src/tier/main/TieredIndex.java
JDK=${JDK:-~/build-scratch/exact-scan-micro-20261106/jdk25}
CLASSES=${CLASSES:-~/build-scratch/own-vector-20261107/harness/classes}
TESTOUT=${TESTOUT:-~/build-scratch/own-vector-20261107/harness/test-classes-p99}
TESTRES=${TESTRES:-~/build-scratch/own-vector-20261107/harness/test-results-p99}
JVJ=~/build-scratch/jars-a3a5d12457/arcadedb-lib
CP=$CLASSES:$JVJ/jvector-4.0.2.jar:$JVJ/agrona-1.20.0.jar:$JVJ/slf4j-api-2.0.20.jar:$JVJ/slf4j-jdk14-2.0.20.jar:$JVJ/lz4-java-1.12.1.jar
echo "=== 1/7 tier build and the existing tier tests, quick ($(date -u +%FT%TZ)) ==="
bash "$SRC/tier/build.sh"
bash "$SRC/tier/test.sh"
echo "=== 2/7 harness build from the current sources ($(date -u +%FT%TZ)) ==="
bash "$HERE/build.sh"
echo "=== 3/7 classifier: selftest, suite.sh arms and throttles ($(date -u +%FT%TZ)) ==="
bash -n "$HERE/suite.sh"
(cd "$HERE" && uv run --no-project python -I tier_p99_report.py --selftest)
for DS in sift128 dbpedia768; do (cd "$HERE" && uv run --no-project python -I tier_p99_report.py --check suite.sh --dataset "$DS"); done
echo "=== 4/7 old TieredIndex as TieredIndexV0 ($OLD_SHA) and compile of both tests ($(date -u +%FT%TZ)) ==="
rm -rf "$TESTOUT"; mkdir -p "$TESTOUT/v0src"
git -C "$NOTES" show "$OLD_SHA:$OLD_PATH" | sed 's/TieredIndex/TieredIndexV0/g' > "$TESTOUT/v0src/TieredIndexV0.java"
test -s "$TESTOUT/v0src/TieredIndexV0.java"
grep -q "final class TieredIndexV0 implements VecIndex" "$TESTOUT/v0src/TieredIndexV0.java"
if grep -q "splitBeam" "$TESTOUT/v0src/TieredIndexV0.java"; then echo "OLD_SHA $OLD_SHA already has splitBeam: not the old code" >&2; exit 1; fi
systemd-run --user --scope -p MemoryMax=2G -p MemorySwapMax=0 timeout 300 "$JDK/bin/javac" -nowarn --add-modules jdk.incubator.vector -cp "$CP" -d "$TESTOUT" "$TESTOUT/v0src/TieredIndexV0.java" "$SRC/harness-test/TierPolicyTest.java" "$SRC/harness-test/TierP99Test.java"
echo "COMPILE ok -> $TESTOUT"
echo "=== 5/7 TierPolicyTest, the regression of the fix6 changes ($(date -u +%FT%TZ)) ==="
systemd-run --user --scope -p MemoryMax=3G -p MemorySwapMax=0 timeout 1200 "$JDK/bin/java" --add-modules jdk.incubator.vector --enable-native-access=ALL-UNNAMED -Djvector.enable_native_vectorization=false -Xmx2g \
  -cp "$TESTOUT:$CP" com.humemai.vec.harness.TierPolicyTest
echo "=== 6/7 TierP99Test with the GC log through JAVA_TOOL_OPTIONS ($(date -u +%FT%TZ)) ==="
rm -rf "$TESTRES"; mkdir -p "$TESTRES"
export OWNVEC_TEST_DIR="$TESTRES" OWNVEC_GCLOG="$TESTRES/gc.log" OWNVEC_TAG=own-vector-20261107-fix6-test
export JAVA_TOOL_OPTIONS="-Xlog:gc*,safepoint:file=$OWNVEC_GCLOG:uptimenanos,tags:filecount=0"
systemd-run --user --scope -p MemoryMax=3G -p MemorySwapMax=0 timeout 1200 "$JDK/bin/java" --add-modules jdk.incubator.vector --enable-native-access=ALL-UNNAMED -Djvector.enable_native_vectorization=false -Xmx2g \
  -cp "$TESTOUT:$CP" com.humemai.vec.harness.TierP99Test
unset JAVA_TOOL_OPTIONS
echo "=== 7/7 classifier on the real rows, trace and GC log ($(date -u +%FT%TZ)) ==="
(cd "$HERE" && uv run --no-project python -I tier_p99_report.py --check-real "$TESTRES/mixed.jsonl" own-vector-20261107-fix6-test)
