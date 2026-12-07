#!/usr/bin/env bash
# test-tier-policy.sh (queue line ownvec-tier-policy-test): (1) the tier sources and the existing tier tests in quick mode (TieredIndex.Config gained splitBeam, Stats gained five fields);
# (2) the whole harness from the CURRENT sources of every tier (TierShims and Bench changed); (3) the TieredIndex source of the commit BEFORE fix5 (OLD_SHA, extracted with git show and
# renamed TieredIndexV0, so the old behaviour is the old code, not a description of it), compiled with harness-test/TierPolicyTest.java against those classes; (4) TierPolicyTest (see its
# header: knobs, default path bit for bit against the old code, cap 2 against cap 8, splitBeam, tail kernel, loop columns, Bench.mixed on sift128 n=3000). Never by hand: the queue guard denies
# javac and java in a session shell. The two tier-policy run lines wait for this line's marker (.done or .fail) and run only after .done.
set -euo pipefail
HERE=$(cd "$(dirname "$0")" && pwd); SRC=$(cd "$HERE/.." && pwd)
NOTES=$(cd "$SRC/../../../.." && pwd)   # the .notes repo (its own git, no remote)
OLD_SHA=${OLD_SHA:-dc46fe44f}           # the commit that holds TieredIndex.java as it was before fix5 (2026-11-07, "tier latency diagnosis")
OLD_PATH=bench/repros/own-vector-20261107/src/tier/main/TieredIndex.java
JDK=${JDK:-~/build-scratch/exact-scan-micro-20261106/jdk25}
CLASSES=${CLASSES:-~/build-scratch/own-vector-20261107/harness/classes}
TESTOUT=${TESTOUT:-~/build-scratch/own-vector-20261107/harness/test-classes-policy}
JVJ=~/build-scratch/jars-a3a5d12457/arcadedb-lib
CP=$CLASSES:$JVJ/jvector-4.0.2.jar:$JVJ/agrona-1.20.0.jar:$JVJ/slf4j-api-2.0.20.jar:$JVJ/slf4j-jdk14-2.0.20.jar:$JVJ/lz4-java-1.12.1.jar
echo "=== 1/4 tier build and the existing tier tests, quick ($(date -u +%FT%TZ)) ==="
bash "$SRC/tier/build.sh"
bash "$SRC/tier/test.sh"
echo "=== 2/4 harness build from the current sources ($(date -u +%FT%TZ)) ==="
bash "$HERE/build.sh"
echo "=== 3/4 old TieredIndex as TieredIndexV0 ($OLD_SHA) and compile ($(date -u +%FT%TZ)) ==="
rm -rf "$TESTOUT"; mkdir -p "$TESTOUT/v0src"
git -C "$NOTES" show "$OLD_SHA:$OLD_PATH" | sed 's/TieredIndex/TieredIndexV0/g' > "$TESTOUT/v0src/TieredIndexV0.java"
test -s "$TESTOUT/v0src/TieredIndexV0.java"
grep -q "final class TieredIndexV0 implements VecIndex" "$TESTOUT/v0src/TieredIndexV0.java"
if grep -q "splitBeam" "$TESTOUT/v0src/TieredIndexV0.java"; then echo "OLD_SHA $OLD_SHA already has splitBeam: not the old code" >&2; exit 1; fi
systemd-run --user --scope -p MemoryMax=2G -p MemorySwapMax=0 timeout 300 "$JDK/bin/javac" -nowarn --add-modules jdk.incubator.vector -cp "$CP" -d "$TESTOUT" "$TESTOUT/v0src/TieredIndexV0.java" "$SRC/harness-test/TierPolicyTest.java"
echo "COMPILE ok -> $TESTOUT"
echo "=== 4/4 TierPolicyTest ($(date -u +%FT%TZ)) ==="
systemd-run --user --scope -p MemoryMax=3G -p MemorySwapMax=0 timeout 1200 "$JDK/bin/java" --add-modules jdk.incubator.vector --enable-native-access=ALL-UNNAMED -Djvector.enable_native_vectorization=false -Xmx2g \
  -cp "$TESTOUT:$CP" com.humemai.vec.harness.TierPolicyTest
