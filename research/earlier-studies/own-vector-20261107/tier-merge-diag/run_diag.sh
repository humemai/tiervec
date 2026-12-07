#!/usr/bin/env bash
# run_diag.sh [synth]: group tier-merge-diag, rules T30 to T37 of PREREGISTRATION.md ("Tier merge latency diagnostic"), sift128 only, 5 FRESH JVMs per arm.
# Modeled on t21-rerun/run_rerun.sh: it calls build.sh and run.sh exactly as suite.sh does, edits no existing file (suite.sh is NOT changed) and writes only under its own
# tag (own-vector-20261107-fix10md), its own results directory and its own trace directory. Arms and the Bench arguments are the table of the registered section; the scorer
# (research/own-vector-tier-merge-diag-20261108.py --check-wrapper) compares the lines between ARM-TABLE-BEGIN and ARM-TABLE-END with its own table.
# ATTEMPT 2 (tag own-vector-20261107-fix10me, dirs ...-v2; attempt 1, tag fix10md, was all VOID because the queue runner's 5-cpu pin (8-11 plus 15 for the sampler) was inherited by the JVM:
# cpus 5, cfg_buildThreads 4). See research/tier-merge-diag-AMENDMENT-1-20261108.md (procedure notes) and the amendment at the end of PREREGISTRATION.md.
# Per JVM: the JVM is started with an explicit pin to cores 8-11 only (taskset inside this script, PIN below) and the script asserts first that the pinned process sees exactly 4 cpus;
# then the wait-for-quiet: the busy share of cores 8 to 11 is polled in 3 s windows of /proc/stat until it is at most 0.05, for up to 120 s; the seconds waited go to <arm>-r<rep>.waited.txt;
# only if it never gets quiet is the .foreign.txt file written, which makes the run VOID in T30 as registered,
# the frequency sampler freqlog.py on core 15 (P4; optional, a failed start only costs the frequency figure), a GC log through JAVA_TOOL_OPTIONS and a trace.
# Order: REP-MAJOR. The outer loop is the rep (1 to 5), the inner loop is the arms of the table in their fixed order, so the runs of every arm are interleaved in time and machine drift
# (heat, clocks, governor) cannot sit on one arm. The registered text does not fix the order. Nothing downstream depends on it: files are named by arm and rep, the completeness check
# loops over arms and reps, and a VOID run is rerun under the same rep number (the scorer keeps the later row of an (arm, rep)).
# The queue runner pins the cores (8-11, and 15 for the sampler). Never run by hand while the laptop timed lane is running.
# DIAG_SMOKE=1 (used by test_diag.sh only): n 3000, 30 turns at most, 2 reps, three arms, own directories with a time suffix, tag own-vector-20261107-fix10md-smoke.
set -euo pipefail
STUDY=~/repos/humemai/arcadedb-embedded-python/.notes/bench/repros/own-vector-20261107
HARN=$STUDY/src/harness
TDIR=$STUDY/tier-merge-diag
B=~/build-scratch/own-vector-20261107
[ "${1:-}" != synth ] || { echo "run_diag.sh: the arms sp3 and sm3 need P5 (Bench --bgLoad), which is not built" >&2; exit 2; }
[ $# -eq 0 ] || { echo "run_diag.sh: no argument expected" >&2; exit 2; }
ds=sift128
PIN=8-11   # the JVM sees exactly these 4 cpus (harness cpus 4, buildThreads min(4, cpus - 1) = 3); the sampler runs on core 15; the queue line declares 8-11,15
SMOKE=${DIAG_SMOKE:-0}
if [ "$SMOKE" = 1 ]; then
  SUF=-smoke-$(date +%Y%m%d%H%M%S); N=3000; NQ=200; REPS=${DIAG_REPS:-2}; ARMS=${DIAG_ARMS:-"d400 st2 m0"}; TAG=own-vector-20261107-fix10me-smoke
  export XMX=${XMX:-1g} MEMMAX=${MEMMAX:-3G} TIMEOUT=${TIMEOUT:-600}
else
  # the registered protocol: nothing may be overridden
  for v in DIAG_REPS DIAG_ARMS DIAG_OUT_SUFFIX; do [ -z "${!v:-}" ] || { echo "run_diag.sh: $v is only for DIAG_SMOKE=1" >&2; exit 2; }; done
  SUF=-v2; N=100000; NQ=1000; REPS=5; ARMS="m0 d400 d4000 d0 st1 st2 m0bt2 m0bt6"; TAG=own-vector-20261107-fix10me
  export XMX=${XMX:-4g} MEMMAX=${MEMMAX:-6G} TIMEOUT=${TIMEOUT:-3600}
fi
case "$REPS" in ''|*[!0-9]*) echo "run_diag.sh: DIAG_REPS must be a number" >&2; exit 2;; esac
export OWNVEC_TAG=$TAG
export OWNVEC_RESULTS=$B/results-tier-merge-diag$SUF
DD=$B/tier-merge-diag$SUF
# never append to or overwrite an earlier run of the group
[ ! -e "$OWNVEC_RESULTS" ] || { echo "run_diag.sh: $OWNVEC_RESULTS exists" >&2; exit 2; }
[ ! -e "$DD" ] || { echo "run_diag.sh: $DD exists" >&2; exit 2; }
mkdir -p "$OWNVEC_RESULTS" "$DD"
echo "run_diag.sh: start $(date -Is) ds=$ds n=$N reps=$REPS arms=[$ARMS] tag=$TAG results=$OWNVEC_RESULTS traces=$DD smoke=$SMOKE"
# fingerprint of everything build.sh compiles, to compare with other groups by hand
(cd "$HARN/.." && find common harness flat graph ivf tier -name '*.java' -not -path '*/test/*' 2>/dev/null | LC_ALL=C sort | xargs sha256sum | sha256sum | sed 's/^/run_diag.sh: sources sha256 /')
BL=$B/ownvec-sift128-tier-merge-diag$SUF.build.log
bash "$HARN/build.sh" > "$BL" 2>&1 || { echo "run_diag.sh: build.sh failed, see $BL" >&2; cat "$BL" >&2; exit 1; }
C=(--dataset "$ds" --n "$N" --nq "$NQ" --mmap 0)
# TDC: the worker never seals or merges. LB: merge into the big segment first, no merge throttle. MX: the claim cell x0.10, tail 2000 (the scored row x0.10-t2000-L).
TDC="tailLimit=1000000000,tailAgeMs=0,maxSegments=1000000,mergeRatePerSec=0"
LB="mergeFan=2,mergeRatePerSec=0,mergeAll=true"
MX="maxSegments=2,$LB,mergeTriggerRatio=0.10,tailLimit=2000"
SEAL=$((N * 9 / 10))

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
FPID=
start_freq() { # start_freq CSV: the sampler on core 15, started before the JVM
  FPID=
  rm -f "$1.stop"
  (taskset -c "${DIAG_FREQ_CPU:-15}" uv run --no-project python -I "$TDIR/freqlog.py" "$1" "$1.stop" 3600 > "$1.err" 2>&1) &
  FPID=$!
  local k
  for k in $(seq 1 50); do [ -s "$1" ] && return 0; sleep 0.1; done
  echo "run_diag.sh: the frequency sampler wrote nothing in 5 s (see $1.err); this run has no frequency figure" >&2
}
stop_freq() { # stop_freq CSV
  [ -z "$FPID" ] || { touch "$1.stop"; wait "$FPID" || true; FPID=; }
}
FAILED=0
diagarm() { # diagarm NAME CTOR TURNS RATE [extra Bench args]; RATE 0 = unpaced; runs ONE JVM of the rep CUR_REP set by the outer loop below
  local name=$1 ctor=$2 turns=$3 rate=$4 rep=$CUR_REP gl tr fq fl rc RA=(); shift 4
  case " $ARMS " in *" $name "*) ;; *) return 0;; esac
  [ "$SMOKE" = 0 ] || [ "$turns" -le 30 ] || turns=30
  [ "$rate" = 0 ] || RA=(--insertRate "$rate")
  {
    gl="$DD/$ds-$name-r$rep.gc.log"; tr="$DD/$ds-$name-r$rep.trace.csv"; fq="$DD/$ds-$name-r$rep.freq.csv"; fl="$DD/$ds-$name-r$rep.foreign.txt"
    [ "$(taskset -c "$PIN" nproc)" = 4 ] || { echo "run_diag.sh: a process pinned to $PIN does not see exactly 4 cpus" >&2; exit 4; }
    foreign_check "$fl" "$DD/$ds-$name-r$rep.waited.txt"
    start_freq "$fq"
    rc=0
    OWNVEC_GCLOG="$gl" JAVA_TOOL_OPTIONS="-Xlog:gc*,safepoint:file=$gl:uptimenanos,tags:filecount=0" \
      taskset -c "$PIN" "$HARN/run.sh" mixed "${C[@]}" --index tier --ctor "$ctor" --turns "$turns" --insertsPerTurn 20 --p99 1 ${RA[@]+"${RA[@]}"} --settleMs 1800000 --loopStatsAfterSettle 1 \
      --arm "$name" --rep "$rep" --traceOut "$tr" "$@" || rc=$?
    stop_freq "$fq"
    [ "$rc" = 0 ] || { echo "run_diag.sh: arm $name rep $rep exited $rc" >&2; FAILED=$((FAILED + 1)); }
  }
}
for CUR_REP in $(seq 1 "$REPS"); do
# ARM-TABLE-BEGIN
diagarm m0    "$MX"                 3000 400
diagarm d400  "$TDC,mergeAll=true"  3000 400 --dryInserts 1
diagarm d4000 "$TDC,mergeAll=true"  3000 4000 --dryInserts 1
diagarm d0    "$TDC,mergeAll=true"  3000 0 --dryInserts 1
diagarm st1   "$TDC,mergeAll=true"  300 400
diagarm st2   "$TDC,sealEvery=$SEAL" 300 400
diagarm m0bt2 "$MX,buildThreads=2"  3000 400
diagarm m0bt6 "$MX,buildThreads=6"  3000 400
# ARM-TABLE-END
done
# empty runs fail loudly: exactly REPS rows per arm and tag, each with its trace, GC log and foreign-load file; a nonempty foreign-load file is reported (T30 makes that run VOID)
BAD=0
for name in $ARMS; do
  n=$( { grep -F "\"harness\":\"$TAG\"" "$OWNVEC_RESULTS/mixed.jsonl" || true; } | { grep -F "\"arm\":\"$name\"" || true; } | grep -c -F '"p99_mode":1' || true )
  [ "$n" = "$REPS" ] || { echo "run_diag.sh: arm $name has $n rows in $OWNVEC_RESULTS/mixed.jsonl, expected $REPS" >&2; BAD=1; }
  for rep in $(seq 1 "$REPS"); do
    [ -s "$DD/$ds-$name-r$rep.trace.csv" ] && [ -s "$DD/$ds-$name-r$rep.gc.log" ] && [ -e "$DD/$ds-$name-r$rep.foreign.txt" ] || { echo "run_diag.sh: trace, GC log or foreign-load file of $name rep $rep is missing or empty" >&2; BAD=1; }
    [ ! -s "$DD/$ds-$name-r$rep.foreign.txt" ] || echo "run_diag.sh: FOREIGN LOAD before $name rep $rep: $(cat "$DD/$ds-$name-r$rep.foreign.txt")"
    [ -s "$DD/$ds-$name-r$rep.freq.csv" ] || echo "run_diag.sh: no frequency log for $name rep $rep" >&2
  done
done
[ "$FAILED" = 0 ] || { echo "run_diag.sh: $FAILED JVM runs exited nonzero" >&2; BAD=1; }
[ "$BAD" = 0 ] || exit 3
echo "run_diag.sh: done $(date -Is); score with: uv run --no-project python -I research/own-vector-tier-merge-diag-20261108.py"
