#!/usr/bin/env bash
# run_native_rung.sh DATASET: the native rung, rules T50 to T57 of PREREGISTRATION.md ("Tiervec native rung"), untimed, cores 8-11, descriptive. DATASET is sift128 (stage 1) or dbpedia768 (stage 2: refused unless the file
# $B/native-rung-stage2.go exists, which the parent creates by hand after reading the stage 1 report: T50 passed and the P0 smoke showed SIMD in the image).
# Needs NATIVE_RUNG=<sha12>-gv<version> (the directory name after native-rung- made by build_native.sh): NBench classes (JVM arms) and the three images (image arms), immutable.
# Cells: C1 layout (T1-200, T2s-200, T1t-200: NBench recall, sweep efSearch 20:50:100:200), C2 p99 (c8t2000, c2t500: NBench mixed-p99, 300 turns x 20 inserts), C3 cold start and footprint (n 10000 and 100000: NBench prep
# once on the JVM, then per arm and rep two fresh processes: an exit-after-first-query process for the start times and a full process for idle and loaded RSS). 5 fresh processes per arm and cell, REP-MAJOR: the outer loop is
# the rep, inside it the cells, inside each cell the arms in the table order ROTATED by rep (rep r starts at arm r), so no arm sits in a fixed slot. A VOID run is not rerun here (the scorer reports it).
# Every process is started with an explicit pin to cores 8-11 (taskset inside this script; the script asserts first that a process pinned there sees exactly 4 cpus; the row column cpus must be 4 too, else the run is VOID),
# after the wait-for-quiet of run_diag.sh (busy share of cores 8-11 over 3 s windows at most 0.05, up to 120 s; the seconds waited go to <label>.waited.txt; .foreign.txt stays empty when it got quiet).
# C1 and C2 run under systemd-run --user --scope -p MemoryMax=6G -p MemorySwapMax=0 timeout 3600 (as run.sh). C3 runs under taskset and timeout only: the scope setup (tens of ms) would sit inside the start time. The wrapper
# clock is `date +%s%N` before the launch (t0) and after the process exit (t1) in <label>.wrap.txt; the process prints t_main_ms, t_open_ms, t_first_query_ms from t0 (the scope-less launch costs the same for every arm).
# ARM-TABLE: name, kind (jvm|vec|scalar|engine), gc label, heap flags. @SMALL@ = the -Xmx of J-Ssmall (larger of 128 MB and 2.5 times the persisted bytes of the cell), per cell.
# The scorer (research/own-vector-native-rung-20261108.py --check-wrapper) compares the lines between ARM-TABLE-BEGIN and ARM-TABLE-END and between CELL-TABLE-BEGIN and CELL-TABLE-END with its own tables.
# NATIVE_RUNG_SMOKE=1 (used by test_native_rung.sh only): sift128 n 3000 nq 50, C1 one layout (sealEvery 3000, sweep 50:100), C2 30 turns and 300 quiet queries, C3 n 3000, 2 reps, own directories with a time suffix.
# env: NATIVE_RUNG, IMAGE_EXTRA_FLAGS (appended to the image heap flags, recorded in the rows: e.g. -XX:ActiveProcessorCount=4 if an image does not honour the pin), JDK, GRAALVM_HOME (recorded), NATIVE_RUNG_BASE.
set -euo pipefail
HERE=$(cd "$(dirname "$0")" && pwd)
B=${NATIVE_RUNG_BASE:-~/build-scratch/own-vector-20261107}
JDK=${JDK:-~/build-scratch/exact-scan-micro-20261106/jdk25}
ds=${1:?dataset: sift128 or dbpedia768}
[ $# -eq 1 ] || { echo "usage: run_native_rung.sh sift128|dbpedia768" >&2; exit 2; }
[ -n "${NATIVE_RUNG:-}" ] || { echo "run_native_rung.sh: NATIVE_RUNG=<sha12>-gv<version> is required (the build is made by build_native.sh)" >&2; exit 2; }
case "$NATIVE_RUNG" in *[!A-Za-z0-9._-]*) echo "run_native_rung.sh: bad NATIVE_RUNG" >&2; exit 2;; esac
case "$ds" in sift128|dbpedia768) ;; *) echo "run_native_rung.sh: dataset must be sift128 or dbpedia768" >&2; exit 2;; esac
SMOKE=${NATIVE_RUNG_SMOKE:-0}
if [ "$ds" = dbpedia768 ] && [ "$SMOKE" = 0 ] && [ ! -e "$B/native-rung-stage2.go" ]; then echo "run_native_rung.sh: dbpedia768 is stage 2: $B/native-rung-stage2.go does not exist (create it after reading the stage 1 report)" >&2; exit 2; fi
D=$B/native-rung-$NATIVE_RUNG
for f in BUILD-RECORD.txt nbench-vec nbench-scalar nbench-engine classes/com/humemai/vec/NBench.class; do [ -s "$D/$f" ] || { echo "run_native_rung.sh: $D/$f is missing" >&2; exit 2; }; done
SHAFULL=$(sed -n 's/^tiervec_sha: //p' "$D/BUILD-RECORD.txt" | head -1); GV=$(sed -n 's/^graalvm_version: //p' "$D/BUILD-RECORD.txt" | head -1)
[ "${#SHAFULL}" = 40 ] && [ -n "$GV" ] || { echo "run_native_rung.sh: bad BUILD-RECORD.txt" >&2; exit 2; }
CLASSES=$D/classes
PIN=8-11
TD="tailLimit=1000000000,tailAgeMs=0,maxSegments=1000000,mergeRatePerSec=0"
IMGX=${IMAGE_EXTRA_FLAGS:-}
if [ "$SMOKE" = 1 ]; then
  SUF=-smoke-$(date +%Y%m%d%H%M%S); N=3000; NQ=50; REPS=${NR_REPS:-2}; SIZES="3000"; C1CELLS=${NR_C1:-T1-200}; C2CELLS=${NR_C2:-c8t2000}; TURNS=30; QUIET=300; SWEEP=50:100; TAG=own-vector-20261107-fix12-smoke
