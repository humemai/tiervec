#!/usr/bin/env bash
# run.sh <Bench args...>: one JVM of the harness (JDK 25, Vector API), memory-capped, with a timeout (TIMEOUT s, default 900).
# env: XMX (default 2g), MEMMAX (default 3G), CLASSES, OWNVEC_RESULTS / OWNVEC_GT / OWNVEC_DATA (see Bench, GroundTruth, Datasets). The queue lines add cpu pinning and larger limits.
set -euo pipefail
if [ "${1:-}" = smoke ]; then exec bash "$(dirname "$0")/smoke.sh"; fi   # run.sh smoke: the whole harness self-test (queue line ownvec-harness-test)
JDK=${JDK:-~/build-scratch/exact-scan-micro-20261106/jdk25}
CLASSES=${CLASSES:-~/build-scratch/own-vector-20261107/harness/classes}
JVJ=~/build-scratch/jars-a3a5d12457/arcadedb-lib
CP=$CLASSES:$JVJ/jvector-4.0.2.jar:$JVJ/agrona-1.20.0.jar:$JVJ/slf4j-api-2.0.20.jar:$JVJ/slf4j-jdk14-2.0.20.jar:$JVJ/lz4-java-1.12.1.jar
MEMMAX=${MEMMAX:-3G}
exec systemd-run --user --scope -p MemoryMax="$MEMMAX" -p MemorySwapMax=0 timeout "${TIMEOUT:-900}" "$JDK/bin/java" --add-modules jdk.incubator.vector --enable-native-access=ALL-UNNAMED \
  -Djvector.enable_native_vectorization="${JVEC_NATIVE:-false}" -Xmx"${XMX:-2g}" -cp "$CP" com.humemai.vec.harness.Bench "$@"
