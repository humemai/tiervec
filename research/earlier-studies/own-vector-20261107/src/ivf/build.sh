#!/usr/bin/env bash
# Compile common + flat/main (kernels, TopK, LongIntMap) + ivf (main and tests) into the build-scratch class dir. Usage: build.sh [jdk25|jdk21]
# Self-contained: absolute JDK path, no environment needed. Run by the MEASURE queue line ownvec-ivf-test, never by hand from a session shell.
# With no argument it builds with JDK 25 (the build that counts) and then, as an extra step that cannot fail the build, compiles the
# same sources with JDK 21 into a separate dir and prints "JDK21 compile check: OK" or "FAILED" plus the compiler output.
# The flat tests are NOT compiled (the ivf tests have their own helper IvfT).
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
SRC="$(cd "$HERE/.." && pwd)"
BASE="~/build-scratch/own-vector-20261107/ivf"

compile() { # compile <jdkname> <outdir>
  local jdk="~/build-scratch/exact-scan-micro-20261106/$1" out="$2"
  rm -rf "$out"
  mkdir -p "$out"
  local files=("$SRC"/common/*.java "$SRC"/flat/main/*.java "$HERE"/main/*.java "$HERE"/test/*.java)
  timeout 600 "$jdk/bin/javac" -J-Xmx1g --add-modules jdk.incubator.vector -Xlint:-incubating -d "$out" "${files[@]}"
  echo "compiled ${#files[@]} files with $1 into $out"
}

if [ $# -ge 1 ]; then
  case "$1" in
    jdk25) compile jdk25 "$BASE/classes" ;;
    *) compile "$1" "$BASE/classes-$1" ;;
  esac
  exit 0
fi

compile jdk25 "$BASE/classes"
set +e
if compile jdk21 "$BASE/classes-jdk21" 2>&1; then
  echo "JDK21 compile check: OK"
else
  echo "JDK21 compile check: FAILED (does not fail the main build)"
fi
exit 0
