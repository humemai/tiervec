#!/usr/bin/env bash
# test-ridreuse.sh (queue line ownvec-tier-ridreuse-test; README, "Record-id reuse probe: rules T23 to T25 (pre-registered BEFORE the run)"):
# (1) the whole harness (common, flat, graph, ivf, tier, harness) from the CURRENT sources into its OWN class directory (the shared classes of the running studies are not touched);
# (2) compile harness-test/RidReuseProbe.java; (3) the probe on the real TieredIndex (matrix full: 5 configs, 13 runs; T23 reuse and T24 survival, all counters exactly 0, see its header);
# (4) T25: a COPY of TieredIndex.java with ONE single-line mutation each (X0 no change, M1 the floor is removed instead of raised on a re-add, M2 a delete writes no floor entry, M3 cleanupFloor drops
# every floor entry after a merge), compiled into its own directory that goes FIRST on the class path, and the same probe class on it (matrix mut: n3000d32c, seeds 11 12 13). X0 must pass, M1 to M3
# must be caught: a probe that cannot fail is not a test. Exit 0 only when the real runs pass AND X0 passes AND every mutant is caught; the queue line then writes .done.
# Never by hand: the queue guard denies javac and java in a session shell. Synthetic data only.
set -euo pipefail
HERE=$(cd "$(dirname "$0")" && pwd); SRC=$(cd "$HERE/.." && pwd)
JDK=${JDK:-~/build-scratch/exact-scan-micro-20261106/jdk25}
BASE=~/build-scratch/own-vector-20261107/ridreuse
CLASSES=$BASE/harness/classes
TESTOUT=$BASE/test-classes
MUT=$BASE/mutants
RES=$BASE/results
JVJ=~/build-scratch/jars-a3a5d12457/arcadedb-lib
LIBS=$JVJ/jvector-4.0.2.jar:$JVJ/agrona-1.20.0.jar:$JVJ/slf4j-api-2.0.20.jar:$JVJ/slf4j-jdk14-2.0.20.jar:$JVJ/lz4-java-1.12.1.jar
CP=$CLASSES:$LIBS
TIER_SRC=$SRC/tier/main/TieredIndex.java
JAVA_FLAGS=(--add-modules jdk.incubator.vector --enable-native-access=ALL-UNNAMED -Djvector.enable_native_vectorization=false -Xmx2g)

echo "=== 1/4 harness build into its own directory ($(date -u +%FT%TZ)) ==="
case "$BASE" in ~/build-scratch/own-vector-20261107/ridreuse) ;; *) echo "unexpected BASE $BASE" >&2; exit 1;; esac
rm -rf "$BASE/harness" "$TESTOUT" "$MUT" "$RES"
mkdir -p "$TESTOUT" "$MUT" "$RES"
OUT="$BASE/harness" bash "$HERE/build.sh"
test -s "$CLASSES/com/humemai/vec/TieredIndex.class"

echo "=== 2/4 compile RidReuseProbe ($(date -u +%FT%TZ)) ==="
systemd-run --user --scope -p MemoryMax=2G -p MemorySwapMax=0 timeout 300 "$JDK/bin/javac" -nowarn --add-modules jdk.incubator.vector -cp "$CP" -d "$TESTOUT" "$SRC/harness-test/RidReuseProbe.java"
echo "COMPILE ok -> $TESTOUT"

LAST_RC=0
run_probe() { # NAME CLASSPATH-PREFIX TIMEOUT-SECONDS MATRIX: output in $RES/NAME.out, exit code in LAST_RC (the probe exits 1 on a violation, which T25 expects)
  local name=$1 cpre=$2 tmo=$3 matrix=$4
  set +e
  systemd-run --user --scope -p MemoryMax=3G -p MemorySwapMax=0 timeout "$tmo" "$JDK/bin/java" "${JAVA_FLAGS[@]}" -cp "${cpre}${TESTOUT}:${CP}" \
    com.humemai.vec.harness.RidReuseProbe --variant "$name" --matrix "$matrix" > "$RES/$name.out" 2>&1
  LAST_RC=$?
  set -e
  echo "--- $name: java exit code $LAST_RC ($(date -u +%FT%TZ))"
  grep -h -E '^(PLAN|tier-class|RUN|SUMMARY)|VOID|EXCEPTION|FLOOR' "$RES/$name.out" || true
}

nruns() { grep -c '^RUN ' "$1" || true; }
nfail() { grep '^RUN ' "$1" | grep -c -F ' pass=false ' || true; }
planned() { sed -n 's/^PLAN runs=\([0-9][0-9]*\).*/\1/p' "$1"; }
nzero() { grep '^RUN ' "$1" | grep -c -F " $2=0 " || true; } # runs where the counter is 0

