#!/usr/bin/env bash
# run-ridreuse-v2.sh <sha12> [smoke]: the record-id reuse probe v2 on a PINNED tiervec build (research/ridreuse-v2-AMENDMENT-20261108.md; rules T23 to T25 of PREREGISTRATION.md as amended there).
#   <sha12>  the pinned build harness-pinned-<sha12>/ made by build-pinned.sh (the tiervec REPOSITORY sources, which contain the fix of tiervec #26, commit 410694a). Nothing is built here except the probe
#            (src/harness-test/RidReuseProbe.java) into this run's own directory and the T25 mutant copies of the repo's TieredIndex.java at that SHA; the default classes directory and the shared
#            harness are never touched (build.sh is NOT run).
#   smoke    matrix `one` (n3000d32c, seed 11) for every variant instead of the registered matrices; own directory with a time suffix (test-ridreuse-v2.sh).
# Variants, each in its OWN fresh JVM, JDK 25, pinned to cores 8-11 with an assert that the pinned process sees exactly 4 cpus (the lesson of tier-merge-diag attempt 1: the runner's pin is inherited):
#   R0   the pinned build's own TieredIndex, --reader off, matrix mut (n3000d32c, seeds 11 12 13)
#   X0a  a COPY of the repo's TieredIndex.java at the SHA, no change, --reader off, matrix mut; compiled into its own directory that goes first on the class path
#   X0b  the same as X0a, a second fresh JVM (the pass condition compares X0a with X0b)
#   M1 M2 M3  one single-line mutation each of that copy (anchor counted once, diff printed), --reader off, matrix mut: M1 `add` removes the floor entry instead of raising it, M2 a delete takes a
#             version but writes no floor entry, M3 cleanupFloor drops every floor entry after a merge
#   REAL the pinned build's TieredIndex, --reader ON, matrix full (5 configs, 13 runs): T23 and T24 with the concurrent reader (the race probe of the amendment's second question)
# Before each JVM a wait for a quiet 8-11 (busy share at most 0.05 over 3 s, up to 120 s; the seconds go to <variant>.waited.txt; a run that never got quiet gets a non-empty <variant>.foreign.txt, which the
# scorer reports as a note: the counts are not timing). Exit 0 = the study ran validly (every variant ran its whole plan, loaded the intended TieredIndex, the scorer ran); the verdicts are in the report
# research/own-vector-ridreuse-v2-20261108.md, NOT in the exit code (a mutant is expected to fail the probe). Amendment 2 (research/ridreuse-v2-AMENDMENT-2-*.md): VOID or EXCEPTION lines, timeouts, coverageFail, tierFailures and readerErrors invalidate only R0, X0a, X0b and REAL, never a mutant. Synthetic data only. Never by hand: the queue guard denies javac and java in a session shell.
set -euo pipefail
HERE=$(cd "$(dirname "$0")" && pwd); SRC=$(cd "$HERE/.." && pwd); STUDY=$(cd "$SRC/.." && pwd); BENCH=$(cd "$STUDY/../.." && pwd)
PIN12=${1:?usage: run-ridreuse-v2.sh <sha12> [smoke]}
SMOKE=0
if [ "${2:-}" = smoke ]; then SMOKE=1; elif [ $# -ne 1 ]; then echo "run-ridreuse-v2.sh: usage: run-ridreuse-v2.sh <sha12> [smoke]" >&2; exit 2; fi
case "$PIN12" in *[!0-9a-f]*|'') echo "run-ridreuse-v2.sh: <sha12> must be hex" >&2; exit 2;; esac
JDK=${JDK:-~/build-scratch/exact-scan-micro-20261106/jdk25}
REPO=${TIERVEC_REPO:-~/repos/humemai/tiervec}
B=~/build-scratch/own-vector-20261107
PINDIR=$B/harness-pinned-$PIN12
PY=(uv run --no-project python -I)
SCORER=$BENCH/research/own-vector-ridreuse-v2-20261108.py
PINNED=$PIN12
# shellcheck source=pinned-env.sh
. "$HERE/pinned-env.sh"   # CLASSES (the pinned build's classes), OWNVEC_SOURCES; refuses (return 2, so exit under set -e) when the build is missing
FULL=$(sed -n 's/^tiervec_sha: //p' "$PINDIR/PINNED-SOURCES.txt" | head -1)
[ "${#FULL}" = 40 ] || { echo "run-ridreuse-v2.sh: no full sha in $PINDIR/PINNED-SOURCES.txt" >&2; exit 2; }
SUF=""; MFULL=full; MMUT=mut
if [ "$SMOKE" = 1 ]; then SUF=-smoke-$(date +%Y%m%d%H%M%S); MFULL=one; MMUT=one; fi
BASE=$B/ridreuse-v2-$PIN12$SUF
[ ! -e "$BASE" ] || { echo "run-ridreuse-v2.sh: $BASE exists (one directory per run)" >&2; exit 2; }
TESTOUT=$BASE/test-classes; MUT=$BASE/mutants; RES=$BASE/results; TSRC=$BASE/tier-src
mkdir -p "$TESTOUT" "$MUT" "$RES" "$TSRC"
JVJ=~/build-scratch/jars-a3a5d12457/arcadedb-lib
LIBS=$JVJ/jvector-4.0.2.jar:$JVJ/agrona-1.20.0.jar:$JVJ/slf4j-api-2.0.20.jar:$JVJ/slf4j-jdk14-2.0.20.jar:$JVJ/lz4-java-1.12.1.jar
CP=$CLASSES:$LIBS
PIN=8-11
JAVA_FLAGS=(--add-modules jdk.incubator.vector --enable-native-access=ALL-UNNAMED -Djvector.enable_native_vectorization=false -Xmx2g)
echo "=== run-ridreuse-v2.sh start $(date -Is) pinned=$PIN12 sha=$FULL smoke=$SMOKE base=$BASE ==="
echo "sources=$OWNVEC_SOURCES classes=$CLASSES"
bash -n "$HERE/run-ridreuse-v2.sh" && bash -n "$HERE/test-ridreuse-v2.sh"