else
  for v in NR_REPS NR_C1 NR_C2; do [ -z "${!v:-}" ] || { echo "run_native_rung.sh: $v is only for NATIVE_RUNG_SMOKE=1" >&2; exit 2; }; done
  SUF=; N=100000; NQ=1000; REPS=5; SIZES="10000 100000"; C1CELLS="T1-200 T2s-200 T1t-200"; C2CELLS="c8t2000 c2t500"; TURNS=300; QUIET=3000; SWEEP=20:50:100:200; TAG=own-vector-20261107-fix12
fi
OUT=$B/results-native-rung-$ds-$NATIVE_RUNG$SUF
SD=$B/native-rung-run-$ds-$NATIVE_RUNG$SUF
IDX=$B/native-rung-index-$SHAFULL
[ ! -e "$OUT" ] && [ ! -e "$SD" ] || { echo "run_native_rung.sh: $OUT or $SD exists" >&2; exit 2; }
mkdir -p "$OUT" "$SD" "$IDX"
export OWNVEC_RESULTS=$OUT
echo "run_native_rung.sh: start $(date -Is) ds=$ds build=$NATIVE_RUNG sha=$SHAFULL graalvm=$GV reps=$REPS smoke=$SMOKE tag=$TAG results=$OUT sidecars=$SD"
# ARM-TABLE-BEGIN
ARMS_ALL="J-G1:jvm:G1:-Xmx4g J-S:jvm:Serial:-Xmx4g,-XX:+UseSerialGC J-Ssmall:jvm:Serial:-Xmx@SMALL@,-XX:+UseSerialGC N-V:vec:Serial:-Xmx4g N-S:scalar:Serial:-Xmx4g N-E:engine:Serial:-Xmx4g N-Vsmall:vec:Serial:-Xmx@SMALL@"
ARMS_C12="J-G1 J-S N-V N-S N-E"
ARMS_C3="J-G1 J-S J-Ssmall N-V N-S N-E N-Vsmall"
# ARM-TABLE-END
# CELL-TABLE-BEGIN
cellctor() { # cellctor CELL: the ctor of a C1 or C2 cell at size N
  case "$1" in
    T1-200) echo "$TD,sealEvery=$N";;
    T2s-200) echo "$TD,sealEvery=$((N * 98 / 100)),splitBeam=true";;
    T1t-200) echo "$TD,sealEvery=$((N * 995 / 1000)),noFinalSeal=true";;
    c8t2000) echo "";;
    c2t500) echo "maxSegments=2,mergeFan=2,tailLimit=500";;
    *) echo "run_native_rung.sh: unknown cell $1" >&2; return 1;;
  esac
}
# CELL-TABLE-END
[ "$(taskset -c "$PIN" nproc)" = 4 ] || { echo "run_native_rung.sh: a process pinned to $PIN does not see exactly 4 cpus" >&2; exit 4; }
sha_of() { sha256sum "$1" | cut -d' ' -f1; }
declare -A BSHA BMB
for v in vec scalar engine; do BSHA[$v]=$(sha_of "$D/nbench-$v"); BMB[$v]=$(awk -v b="$(stat -c %s "$D/nbench-$v")" 'BEGIN { printf "%.3f", b / 1048576 }'); done
for v in vec scalar engine; do grep -q "^image_$v: .*sha256=${BSHA[$v]}\$" "$D/BUILD-RECORD.txt" || { echo "run_native_rung.sh: the sha256 of nbench-$v differs from BUILD-RECORD.txt" >&2; exit 2; }; done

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

