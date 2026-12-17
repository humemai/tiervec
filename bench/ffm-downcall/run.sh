#!/usr/bin/env bash
# Laptop smoke of the FFM downcall measurement (issue #649). Usage: run.sh WORKDIR   (expects WORKDIR/lib with libtiervec_c.so and libffmshim.so)
# Env: CORRETTO_HOME, GRAALVM_HOME, SYSTEM_JAVA (optional). Every run is wrapped in a 6 GB scope and nice 10; raw output goes to WORKDIR/raw.
set -euo pipefail
W=${1:?workdir}; HERE=$(cd "$(dirname "$0")" && pwd)
LIB=$W/lib; RAW=$W/raw; mkdir -p "$RAW" "$W/classes" "$W/ni"
wrap() { systemd-run --user --scope -q -p MemoryMax=6G nice -n 10 "$@"; }
"$GRAALVM_HOME/bin/javac" --release 25 -d "$W/classes" "$HERE/java/FfmBench.java"
# native image: the metadata file for the downcall shapes sits on the class path
cp -r "$HERE/java/META-INF" "$W/classes/"
wrap "$GRAALVM_HOME/bin/native-image" -cp "$W/classes" -H:+UnlockExperimentalVMOptions -H:+ForeignAPISupport --enable-native-access=ALL-UNNAMED -O2 \
  '--initialize-at-build-time=FfmBench$Late' -o "$W/ni/ffmbench" FfmBench > "$RAW/native-image-build.log" 2>&1
for i in 1 2 3; do
  [ -s "$RAW/corretto-$i.jsonl" ] || wrap "$CORRETTO_HOME/bin/java" --enable-native-access=ALL-UNNAMED -Xmx512m -Dffm.libdir="$LIB" -cp "$W/classes" FfmBench 1000000 corretto-25-hotspot 300 > "$RAW/corretto-$i.jsonl" 2> "$RAW/corretto-$i.err"
  [ -s "$RAW/native-$i.jsonl" ] || wrap "$W/ni/ffmbench" -Dffm.libdir="$LIB" 1000000 graalvm-ce-25.4.4.1.1-native-image 300 > "$RAW/native-$i.jsonl" 2> "$RAW/native-$i.err"
  [ -s "$RAW/inproc-$i.jsonl" ] || wrap "$W/lib/inproc" 1000000 300 > "$RAW/inproc-$i.jsonl" 2> "$RAW/inproc-$i.err"
done
[ -s "$RAW/ubuntu-openjdk-1.jsonl" ] || wrap "${SYSTEM_JAVA:-java}" --enable-native-access=ALL-UNNAMED -Xmx512m -Dffm.libdir="$LIB" -cp "$W/classes" FfmBench 1000000 ubuntu-openjdk-25-hotspot 300 > "$RAW/ubuntu-openjdk-1.jsonl" 2> "$RAW/ubuntu-openjdk-1.err"
{ date -u; uname -srvm; grep -m1 'model name' /proc/cpuinfo; "$CORRETTO_HOME/bin/java" -version 2>&1; "$GRAALVM_HOME/bin/native-image" --version 2>&1 | head -3; "${SYSTEM_JAVA:-java}" -version 2>&1; } > "$RAW/env.txt"
echo done
