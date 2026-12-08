#!/usr/bin/env bash
# The graph rows that the tier builds per row written, for a slow writer, on the library's own clock (issue #297; docs/BENCHMARKS.md,
# "Graph rows built by the seal by age"). Counts only. About 20 seconds. Run by hand: .github/scripts/age-seal-work.sh
# Output goes to target/age-seal (or $OUT). The JDK is the one on the PATH.
set -euo pipefail
cd "$(dirname "$0")/../.."
out=${OUT:-target/age-seal}
bars=results/297/bars.properties
vm=(--add-modules jdk.incubator.vector)
prog=ai.humem.tiervec.AgeSealCheck
rm -rf "$out"
mkdir -p "$out/classes"
{ find java/src/main/java -name '*.java'; find java/src/bench/java -name '*.java'; } > "$out/sources.txt"
javac -nowarn -d "$out/classes" "${vm[@]}" @"$out/sources.txt" 2>&1 | grep -v -E 'incubating|ExtendedOpenOption|^ *\^|^1 warning|^2 warnings|FileChannel.open' || true
run() { java "${vm[@]}" -cp "$out/classes" $prog work "$@"; }
start=$(date +%s)
code=0
run "$bars" | tee "$out/work.txt" || code=${PIPESTATUS[0]}
echo "exit code $code, $(( $(date +%s) - start )) s"
test "$code" -eq 0
test "$(grep -c '^AGE-WORK arm=' "$out/work.txt")" -eq 2
# the controls: each bar that the job enforces fails when it is not met. The target bar is tried at 0.1, which no tier meets, and enforced.
sed 's/^regression.maxRatio=.*/regression.maxRatio=0.1/' "$bars" > "$out/control-regression.properties"
sed -e 's/^target.maxRatio=.*/target.maxRatio=0.1/' -e 's/^target.enforced=.*/target.enforced=true/' "$bars" > "$out/control-target.properties"
sed 's/^age.minSeals=.*/age.minSeals=100000/' "$bars" > "$out/control-sealed.properties"
for c in regression target sealed; do
  code=0
  run "$out/control-$c.properties" > "$out/control-$c.txt" || code=$?
  echo "control $c: exit code $code"
  test "$code" -eq 1
  grep -q 'status=FAIL$' "$out/control-$c.txt"
done
# a bars file that lacks a key is a usage error, not a pass
code=0
run /dev/null > /dev/null 2>&1 || code=$?
echo "no bars: exit code $code"
test "$code" -ne 0
