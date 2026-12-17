#!/usr/bin/env bash
# Laptop smoke of the FFM downcall measurement (issue #649). Usage: run.sh WORKDIR   (expects WORKDIR/lib with libtiervec_c.so, libffmshim.so and the inproc executable; see README)
# Env: CORRETTO_HOME, GRAALVM_HOME, SYSTEM_JAVA (optional). Every run is wrapped in a 6 GB scope and nice 10; raw output goes to WORKDIR/raw.
set -euo pipefail
mkdir -p "${1:?workdir}"; W=$(cd "$1" && pwd); HERE=$(cd "$(dirname "$0")" && pwd)
LIB=$W/lib; RAW=$W/raw; mkdir -p "$RAW" "$W/classes" "$W/ni"
# run one repetition into a temp file; the final .jsonl exists only after a successful exit
rep() { local n=$1; shift; [ -s "$RAW/$n.jsonl" ] || { wrap "$@" > "$RAW/$n.jsonl.tmp" 2> "$RAW/$n.err" && mv "$RAW/$n.jsonl.tmp" "$RAW/$n.jsonl"; }; }
wrap() { systemd-run --user --scope -q -p MemoryMax=6G nice -n 10 "$@"; }
# toolchain record first: a reused WORKDIR must come from the same toolchain, or the kept results would be mislabelled
{ uname -srvm; grep -m1 'model name' /proc/cpuinfo; "$CORRETTO_HOME/bin/java" -version 2>&1; "$GRAALVM_HOME/bin/native-image" --version 2>&1 | head -3; "${SYSTEM_JAVA:-java}" -version 2>&1; } > "$RAW/env.new"
if [ -f "$RAW/env.txt" ]; then
  tail -n +2 "$RAW/env.txt" | cmp -s - "$RAW/env.new" || { echo "toolchain differs from the one in $RAW/env.txt; use a new WORKDIR" >&2; exit 1; }
else
  { date -u; cat "$RAW/env.new"; } > "$RAW/env.txt"
fi
rm -f "$RAW/env.new"
# harness inputs: the Java source, the reachability metadata and the staged Rust artifacts; retained repetitions measured with other inputs are discarded
( cd "$HERE/java" && sha256sum FfmBench.java && find META-INF -type f | LC_ALL=C sort | xargs sha256sum; cd "$LIB" && find . -type f | LC_ALL=C sort | xargs sha256sum ) > "$RAW/inputs.new"
if [ -f "$RAW/inputs.txt" ] && ! cmp -s "$RAW/inputs.txt" "$RAW/inputs.new"; then
  echo "harness inputs differ from $RAW/inputs.txt; discarding retained repetitions" >&2
  rm -f "$RAW"/*.jsonl "$RAW"/*.jsonl.tmp "$RAW"/*.err
fi
mv "$RAW/inputs.new" "$RAW/inputs.txt"
"$GRAALVM_HOME/bin/javac" --release 25 -d "$W/classes" "$HERE/java/FfmBench.java"
# native image: the metadata file for the downcall shapes sits on the class path
cp -r "$HERE/java/META-INF" "$W/classes/"
wrap "$GRAALVM_HOME/bin/native-image" -cp "$W/classes" -H:+UnlockExperimentalVMOptions -H:+ForeignAPISupport --enable-native-access=ALL-UNNAMED -O2 \
  '--initialize-at-build-time=FfmBench$Late' -o "$W/ni/ffmbench" FfmBench > "$RAW/native-image-build.log" 2>&1
for i in 1 2 3; do
  rep corretto-$i "$CORRETTO_HOME/bin/java" --enable-native-access=ALL-UNNAMED -Xmx512m -Dffm.libdir="$LIB" -cp "$W/classes" FfmBench 1000000 corretto-25-hotspot 300
  rep native-$i "$W/ni/ffmbench" -Dffm.libdir="$LIB" 1000000 graalvm-ce-25.4.4.1.1-native-image 300
  rep inproc-$i "$W/lib/inproc" 1000000 300
done
rep ubuntu-openjdk-1 "${SYSTEM_JAVA:-java}" --enable-native-access=ALL-UNNAMED -Xmx512m -Dffm.libdir="$LIB" -cp "$W/classes" FfmBench 1000000 ubuntu-openjdk-25-hotspot 300
echo done
