#!/usr/bin/env bash
# build.sh (TIERS="" compiles the harness alone): compile src/common, src/harness and (when present) src/flat and src/graph into $OUT/classes. Always through the memory-capped scope and a timeout.
set -euo pipefail
HERE=$(cd "$(dirname "$0")" && pwd); SRC=$(cd "$HERE/.." && pwd)
JDK=${JDK:-~/build-scratch/exact-scan-micro-20261106/jdk25}
OUT=${OUT:-~/build-scratch/own-vector-20261107/harness}; CLASSES=$OUT/classes
JVJ=~/build-scratch/jars-a3a5d12457/arcadedb-lib
CP=$JVJ/jvector-4.0.2.jar:$JVJ/agrona-1.20.0.jar:$JVJ/slf4j-api-2.0.20.jar:$JVJ/slf4j-jdk14-2.0.20.jar:$JVJ/lz4-java-1.12.1.jar
mkdir -p "$CLASSES"
FILES=$(find "$SRC/common" "$SRC/harness" -name '*.java')
for d in ${TIERS-flat graph ivf tier}; do if [ -d "$SRC/$d" ]; then FILES="$FILES $(find "$SRC/$d" -name '*.java' -not -path '*/test/*')"; fi; done
# shellcheck disable=SC2086
systemd-run --user --scope -p MemoryMax=3G -p MemorySwapMax=0 timeout 900 "$JDK/bin/javac" -nowarn --add-modules jdk.incubator.vector -cp "$CP" -d "$CLASSES" $FILES
echo "COMPILE ok -> $CLASSES"
