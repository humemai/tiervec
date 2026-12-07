#!/usr/bin/env bash
# Compile the graph tier and its tests (with src/common) with JDK 25 (must succeed) and, as a compatibility check, with JDK 21
# when it exists (a failure there is reported but does not fail the script). Self-contained: absolute JDK paths, a timeout.
set -uo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
JDK25=~/build-scratch/exact-scan-micro-20261106/jdk25
JDK21=~/build-scratch/exact-scan-micro-20261106/jdk21
BASE=~/build-scratch/own-vector-20261107/graph
compile() { # compile <jdk> <outdir>
  local jdk="$1" out="$2"
  rm -rf "$out"; mkdir -p "$out"
  timeout 600 "$jdk/bin/javac" --add-modules jdk.incubator.vector -d "$out" \
    "$HERE"/../common/*.java "$HERE"/*.java "$HERE"/test/*.java || return 1
  local c
  for c in Kern Heap GraphIndex SealedGraph T GraphTest GraphConcurrencyTest GraphLatencyTest VecIndex Hit Metric; do
    [ -f "$out/com/humemai/vec/$c.class" ] || { echo "MISSING class $c in $out"; return 1; }
  done
  echo "built $out with $("$jdk/bin/javac" -version 2>&1)"
}
compile "$JDK25" "$BASE/classes" || { echo "JDK 25 BUILD FAILED"; exit 1; }
if [ -x "$JDK21/bin/javac" ]; then
  compile "$JDK21" "$BASE/classes-jdk21" || { echo "JDK 21 compile failed (non-fatal)"; rm -rf "$BASE/classes-jdk21"; }
fi
exit 0