echo "=== 1/4 compile RidReuseProbe against the pinned classes ($(date -u +%FT%TZ)) ==="
systemd-run --user --scope -p MemoryMax=2G -p MemorySwapMax=0 timeout 300 "$JDK/bin/javac" -nowarn --add-modules jdk.incubator.vector -cp "$CP" -d "$TESTOUT" "$SRC/harness-test/RidReuseProbe.java"
echo "COMPILE ok -> $TESTOUT"

echo "=== 2/4 the repo's TieredIndex.java at the SHA, byte-checked against the pinned build's record ==="
TIER_SRC=$TSRC/TieredIndex.java
git -C "$REPO" show "$FULL:src/main/java/com/humemai/vec/TieredIndex.java" > "$TIER_SRC"
WANT=$(grep -F ' tiervec/src/main/java/com/humemai/vec/TieredIndex.java' "$PINDIR/PINNED-SOURCES.txt" | head -1 | cut -d' ' -f1)
GOT=$(sha256sum "$TIER_SRC" | cut -d' ' -f1)
[ -n "$WANT" ] && [ "$WANT" = "$GOT" ] || { echo "run-ridreuse-v2.sh: TieredIndex.java at $FULL (sha256 $GOT) is not the one the pinned build compiled ($WANT)" >&2; exit 1; }
echo "TieredIndex.java sha256 $GOT equals the pinned build's"
grep -q 'settleFloor' "$TIER_SRC" || { echo "run-ridreuse-v2.sh: no settleFloor in the pinned TieredIndex.java: this is not a post-#26 build" >&2; exit 1; }
echo "the source has settleFloor (tiervec #26, the held-view floor settle)"

busy_sample() { awk '$1 ~ /^cpu(8|9|10|11)$/ { t = 0; for (i = 2; i <= 9; i++) t += $i; tot += t; idle += $5 + $6 } END { print tot, idle }' /proc/stat; }
foreign_check() { # foreign_check FOREIGNFILE WAITFILE: wait for a busy share of cores 8-11 of at most 0.05 over 3 s (up to 120 s); FOREIGNFILE stays empty when it got quiet
  local t0=$SECONDS a b sh
  : > "$1"
  while :; do
    a=$(busy_sample); sleep 3; b=$(busy_sample)
    sh=$(awk -v a="$a" -v b="$b" 'BEGIN { split(a, x, " "); split(b, y, " "); dt = y[1] - x[1]; di = y[2] - x[2]; printf "%.3f", (dt > 0) ? 1 - di / dt : 1 }')
    if awk -v s="$sh" 'BEGIN { exit !(s <= 0.05) }'; then echo "waited $((SECONDS - t0)) s, last busy share $sh" > "$2"; return 0; fi
    if [ $((SECONDS - t0)) -ge 120 ]; then
      echo "busy share $sh of cores 8-11 in the last 3 s window; never at most 0.05 within 120 s" > "$1"
      echo "waited $((SECONDS - t0)) s, never quiet (last busy share $sh)" > "$2"
      return 0
    fi
  done
}

