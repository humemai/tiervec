#!/usr/bin/env bash
# run_three_way.sh <sift128|dbpedia768>: the tiervec three-way comparison, PHASE 1 (tiervec tiers against jvector standalone; NO real ArcadeDB arm), rules T40 to T47 of
# research/tiervec-three-way-SECTION-20261108.md, 5 FRESH JVMs per arm and run kind. Modeled on tier-merge-diag/run_diag.sh. It edits no existing file (suite.sh is NOT changed) and builds nothing
# itself except by calling build-pinned.sh when the pinned build directory of the requested SHA does not exist yet (idempotent: an existing directory is reused, never rebuilt).
# Source pin: THREEWAY_SHA (any commit-ish of ~/repos/humemai/tiervec; default: origin/main AS THE CLONE HAS IT NOW, no fetch), resolved to the full SHA, recorded in <dd>/PINNED.txt, the log and the
# `sources` column of every row (tiervec@<40 hex>). The jvector arm is src/harness/JvectorIndex.java (jvector 4.0.2) compiled into the SAME harness build; both arms run in the same JVM harness.
# Per JVM: run-pinned.sh (PINNED=<sha12>) under an explicit pin to cores 8-11 (taskset here; the script asserts first that the pinned process sees exactly 4 cpus), the wait-for-quiet (busy share of
# cores 8 to 11 polled in 3 s windows of /proc/stat until it is at most 0.05, for up to 120 s; the seconds waited go to <run>.waited.txt; only if it never gets quiet is <run>.foreign.txt written, which
# makes the run VOID in T40), a GC log through JAVA_TOOL_OPTIONS, the JVM stderr (INFO and WARN lines, among them the jvector describe() line) and the command line. Bench has no per-query trace outside
# its p99 mode, which these runs do not use (it would change the measured loop), so the "trace" of a run is: GC log, stderr log, waited/foreign files, cmd file. No frequency sampler (no core 15).
# Order: REP-MAJOR with rotation. The outer loop is the repetition, the inner loop runs every run of the table, starting at position (rep - 1) mod K, so the arms are interleaved in time and no arm
# always runs first. Every run writes its OWN result file RD/<kind>-<ds>-<arm>-r<rep>.jsonl (Bench --results), so a run is identified by its file name, never by a column.
# Results: $B/results-three-way-<ds>[-b2] and $B/three-way-<ds>[-b2] (sidecars), tag own-vector-20261107-fix12tw; nothing outside those two directories and the pinned build is written.
# THREEWAY_BATCH=2 (T42 top-up): repetitions 6 to 10 into the -b2 directories, at the SAME SHA as batch 1 (read from batch 1's PINNED.txt) and the same ground truth.
# THREEWAY_SMOKE=1 (test_three_way.sh only): n 3000, nq 50, THREEWAY_REPS (2), THREEWAY_ARMS ("T1-100 JV-100 T-100"), own directories with a time suffix.
# Never run by hand while the laptop timed lane is running; the queue runner holds the lane.
set -euo pipefail
STUDY=~/repos/humemai/arcadedb-embedded-python/.notes/bench/repros/own-vector-20261107
HARN=$STUDY/src/harness
B=~/build-scratch/own-vector-20261107
TIERVEC=~/repos/humemai/tiervec
TAG=own-vector-20261107-fix12tw
[ $# -eq 1 ] || { echo "usage: run_three_way.sh sift128|dbpedia768" >&2; exit 2; }
ds=$1
case "$ds" in sift128) GTM=l2;; dbpedia768) GTM=cosine;; *) echo "run_three_way.sh: dataset sift128 or dbpedia768" >&2; exit 2;; esac
PIN=8-11   # the JVM sees exactly these 4 cpus (harness cpus 4, buildThreads and jvector threads 3); no sampler runs, so the queue line declares 8-11 only
SMOKE=${THREEWAY_SMOKE:-0}
if [ "$SMOKE" = 1 ]; then
  N=3000; NQ=50; REPS=${THREEWAY_REPS:-2}; REP_FROM=1; REP_TO=$REPS; ARMS=${THREEWAY_ARMS:-"T1-100 JV-100 T-100"}; SUF=-smoke-$(date +%Y%m%d%H%M%S); BATCH=1
  export XMX=${XMX:-1g} MEMMAX=${MEMMAX:-3G} TIMEOUT=${TIMEOUT:-600}
