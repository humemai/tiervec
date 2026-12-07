#!/usr/bin/env bash
# run_rerun.sh (written 2026-11-08 08:30 KST, NOT run): rule T21 rerun of the ONE arm c2t500-warm on sift128 with P99_REPS (default 10, at least 10) FRESH JVMs.
# It calls build.sh and run.sh exactly as the group tier-p99-warm of suite.sh does (same ctor, --turns 300, --insertsPerTurn 20, --p99 1, --warmTurns 150, N 100000, NQ 1000, mmap 0,
# XMX 4g, MEMMAX 6G, GC log and trace per run) but only for this arm, with a NEW tag, a NEW results directory and a NEW trace directory, so the first five runs (tag own-vector-20261107-fix6w,
# results/mixed.jsonl, p99/) are not touched. It edits no existing file and writes no row to results/mixed.jsonl. The queue runner pins the cores (8-11).
set -euo pipefail
HARN=~/repos/humemai/arcadedb-embedded-python/.notes/bench/repros/own-vector-20261107/src/harness
B=~/build-scratch/own-vector-20261107
ds=sift128; arm=c2t500-warm; ctor="maxSegments=2,mergeFan=2,tailLimit=500"
REPS=${P99_REPS:-10}; WARM=${P99_WARM_TURNS:-150}
TAG=own-vector-20261107-fix6w-c2t500-rerun
export OWNVEC_TAG=$TAG
export OWNVEC_RESULTS=$B/results-t21-rerun-c2t500
P99D=$B/p99-t21-rerun-c2t500
case "$REPS" in ''|*[!0-9]*) echo "run_rerun.sh: P99_REPS must be a number" >&2; exit 2;; esac
[ "$REPS" -ge 10 ] || { echo "run_rerun.sh: the rule asks for 10 or more runs, P99_REPS=$REPS" >&2; exit 2; }
[ "$WARM" = 150 ] || { echo "run_rerun.sh: the rule fixes 150 warm-up turns, P99_WARM_TURNS=$WARM" >&2; exit 2; }
# never append to or overwrite an earlier rerun: a second rerun needs its own directory names
[ ! -e "$OWNVEC_RESULTS" ] || { echo "run_rerun.sh: $OWNVEC_RESULTS exists" >&2; exit 2; }
[ ! -e "$P99D" ] || { echo "run_rerun.sh: $P99D exists" >&2; exit 2; }
mkdir -p "$OWNVEC_RESULTS" "$P99D"
export XMX=${XMX:-4g} MEMMAX=${MEMMAX:-6G} TIMEOUT=${TIMEOUT:-14400}
echo "run_rerun.sh: start $(date -Is) arm=$arm ds=$ds reps=$REPS warm=$WARM tag=$TAG results=$OWNVEC_RESULTS traces=$P99D"
# the same sources as the first five runs: print a fingerprint of everything build.sh compiles, to compare with the first run by hand (no file under src changed after the first warm run started, 2026-11-08 08:28)
(cd "$HARN/.." && find common harness flat graph ivf tier -name '*.java' -not -path '*/test/*' 2>/dev/null | LC_ALL=C sort | xargs sha256sum | sha256sum | sed 's/^/run_rerun.sh: sources sha256 /')
BL=~/build-scratch/ownvec-sift128-tier-p99-warm-c2t500-rerun.build.log
bash "$HARN/build.sh" > "$BL" 2>&1 || { echo "run_rerun.sh: build.sh failed, see $BL" >&2; cat "$BL" >&2; exit 1; }
C=(--dataset "$ds" --n 100000 --nq 1000 --mmap 0)
for rep in $(seq 1 "$REPS"); do
  gl="$P99D/$ds-$arm-r$rep.gc.log"; tr="$P99D/$ds-$arm-r$rep.trace.csv"
  OWNVEC_GCLOG="$gl" JAVA_TOOL_OPTIONS="-Xlog:gc*,safepoint:file=$gl:uptimenanos,tags:filecount=0" \
    "$HARN/run.sh" mixed "${C[@]}" --index tier --ctor "$ctor" --turns 300 --insertsPerTurn 20 --p99 1 --warmTurns "$WARM" --arm "$arm" --rep "$rep" --traceOut "$tr"
done
# empty runs fail loudly: exactly REPS rows of this arm and tag, each with its trace and GC log
n=$( { grep -F "\"harness\":\"$TAG\"" "$OWNVEC_RESULTS/mixed.jsonl" || true; } | { grep -F "\"arm\":\"$arm\"" || true; } | grep -c -F '"p99_mode":1' || true )
[ "$n" = "$REPS" ] || { echo "run_rerun.sh: $n rows of $arm in $OWNVEC_RESULTS/mixed.jsonl, expected $REPS" >&2; exit 3; }
for rep in $(seq 1 "$REPS"); do
  [ -s "$P99D/$ds-$arm-r$rep.trace.csv" ] && [ -s "$P99D/$ds-$arm-r$rep.gc.log" ] || { echo "run_rerun.sh: trace or GC log of rep $rep is missing or empty" >&2; exit 3; }
done
echo "run_rerun.sh: done $(date -Is) rows=$n; score with the patched own-vector-t21-warm-control-20261108.py (t21-rerun/score-patch.md)"