INVALID=0
LAST_RC=0
run_probe() { # NAME CLASSPATH-PREFIX TIMEOUT MATRIX READER(on|off): output $RES/NAME.out, exit code in LAST_RC (1 on a violation, which is expected for a mutant)
  local name=$1 cpre=$2 tmo=$3 matrix=$4 reader=$5
  [ "$(taskset -c "$PIN" nproc)" = 4 ] || { echo "run-ridreuse-v2.sh: a process pinned to $PIN does not see exactly 4 cpus" >&2; exit 4; }
  foreign_check "$RES/$name.foreign.txt" "$RES/$name.waited.txt"
  set +e
  systemd-run --user --scope -p MemoryMax=3G -p MemorySwapMax=0 taskset -c "$PIN" timeout "$tmo" "$JDK/bin/java" "${JAVA_FLAGS[@]}" -cp "${cpre}${TESTOUT}:${CP}" \
    com.humemai.vec.harness.RidReuseProbe --variant "$name" --matrix "$matrix" --reader "$reader" > "$RES/$name.out" 2>&1
  LAST_RC=$?
  set -e
  echo "--- $name: matrix $matrix reader $reader, java exit code $LAST_RC ($(date -u +%FT%TZ))"
  grep -h -E '^(RidReuseProbe|PLAN|tier-class|RUN|SUMMARY)|VOID|EXCEPTION|FLOOR' "$RES/$name.out" | cut -c1-260 || true
  if ! { grep -q '^SUMMARY ' "$RES/$name.out" && grep -q '^PLAN runs=' "$RES/$name.out"; }; then
    echo "run-ridreuse-v2.sh: $name printed no PLAN and SUMMARY (the JVM died or timed out)" >&2
    INVALID=1
  fi
}

mutate() { # NAME OLD NEW: a copy of the repo's TieredIndex.java with ONE single-line change (OLD occurs exactly once; X0: no change); compiled into its own directory
  local name=$1 old=$2 new=$3 d=$MUT/$1 n src changed want=1
  mkdir -p "$d/src" "$d/classes"
  if [ -z "$old" ]; then
    want=0
    cp "$TIER_SRC" "$d/src/TieredIndex.java"
  else
    n=$(grep -c -F -- "$old" "$TIER_SRC" || true)
    if [ "$n" != 1 ]; then echo "MUTANT $name: the anchor occurs $n times, not once: $old" >&2; return 1; fi
    src=$(cat "$TIER_SRC")
    printf '%s\n' "${src/"$old"/"$new"}" > "$d/src/TieredIndex.java"
  fi
  echo "--- MUTANT $name: diff of the copy against $TIER_SRC"
  diff "$TIER_SRC" "$d/src/TieredIndex.java" || true
  changed=$(diff "$TIER_SRC" "$d/src/TieredIndex.java" | grep -c '^>' || true)
  if [ "$changed" != "$want" ]; then echo "MUTANT $name: $changed changed lines, expected $want" >&2; return 1; fi
  systemd-run --user --scope -p MemoryMax=2G -p MemorySwapMax=0 timeout 300 "$JDK/bin/javac" -nowarn --add-modules jdk.incubator.vector -cp "$CP" -d "$d/classes" "$d/src/TieredIndex.java"
  test -s "$d/classes/com/humemai/vec/TieredIndex.class"
  echo "COMPILE ok -> $d/classes"
}

echo "=== 3/4 reader-off runs: R0 on the pinned build, X0a and X0b on the unchanged copy, M1 to M3 on the single-line mutants ($(date -u +%FT%TZ)) ==="
run_probe R0 "" 1800 "$MMUT" off
M1_OLD='if (p.phys() || p.inFrozen()) floor.put(id, ver);'
M1_NEW='if (p.phys() || p.inFrozen()) floor.remove(id);'
M2_OLD='if (p.phys() || p.inFrozen()) floor.put(id, ++counter);'
M2_NEW='if (p.phys() || p.inFrozen()) ++counter;'
M3_OLD='if (!needed) floor.remove(e.getKey());'
M3_NEW='floor.remove(e.getKey());'
for V in X0a X0b M1 M2 M3; do
  case "$V" in
    X0a|X0b) OLD=""; NEW="";;
    M1) OLD=$M1_OLD; NEW=$M1_NEW;;
    M2) OLD=$M2_OLD; NEW=$M2_NEW;;
    M3) OLD=$M3_OLD; NEW=$M3_NEW;;
  esac
  mutate "$V" "$OLD" "$NEW" || { echo "run-ridreuse-v2.sh: mutant $V did not build" >&2; INVALID=1; continue; }
  run_probe "$V" "$MUT/$V/classes:" 1800 "$MMUT" off
done

echo "=== 4/4 the pinned build with the free-running reader, T23 and T24 ($(date -u +%FT%TZ)) ==="
run_probe REAL "" 5400 "$MFULL" on

echo "=== scorer ($(date -u +%FT%TZ)) ==="
OUTMD=$BASE/ridreuse-v2-report.md
rc=0
"${PY[@]}" "$SCORER" --results "$RES" --pinned "$PIN12" --base "$BASE" --smoke "$SMOKE" --out "$OUTMD" > "$BASE/scorer.out" 2>&1 || rc=$?
tail -25 "$BASE/scorer.out"
echo "scorer exit code $rc (0 = every validity check passed; the verdict lines are in $OUTMD)"
[ "$rc" = 0 ] || INVALID=1
[ "$INVALID" = 0 ] || { echo "run-ridreuse-v2.sh: INVALID (a variant did not run its plan, loaded the wrong class, or the scorer found a VOID condition)" >&2; exit 3; }
echo "run-ridreuse-v2.sh: done $(date -Is) report $OUTMD; copy it to research/own-vector-ridreuse-v2-20261108.md and read it"
