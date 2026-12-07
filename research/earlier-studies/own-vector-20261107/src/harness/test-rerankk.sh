#!/usr/bin/env bash
# test-rerankk.sh (queue line ownvec-rerankk-test): compile the whole harness from the CURRENT sources of every tier (build.sh), then compile and run harness-test/RerankKTest.java
# against those classes (jvector BQ rerankK decoupling, see its header). Never by hand: the queue guard denies javac and java in a session shell.
set -euo pipefail
HERE=$(cd "$(dirname "$0")" && pwd); SRC=$(cd "$HERE/.." && pwd)
JDK=${JDK:-~/build-scratch/exact-scan-micro-20261106/jdk25}
CLASSES=${CLASSES:-~/build-scratch/own-vector-20261107/harness/classes}
TESTOUT=${TESTOUT:-~/build-scratch/own-vector-20261107/harness/test-classes}
JVJ=~/build-scratch/jars-a3a5d12457/arcadedb-lib
CP=$CLASSES:$JVJ/jvector-4.0.2.jar:$JVJ/agrona-1.20.0.jar:$JVJ/slf4j-api-2.0.20.jar:$JVJ/slf4j-jdk14-2.0.20.jar:$JVJ/lz4-java-1.12.1.jar
bash "$HERE/build.sh"
mkdir -p "$TESTOUT"
systemd-run --user --scope -p MemoryMax=2G -p MemorySwapMax=0 timeout 300 "$JDK/bin/javac" -nowarn --add-modules jdk.incubator.vector -cp "$CP" -d "$TESTOUT" "$SRC/harness-test/RerankKTest.java"
echo "COMPILE ok -> $TESTOUT"
systemd-run --user --scope -p MemoryMax=2G -p MemorySwapMax=0 timeout 600 "$JDK/bin/java" --add-modules jdk.incubator.vector --enable-native-access=ALL-UNNAMED -Djvector.enable_native_vectorization=false -Xmx1g \
  -cp "$TESTOUT:$CP" com.humemai.vec.harness.RerankKTest