CMD=(); GCN=; HF=; BS=; BM=
armcmd() { # armcmd ARM SMALLMB: sets CMD (the launch up to the program arguments), GCN, HF (heap flags text), BS and BM (binary sha and MB, empty for a JVM)
  local spec="" a kind fl flags=() x
  for a in $ARMS_ALL; do if [ "${a%%:*}" = "$1" ]; then spec=$a; fi; done
  [ -n "$spec" ] || { echo "run_native_rung.sh: unknown arm $1" >&2; return 1; }
  IFS=: read -r _ kind GCN fl <<< "$spec"
  fl=${fl//@SMALL@/${2}m}; HF=${fl//,/ }
  IFS=, read -r -a flags <<< "$fl"
  BS=; BM=
  case "$kind" in
    jvm) CMD=("$JDK/bin/java" --add-modules jdk.incubator.vector --enable-native-access=ALL-UNNAMED "${flags[@]}" -cp "$CLASSES" com.humemai.vec.NBench);;
    vec|scalar|engine) CMD=("$D/nbench-$kind" "${flags[@]}"); if [ -n "$IMGX" ]; then read -r -a x <<< "$IMGX"; CMD+=("${x[@]}"); HF="$HF $IMGX"; fi; BS=${BSHA[$kind]}; BM=${BMB[$kind]};;
    *) echo "run_native_rung.sh: bad kind $kind" >&2; return 1;;
  esac
}
FAILED=0
LABELS=()
CA=()
common_args() { CA=(--arm "$1" --rep "$2" --gc "$GCN" --heapFlags "[$HF]" --graalvm "$GV" --binarySha "$BS" --sources "tiervec@$SHAFULL" --tag "$TAG"); }
runone() { # runone LABEL SCOPE(yes|no) PROGRAM-ARGS...: the quiet wait, then ONE process pinned to cores 8-11; t0 and t1 and the exit code go to <label>.wrap.txt
  local label=$1 scope=$2 rc=0 t0 t1; shift 2
  local args=("$@")
  [ -z "$BM" ] || args+=(--binaryMb "$BM")
  foreign_check "$SD/$label.foreign.txt" "$SD/$label.waited.txt"
  t0=$(date +%s%N)
  if [ "$scope" = yes ]; then
    taskset -c "$PIN" systemd-run --user --scope -p MemoryMax=6G -p MemorySwapMax=0 timeout 3600 "${CMD[@]}" "${args[@]}" > "$SD/$label.out" 2> "$SD/$label.err" || rc=$?
  else
    taskset -c "$PIN" timeout 600 "${CMD[@]}" "${args[@]}" --t0Ns "$t0" > "$SD/$label.out" 2> "$SD/$label.err" || rc=$?
  fi
  t1=$(date +%s%N)
  printf 't0_ns=%s\nt1_ns=%s\nrc=%s\n' "$t0" "$t1" "$rc" > "$SD/$label.wrap.txt"
  [ "$rc" = 0 ] || { echo "run_native_rung.sh: $label exited $rc" >&2; FAILED=$((FAILED + 1)); }
}
rotate() { # rotate "a b c" REP: the list rotated left by REP-1
  local -a l; read -r -a l <<< "$1"; local n=${#l[@]} k=$(( ($2 - 1) % ${#l[@]} )) i out=()
  for ((i = 0; i < n; i++)); do out+=("${l[$(( (i + k) % n ))]}"); done
  echo "${out[*]}"
}
JVMA=J-G1
# 0. ground truth for the cells (the cache the harness reads); a missing file is made by NBench gt on the JVM, pinned
gtfile() { echo "${OWNVEC_GT:-$B/gt}/$ds-n$1-nq$2-$([ "$ds" = sift128 ] && echo l2 || echo cosine)-k100.gt"; }
need_gt() { # need_gt N NQ
  [ -s "$(gtfile "$1" "$2")" ] && return 0
  armcmd "$JVMA" 0
  runone "gt-$ds-n$1" no gt --dataset "$ds" --n "$1" --nq "$2" --results "$OUT/gt.jsonl"
  [ -s "$(gtfile "$1" "$2")" ] || { echo "run_native_rung.sh: no ground truth file after NBench gt for n $1" >&2; exit 3; }
}
need_gt "$N" "$NQ"
# 1. the persisted indexes of C3 (one JVM, untimed; the directory is per SHA and reused)
for sz in $SIZES; do
  need_gt "$sz" "$NQ"
  pd=$IDX/$ds-n$sz
  if [ -s "$pd/MANIFEST" ] || [ -n "$(ls "$pd" 2>/dev/null)" ]; then echo "run_native_rung.sh: reusing the persisted index $pd"; continue; fi
  armcmd "$JVMA" 0
  common_args prep 0
  runone "prep-$ds-n$sz" yes prep --dataset "$ds" --n "$sz" --nq "$NQ" --ctor "$TD,sealEvery=$sz" --dir "$pd" --results "$OUT/prep.jsonl" "${CA[@]}"
  [ -n "$(ls "$pd" 2>/dev/null)" ] || { echo "run_native_rung.sh: prep produced no index in $pd" >&2; exit 3; }
done
# 2. the cells, rep-major
for rep in $(seq 1 "$REPS"); do
  for cell in $C1CELLS; do
    ctor=$(cellctor "$cell")
    for arm in $(rotate "$ARMS_C12" "$rep"); do
      armcmd "$arm" 0
      common_args "$arm" "$rep"
      runone "recall-$cell-$arm-r$rep" yes recall --dataset "$ds" --n "$N" --nq "$NQ" --ctor "$ctor" --sweep "efSearch=$SWEEP" --results "$OUT/recall.jsonl" "${CA[@]}"
    done
  done
  for cell in $C2CELLS; do
    ctor=$(cellctor "$cell")
    for arm in $(rotate "$ARMS_C12" "$rep"); do
      armcmd "$arm" 0
      common_args "$arm" "$rep"
      runone "mixed-$cell-$arm-r$rep" yes mixed-p99 --dataset "$ds" --n "$N" --nq "$NQ" --ctor "$ctor" --turns "$TURNS" --insertsPerTurn 20 --quietQueries "$QUIET" --results "$OUT/mixed-p99.jsonl" "${CA[@]}"
    done
  done
  for sz in $SIZES; do
    pd=$IDX/$ds-n$sz
    bytes=$(du -sb "$pd" | cut -f1)
    small=$(awk -v b="$bytes" 'BEGIN { m = int((2.5 * b) / 1048576 + 0.999); if (m < 128) m = 128; print m }')
    for arm in $(rotate "$ARMS_C3" "$rep"); do
      armcmd "$arm" "$small"
      for kind in first full; do
        ea=1; if [ "$kind" = full ]; then ea=0; fi
        common_args "$arm" "$rep"
        runone "cold$kind-n$sz-$arm-r$rep" no cold --dataset "$ds" --n "$sz" --nq "$NQ" --ctor "$TD" --dir "$pd" --exitAfterFirst "$ea" --results "$OUT/cold.jsonl" "${CA[@]}"
      done
    done
  done
done
# empty runs fail loudly: the row counts of every file; a nonempty foreign-load file is reported (the scorer makes that run VOID)
BAD=0
cnt() { { grep -c -F "\"harness\":\"$TAG\"" "$1" 2>/dev/null || true; } | head -1; }
nef=$(awk -v s="$SWEEP" 'BEGIN { print split(s, a, ":") }')
n1=0; for c in $C1CELLS; do n1=$((n1 + 1)); done
n2=0; for c in $C2CELLS; do n2=$((n2 + 1)); done
na12=0; for a in $ARMS_C12; do na12=$((na12 + 1)); done
na3=0; for a in $ARMS_C3; do na3=$((na3 + 1)); done
ns=0; for s in $SIZES; do ns=$((ns + 1)); done
chk() { local f=$1 want=$2 got; got=$(cnt "$OUT/$f"); [ "$got" = "$want" ] || { echo "run_native_rung.sh: $f has $got rows of the tag, expected $want" >&2; BAD=1; }; }
chk recall.jsonl $((REPS * n1 * na12 * nef))
chk mixed-p99.jsonl $((REPS * n2 * na12))
chk cold.jsonl $((REPS * ns * na3 * 2))
for f in "$SD"/*.foreign.txt; do [ ! -s "$f" ] || echo "run_native_rung.sh: FOREIGN LOAD before $(basename "$f" .foreign.txt): $(cat "$f")"; done
[ "$FAILED" = 0 ] || { echo "run_native_rung.sh: $FAILED processes exited nonzero" >&2; BAD=1; }
[ "$BAD" = 0 ] || exit 3
echo "run_native_rung.sh: done $(date -Is); score with: uv run --no-project python -I research/own-vector-native-rung-20261108.py --results $OUT --sidecars $SD --dataset $ds"
