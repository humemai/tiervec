#!/usr/bin/env bash
# test-filter.sh (queue line ownvec-filter-test): (1) the whole harness from the CURRENT sources of every tier (FilterBench is new; Bench, TierShims and the tier sources are not edited by this change);
# (2) compile of harness-test/FilterTest.java against those classes; (3) FilterTest (see its header: the allow-set generators, the ground truth over the allowed set, the contract of all four index kinds on
# synthetic data, the exact-scan path signal in both directions at n = 20000, FilterBench.run end to end on sift128 n=3000); (4) the report script: filter_report.py --selftest and --check suite.sh.
# Never by hand: the queue guard denies javac and java in a session shell. The two filter run lines wait for this line's marker (.done or .fail) and run only after .done.
set -euo pipefail
HERE=$(cd "$(dirname "$0")" && pwd); SRC=$(cd "$HERE/.." && pwd)
JDK=${JDK:-~/build-scratch/exact-scan-micro-20261106/jdk25}
CLASSES=${CLASSES:-~/build-scratch/own-vector-20261107/harness/classes}
TESTOUT=${TESTOUT:-~/build-scratch/own-vector-20261107/harness/test-classes-filter}
JVJ=~/build-scratch/jars-a3a5d12457/arcadedb-lib
CP=$CLASSES:$JVJ/jvector-4.0.2.jar:$JVJ/agrona-1.20.0.jar:$JVJ/slf4j-api-2.0.20.jar:$JVJ/slf4j-jdk14-2.0.20.jar:$JVJ/lz4-java-1.12.1.jar
echo "=== 1/4 harness build from the current sources ($(date -u +%FT%TZ)) ==="
bash "$HERE/build.sh"
echo "=== 2/4 compile FilterTest ($(date -u +%FT%TZ)) ==="
rm -rf "$TESTOUT"; mkdir -p "$TESTOUT"
systemd-run --user --scope -p MemoryMax=2G -p MemorySwapMax=0 timeout 300 "$JDK/bin/javac" -nowarn --add-modules jdk.incubator.vector -cp "$CP" -d "$TESTOUT" "$SRC/harness-test/FilterTest.java"
echo "COMPILE ok -> $TESTOUT"
echo "=== 3/4 FilterTest ($(date -u +%FT%TZ)) ==="
systemd-run --user --scope -p MemoryMax=3G -p MemorySwapMax=0 timeout 1800 "$JDK/bin/java" --add-modules jdk.incubator.vector --enable-native-access=ALL-UNNAMED -Djvector.enable_native_vectorization=false -Xmx2g \
  -cp "$TESTOUT:$CP" com.humemai.vec.harness.FilterTest
echo "=== 4/4 filter_report.py selftest and the check of suite.sh ($(date -u +%FT%TZ)) ==="
(cd "$HERE" && uv run --no-project python -I filter_report.py --selftest && uv run --no-project python -I filter_report.py --check "$HERE/suite.sh")
echo "ALL OK ($(date -u +%FT%TZ))"
