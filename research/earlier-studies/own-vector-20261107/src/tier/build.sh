#!/usr/bin/env bash
# Compile common + flat main + graph main + tier main and tests into the build-scratch class dir (their sources are compiled together:
# TieredIndex reads two package-private fields of SealedGraph, so they must be the sources of the same revision).
# Self-contained: absolute JDK 25 path, no environment needed. Run by the MEASURE queue line ownvec-tier-test, never by hand.
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
SRC="$(cd "$HERE/.." && pwd)"
JDK="~/build-scratch/exact-scan-micro-20261106/jdk25"
OUT="~/build-scratch/own-vector-20261107/tier/classes"
rm -rf "$OUT"
mkdir -p "$OUT"
FILES=("$SRC"/common/*.java "$SRC"/flat/main/*.java "$SRC"/graph/*.java "$HERE"/main/*.java "$HERE"/test/*.java)
timeout 600 "$JDK/bin/javac" -J-Xmx1g --add-modules jdk.incubator.vector -Xlint:-incubating -d "$OUT" "${FILES[@]}"
echo "compiled ${#FILES[@]} files into $OUT"
