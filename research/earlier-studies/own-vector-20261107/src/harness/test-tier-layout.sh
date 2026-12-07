#!/usr/bin/env bash
# test-tier-layout.sh (queue line ownvec-tier-layout-test): (1) the tier sources and the existing tier tests in quick mode (TieredIndex.Config gained mergeTriggerRatio, Stats gained bigMerges and bigMergedVectors,
# pickMerge and doMerge changed); (2) the whole harness from the CURRENT sources of every tier (TierShims and Bench changed: --insertRate, --settleMs, --loopStatsAfterSettle, loop_bigMerges); (3) the regression
# of the earlier changes: TierPolicyTest against the TieredIndex of the commit before fix5 (as test-tier-p99.sh does); (4) the TieredIndex source of the commit BEFORE this change (OLD_SHA, extracted with git show and
# renamed TieredIndexV0, so the old behaviour is the old code, not a description of it) compiled with harness-test/TierLayoutTest.java against the current classes; (5) TierLayoutTest (see its header: knob, default
# path bit for bit, the trigger at hand-computed sizes, layouts, the layout builder, Bench.mixed paced, the interplay with maxSegments and mergeFan); (6) the report script: its selftest on synthetic rows and its
# check of the arm strings of suite.sh. Never by hand: the queue guard denies javac and java in a session shell. The two tier-layout run lines wait for this line's marker (.done or .fail) and run only after .done.
set -euo pipefail
HERE=$(cd "$(dirname "$0")" && pwd); SRC=$(cd "$HERE/.." && pwd)
NOTES=$(cd "$SRC/../../../.." && pwd)   # the .notes repo (its own git, no remote)
POLICY_SHA=${POLICY_SHA:-dc46fe44f}     # TieredIndex.java before fix5 (what TierPolicyTest compares against)
OLD_SHA=${OLD_SHA:-90256dde5}           # the commit with TieredIndex.java as it was before fix7 (2026-11-07, fix6: tier p99 instrumentation)
OLD_PATH=bench/repros/own-vector-20261107/src/tier/main/TieredIndex.java
JDK=${JDK:-~/build-scratch/exact-scan-micro-20261106/jdk25}
CLASSES=${CLASSES:-~/build-scratch/own-vector-20261107/harness/classes}
JVJ=~/build-scratch/jars-a3a5d12457/arcadedb-lib
CP=$CLASSES:$JVJ/jvector-4.0.2.jar:$JVJ/agrona-1.20.0.jar:$JVJ/slf4j-api-2.0.20.jar:$JVJ/slf4j-jdk14-2.0.20.jar:$JVJ/lz4-java-1.12.1.jar
echo "=== 1/6 tier build and the existing tier tests, quick ($(date -u +%FT%TZ)) ==="
bash "$SRC/tier/build.sh"
bash "$SRC/tier/test.sh"
echo "=== 2/6 harness build from the current sources ($(date -u +%FT%TZ)) ==="
bash "$HERE/build.sh"
v0() { # v0 SHA OUTDIR: the TieredIndex of SHA as TieredIndexV0 under OUTDIR/v0src, refusing a source that is not the expected old code
  local sha=$1 out=$2
  rm -rf "$out"; mkdir -p "$out/v0src"
  git -C "$NOTES" show "$sha:$OLD_PATH" | sed 's/TieredIndex/TieredIndexV0/g' > "$out/v0src/TieredIndexV0.java"
  test -s "$out/v0src/TieredIndexV0.java"
  grep -q "final class TieredIndexV0 implements VecIndex" "$out/v0src/TieredIndexV0.java"
}
echo "=== 3/6 regression: TierPolicyTest against the TieredIndex of $POLICY_SHA ($(date -u +%FT%TZ)) ==="
TP=~/build-scratch/own-vector-20261107/harness/test-classes-layout-policy
v0 "$POLICY_SHA" "$TP"
if grep -q "splitBeam" "$TP/v0src/TieredIndexV0.java"; then echo "POLICY_SHA $POLICY_SHA already has splitBeam: not the pre-fix5 code" >&2; exit 1; fi
systemd-run --user --scope -p MemoryMax=2G -p MemorySwapMax=0 timeout 300 "$JDK/bin/javac" -nowarn --add-modules jdk.incubator.vector -cp "$CP" -d "$TP" "$TP/v0src/TieredIndexV0.java" "$SRC/harness-test/TierPolicyTest.java"
systemd-run --user --scope -p MemoryMax=3G -p MemorySwapMax=0 timeout 1200 "$JDK/bin/java" --add-modules jdk.incubator.vector --enable-native-access=ALL-UNNAMED -Djvector.enable_native_vectorization=false -Xmx2g \
  -cp "$TP:$CP" com.humemai.vec.harness.TierPolicyTest
echo "=== 4/6 TieredIndex of $OLD_SHA as TieredIndexV0 and compile TierLayoutTest ($(date -u +%FT%TZ)) ==="
TL=~/build-scratch/own-vector-20261107/harness/test-classes-layout
v0 "$OLD_SHA" "$TL"
if grep -q "mergeTriggerRatio" "$TL/v0src/TieredIndexV0.java"; then echo "OLD_SHA $OLD_SHA already has mergeTriggerRatio: not the old code" >&2; exit 1; fi
grep -q "splitBeam" "$TL/v0src/TieredIndexV0.java"
systemd-run --user --scope -p MemoryMax=2G -p MemorySwapMax=0 timeout 300 "$JDK/bin/javac" -nowarn --add-modules jdk.incubator.vector -cp "$CP" -d "$TL" "$TL/v0src/TieredIndexV0.java" "$SRC/harness-test/TierLayoutTest.java"
echo "COMPILE ok -> $TL"
echo "=== 5/6 TierLayoutTest ($(date -u +%FT%TZ)) ==="
systemd-run --user --scope -p MemoryMax=3G -p MemorySwapMax=0 timeout 1800 "$JDK/bin/java" --add-modules jdk.incubator.vector --enable-native-access=ALL-UNNAMED -Djvector.enable_native_vectorization=false -Xmx2g \
  -cp "$TL:$CP" com.humemai.vec.harness.TierLayoutTest
echo "=== 6/6 tier_layout_report.py selftest and the check of suite.sh ($(date -u +%FT%TZ)) ==="
(cd "$HERE" && uv run --no-project python -I tier_layout_report.py --selftest && uv run --no-project python -I tier_layout_report.py --check "$HERE/suite.sh")
echo "ALL OK ($(date -u +%FT%TZ))"