else
  # the registered protocol: nothing may be overridden
  for v in THREEWAY_REPS THREEWAY_ARMS THREEWAY_OUT_SUFFIX; do [ -z "${!v:-}" ] || { echo "run_three_way.sh: $v is only for THREEWAY_SMOKE=1" >&2; exit 2; }; done
  N=100000; NQ=1000; REPS=5; ARMS=""
  BATCH=${THREEWAY_BATCH:-1}
  case "$BATCH" in 1) SUF="";; 2) SUF=-b2;; *) echo "run_three_way.sh: THREEWAY_BATCH is 1 or 2" >&2; exit 2;; esac
  REP_FROM=$(( (BATCH - 1) * REPS + 1 )); REP_TO=$(( BATCH * REPS ))
  export XMX=${XMX:-4g} MEMMAX=${MEMMAX:-6G} TIMEOUT=${TIMEOUT:-3600}
fi
case "$REPS" in ''|*[!0-9]*) echo "run_three_way.sh: THREEWAY_REPS must be a number" >&2; exit 2;; esac
# the source pin: THREEWAY_SHA, else the clone's origin/main as it is now; batch 2 must use batch 1's SHA
FIRST_DD=$B/three-way-$ds
SHA_ARG=${THREEWAY_SHA:-}
if [ "$BATCH" = 2 ] && [ "$SMOKE" != 1 ]; then
  [ -s "$FIRST_DD/PINNED.txt" ] || { echo "run_three_way.sh: batch 2 needs the PINNED.txt of batch 1 ($FIRST_DD)" >&2; exit 2; }
  B1=$(head -1 "$FIRST_DD/PINNED.txt")
  [ -z "$SHA_ARG" ] || [ "$(git -C "$TIERVEC" rev-parse --verify --quiet "${SHA_ARG}^{commit}")" = "$B1" ] || { echo "run_three_way.sh: THREEWAY_SHA differs from batch 1's $B1" >&2; exit 2; }
  SHA_ARG=$B1
fi
[ -n "$SHA_ARG" ] || SHA_ARG=origin/main
FULL=$(git -C "$TIERVEC" rev-parse --verify --quiet "${SHA_ARG}^{commit}") || { echo "run_three_way.sh: '$SHA_ARG' is not a commit of $TIERVEC" >&2; exit 2; }
SHA12=${FULL:0:12}
GT=${OWNVEC_GT:-$B/gt}/$ds-n$N-nq$NQ-$GTM-k100.gt
[ -s "$GT" ] || { echo "run_three_way.sh: no ground truth $GT (run the harness gt command for it once; this script never computes or writes one)" >&2; exit 2; }
export OWNVEC_TAG=$TAG
export OWNVEC_RESULTS=$B/results-three-way-$ds$SUF
RD=$OWNVEC_RESULTS
DD=$B/three-way-$ds$SUF
# never append to or overwrite an earlier run of the group
[ ! -e "$RD" ] || { echo "run_three_way.sh: $RD exists" >&2; exit 2; }
[ ! -e "$DD" ] || { echo "run_three_way.sh: $DD exists" >&2; exit 2; }
mkdir -p "$RD" "$DD/jv-work"
sha256sum "$GT" > "$DD/gt.sha256"
if [ "$BATCH" = 2 ] && [ "$SMOKE" != 1 ]; then
  [ "$(cut -d' ' -f1 "$FIRST_DD/gt.sha256")" = "$(cut -d' ' -f1 "$DD/gt.sha256")" ] || { echo "run_three_way.sh: the ground truth differs from batch 1's" >&2; exit 2; }
fi
echo "run_three_way.sh: start $(date -Is) ds=$ds n=$N nq=$NQ reps=$REP_FROM..$REP_TO arms=[${ARMS:-all}] tag=$TAG results=$RD sidecars=$DD smoke=$SMOKE batch=$BATCH sha=$FULL gt=$(cut -d' ' -f1 "$DD/gt.sha256")"
# 1. the pinned build: reuse the directory of this SHA, or build it (the only thing this script builds)
PD=$B/harness-pinned-$SHA12
if [ -s "$PD/PINNED-SOURCES.txt" ]; then
  echo "run_three_way.sh: pinned build $PD exists, reused"
