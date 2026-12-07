#!/usr/bin/env bash
# run-filter.sh <FilterBench args...>: one JVM of FilterBench (README, "Filter pushdown rules: T26 to T29"), same launcher as run.sh (JDK 25, Vector API, memory-capped, timeout) with the main class FilterBench.
# A separate file so that run.sh, which queued lines run, is not edited. env: XMX (default 2g), MEMMAX (default 3G), TIMEOUT s (default 900), CLASSES, OWNVEC_RESULTS / OWNVEC_GT / OWNVEC_DATA.
set -euo pipefail
JDK=${JDK:-~/build-scratch/exact-scan-micro-20261106/jdk25}
CLASSES=${CLASSES:-~/build-scratch/own-vector-20261107/harness/classes}
JVJ=~/build-scratch/jars-a3a5d12457/arcadedb-lib
CP=$CLASSES:$JVJ/jvector-4.0.2.jar:$JVJ/agrona-1.20.0.jar:$JVJ/slf4j-api-2.0.20.jar:$JVJ/slf4j-jdk14-2.0.20.jar:$JVJ/lz4-java-1.12.1.jar
MEMMAX=${MEMMAX:-3G}
exec systemd-run --user --scope -p MemoryMax="$MEMMAX" -p MemorySwapMax=0 timeout "${TIMEOUT:-900}" "$JDK/bin/java" --add-modules jdk.incubator.vector --enable-native-access=ALL-UNNAMED \
  -Djvector.enable_native_vectorization="${JVEC_NATIVE:-false}" -Xmx"${XMX:-2g}" -cp "$CP" com.humemai.vec.harness.FilterBench "$@"