mutate() { # NAME OLD NEW: a copy of TieredIndex.java with ONE single-line change; OLD must occur exactly once (X0: no change at all)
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

echo "=== 3/4 the probe on the real TieredIndex: T23 and T24 ($(date -u +%FT%TZ)) ==="
run_probe REAL "" 5400 full
FAIL=0
P=$(planned "$RES/REAL.out"); R=$(nruns "$RES/REAL.out"); B=$(nfail "$RES/REAL.out")
VERDICT_REAL=FAIL
if [ "$LAST_RC" = 0 ] && [ -n "$P" ] && [ "$P" = "$R" ] && [ "$B" = 0 ] && grep -q '^tier-class=.*/ridreuse/harness/classes/' "$RES/REAL.out"; then VERDICT_REAL=pass; else FAIL=1; fi
echo "REAL: planned=${P:-none} runs=$R failed_runs=$B rc=$LAST_RC -> $VERDICT_REAL"

echo "=== 4/4 T25: single-line mutants of a copy of TieredIndex.java ($(date -u +%FT%TZ)) ==="
M1_OLD='if (p.phys() || p.inFrozen()) floor.put(id, ver);'
M1_NEW='if (p.phys() || p.inFrozen()) floor.remove(id);'
M2_OLD='if (p.phys() || p.inFrozen()) floor.put(id, ++counter);'
M2_NEW='if (p.phys() || p.inFrozen()) ++counter;'
M3_OLD='if (!needed) floor.remove(e.getKey());'
M3_NEW='floor.remove(e.getKey());'
VERDICTS=""
for V in X0 M1 M2 M3; do
  case "$V" in
    X0) OLD=""; NEW="";;
    M1) OLD=$M1_OLD; NEW=$M1_NEW;;
    M2) OLD=$M2_OLD; NEW=$M2_NEW;;
    M3) OLD=$M3_OLD; NEW=$M3_NEW;;
  esac
  if ! mutate "$V" "$OLD" "$NEW"; then VERDICTS="$VERDICTS $V=BUILD-FAILED"; FAIL=1; continue; fi
  run_probe "$V" "$MUT/$V/classes:" 1500 mut
  P=$(planned "$RES/$V.out"); R=$(nruns "$RES/$V.out"); B=$(nfail "$RES/$V.out")
  LOADED=no
  if grep -q "^tier-class=.*/ridreuse/mutants/$V/classes/" "$RES/$V.out"; then LOADED=yes; fi
  OK=no
  case "$V" in
    X0) # no change: must pass like the real tier
      if [ "$LAST_RC" = 0 ] && [ -n "$P" ] && [ "$P" = "$R" ] && [ "$B" = 0 ] && [ "$LOADED" = yes ]; then OK=yes; fi;;
    M1|M2) # caught in every run: the signature counter above 0 and a violation in case b_sealed
      SIG=staleHits; if [ "$V" = M2 ]; then SIG=lostDeletes; fi
      if [ "$LAST_RC" != 0 ] && [ -n "$P" ] && [ "$P" = "$R" ] && [ "$LOADED" = yes ] && [ "$(nzero "$RES/$V.out" "$SIG")" = 0 ] && [ "$(nzero "$RES/$V.out" case_b_sealed)" = 0 ]; then OK=yes; fi;;
    M3) # caught in every run, in the delete-during-merge case
      if [ "$LAST_RC" != 0 ] && [ -n "$P" ] && [ "$P" = "$R" ] && [ "$LOADED" = yes ] && [ "$(nzero "$RES/$V.out" case_c2_delete_in_merge)" = 0 ]; then OK=yes; fi;;
  esac
  if [ "$OK" = yes ]; then VERDICTS="$VERDICTS $V=ok"; else VERDICTS="$VERDICTS $V=WRONG"; FAIL=1; fi
  echo "$V: planned=${P:-none} runs=$R failed_runs=$B rc=$LAST_RC class_from_mutant_dir=$LOADED -> $OK"
done

echo "=== verdict ($(date -u +%FT%TZ)) ==="
echo "T23+T24 real tier: $VERDICT_REAL"
echo "T25 (X0 must pass, M1 M2 M3 must be caught):$VERDICTS"
if [ "$FAIL" = 0 ]; then echo "RIDREUSE PASS"; else echo "RIDREUSE FAIL" >&2; fi
exit "$FAIL"