else
  BL=$DD/build-pinned.log
  bash "$HARN/build-pinned.sh" "$FULL" > "$BL" 2>&1 || { tail -30 "$BL" >&2; echo "run_three_way.sh: build-pinned.sh failed, see $BL" >&2; exit 1; }
  echo "run_three_way.sh: pinned build $PD made, log $BL"
fi
export PINNED=$SHA12
( . "$HARN/pinned-env.sh" ) || { echo "run_three_way.sh: pinned-env.sh refused PINNED=$PINNED" >&2; exit 2; }
echo "$FULL" > "$DD/PINNED.txt"
cp "$PD/PINNED-SOURCES.txt" "$DD/PINNED-SOURCES.txt"
C=(--dataset "$ds" --n "$N" --nq "$NQ" --mmap 0)

busy_sample() { awk '$1 ~ /^cpu(8|9|10|11)$/ { t = 0; for (i = 2; i <= 9; i++) t += $i; tot += t; idle += $5 + $6 } END { print tot, idle }' /proc/stat; }
foreign_check() { # foreign_check FILE WAITFILE: wait until the busy share of cores 8-11 over a 3 s window is at most 0.05 (up to 120 s); FILE stays empty when it got quiet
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

RK=(); RN=(); RI=(); RC=()
runs_add() { # runs_add KIND NAME INDEX CTOR: a run of the table; ARMS (smoke only) selects names
  if [ -n "$ARMS" ]; then case " $ARMS " in *" $2 "*) ;; *) return 0;; esac; fi
  RK+=("$1"); RN+=("$2"); RI+=("$3"); RC+=("$4")
}
# ARM-TABLE-BEGIN
TB="M=16,buildThreads=3,tailLimit=1000000000,tailAgeMs=0,maxSegments=1000000,mergeRatePerSec=0"
MB="M=16,buildThreads=3,maxSegments=1,mergeFan=2,mergeRatePerSec=0,mergeAll=true,tailLimit=2000"
JW="threads=3,workDir=$DD/jv-work"
S2=$((N * 98 / 100))
S1T=$((N * 995 / 1000))
runs_add recall T1-100 tier "$TB,efConstruction=100,sealEvery=$N"
runs_add recall T2s-100 tier "$TB,efConstruction=100,sealEvery=$S2,splitBeam=true"
runs_add recall T1t-100 tier "$TB,efConstruction=100,sealEvery=$S1T,noFinalSeal=true"
runs_add recall JV-100 jvector "M=32,beamWidth=100,$JW"
runs_add recall T1-200 tier "$TB,efConstruction=200,sealEvery=$N"
runs_add recall T2s-200 tier "$TB,efConstruction=200,sealEvery=$S2,splitBeam=true"
runs_add recall T1t-200 tier "$TB,efConstruction=200,sealEvery=$S1T,noFinalSeal=true"
runs_add recall JV-200 jvector "M=32,beamWidth=200,$JW"
runs_add mixed T-100 tier "$MB,efConstruction=100"
runs_add mixed T-200 tier "$MB,efConstruction=200"
runs_add mixed JV-100 jvector "M=32,beamWidth=100,$JW"
runs_add mixed JV-200 jvector "M=32,beamWidth=200,$JW"
# ARM-TABLE-END
K=${#RK[@]}
[ "$K" -gt 0 ] || { echo "run_three_way.sh: no run selected by ARMS=[$ARMS]" >&2; exit 2; }

FAILED=0
run_one() { # run_one KIND NAME INDEX CTOR REP: ONE JVM
  local kind=$1 name=$2 index=$3 ctor=$4 rep=$5 side rf gl rc XA=()
  side="$DD/$ds-$kind-$name-r$rep"; rf="$RD/$kind-$ds-$name-r$rep.jsonl"; gl="$side.gc.log"
  if [ "$kind" = recall ]; then
    XA=(recall "${C[@]}" --index "$index" --ctor "$ctor" --sweep efSearch=10:20:50:100:200:400 --results "$rf")
  else
    XA=(mixed "${C[@]}" --index "$index" --ctor "$ctor" --turns 500 --insertsPerTurn 1 --set efSearch=100 --results "$rf")
  fi
  [ "$(taskset -c "$PIN" nproc)" = 4 ] || { echo "run_three_way.sh: a process pinned to $PIN does not see exactly 4 cpus" >&2; exit 4; }
  foreign_check "$side.foreign.txt" "$side.waited.txt"
  printf '%s\n' "PINNED=$PINNED taskset -c $PIN run-pinned.sh ${XA[*]}" > "$side.cmd.txt"
  rc=0
  JAVA_TOOL_OPTIONS="-Xlog:gc*,safepoint:file=$gl:uptimenanos,tags:filecount=0" \
    taskset -c "$PIN" bash "$HARN/run-pinned.sh" "${XA[@]}" > "$side.stdout.log" 2> "$side.err.log" || rc=$?
  [ "$rc" = 0 ] || { echo "run_three_way.sh: $kind $name rep $rep exited $rc (see $side.err.log)" >&2; FAILED=$((FAILED + 1)); }
}
for rep in $(seq "$REP_FROM" "$REP_TO"); do
  off=$(( (rep - 1) % K ))
  for j in $(seq 0 $((K - 1))); do
    i=$(( (j + off) % K ))
    run_one "${RK[$i]}" "${RN[$i]}" "${RI[$i]}" "${RC[$i]}" "$rep"
  done
done
# empty runs fail loudly: every (kind, arm) has valid runs for every repetition; valid = right row count, cpus 4, tag and sources on every row, GC log, err log, wait file and an EMPTY foreign-load file
# (the scorer applies the whole of T40; a foreign-load run is reported here and is VOID there)
BAD=0
nrep=$((REP_TO - REP_FROM + 1))
for i in $(seq 0 $((K - 1))); do
  kind=${RK[$i]}; name=${RN[$i]}; nvalid=0
  exp=1; [ "$kind" = recall ] && exp=6
  for rep in $(seq "$REP_FROM" "$REP_TO"); do
    side="$DD/$ds-$kind-$name-r$rep"; rf="$RD/$kind-$ds-$name-r$rep.jsonl"; ok=1
    if [ -s "$rf" ]; then
      nr=$( { grep -F "\"cmd\":\"$kind\"" "$rf" || true; } | grep -c . || true )
      nc=$( { grep -F "\"cmd\":\"$kind\"" "$rf" || true; } | grep -c -F '"cpus":4' || true )
      nt=$( { grep -F "\"cmd\":\"$kind\"" "$rf" || true; } | grep -c -F "\"harness\":\"$TAG\"" || true )
      ns=$( { grep -F "\"cmd\":\"$kind\"" "$rf" || true; } | grep -c -F "\"sources\":\"tiervec@$FULL\"" || true )
      [ "$nr" = "$exp" ] && [ "$nc" = "$exp" ] && [ "$nt" = "$exp" ] && [ "$ns" = "$exp" ] || { echo "run_three_way.sh: $kind $name rep $rep: rows $nr, cpus4 $nc, tag $nt, sources $ns, expected $exp each" >&2; ok=0; }
    else
      echo "run_three_way.sh: $kind $name rep $rep: no result file $rf" >&2; ok=0
    fi
    [ -s "$side.gc.log" ] && [ -s "$side.err.log" ] && [ -e "$side.waited.txt" ] && [ -e "$side.foreign.txt" ] || { echo "run_three_way.sh: $kind $name rep $rep: GC log, err log or wait file missing or empty" >&2; ok=0; }
    [ ! -s "$side.foreign.txt" ] || { echo "run_three_way.sh: FOREIGN LOAD before $kind $name rep $rep: $(cat "$side.foreign.txt")"; ok=0; }
    [ "$ok" = 0 ] || nvalid=$((nvalid + 1))
  done
  [ "$nvalid" = "$nrep" ] || { echo "run_three_way.sh: arm $name ($kind) has $nvalid valid runs of $nrep" >&2; BAD=1; }
done
[ "$FAILED" = 0 ] || { echo "run_three_way.sh: $FAILED JVM runs exited nonzero" >&2; BAD=1; }
[ "$BAD" = 0 ] || exit 3
echo "run_three_way.sh: done $(date -Is) sha=$FULL; score with: uv run --no-project python -I research/own-vector-three-way-20261108.py"
