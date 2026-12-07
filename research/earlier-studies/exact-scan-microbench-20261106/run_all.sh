#!/usr/bin/env bash
# REMOVE WHEN: the exact-scan-microbench-20261106 study is reported or dropped. run_all.sh STAGE: one stage of the matrix, resumable (a cell whose run.txt has `CHECK ok` is skipped). Layout: $OUT/r<rep>/jdk<v>/<kind>-t<T>-n<N>-d<dim>/ (Java arms) and $OUT/r<rep>/numpy/numpyb<B>-t<T>-n<N>-d<dim>/ (numpy arm, JDK-independent, one process per cell, never pooled with the Java rows).
#   dry    Java cells, N 1000, 1 rep, short timers (plumbing; numbers are not data)                               -> $BASE/markers/dry-java.OK | dry-java.FAILED
#   drynp  numpy cells (B 1, 8, 32 x BLAS threads 1, 2, 4), N 1000 and 10000, 1 rep, short timers                 -> drynp.OK | drynp.FAILED
#   (dry.OK, the marker full and big wait for, is written only when BOTH dry-java.OK and drynp.OK exist; dry.FAILED when either stage failed. 2026-11-07 amendment: the Java dry passed alone on 2026-11-06 16:52 and was kept as dry-java.OK; dry.OK was removed so that the numpy arm must pass its own dry run first.)
#   full   N 1000 3000 10000 30000 100000 300000, 5 reps; Java cells scalar T1, vec T1, vec T2, vec T4, graph T1 (per JDK), then per rep the numpy cells     -> full.OK | full.FAILED
#   big    N 999000 ("1M": the cell has 999,000 base rows), 3 reps; Java scan cells only (no graph, heap 8g), then per rep the numpy cells (2.9 GiB array) -> big.OK | big.FAILED
# The JDK order alternates with the rep (rep 1: 21 then 25, rep 2: 25 then 21, ...); the numpy cells of a rep run after the Java cells of that rep. Env: JDKS, DIMS (default 768), OUT. full and big refuse (exit 3) unless $BASE/markers/dry.OK exists.
# MEASURE 1 lines: the lane runs them alone on the laptop.
set -u
H=$(cd "$(dirname "$0")" && pwd); . "$H/env.sh" || exit 1
ST=${1:?usage: run_all.sh dry|drynp|full|big}; MK=$BASE/markers; mkdir -p "$MK"; DIMS=${DIMS:-768}; MARK=$ST
JCELLS=("scalar 1" "vec 1" "vec 2" "vec 4" "graph 1"); NPCELLS=()
for T in $NP_THREADS; do for B in $NP_BATCHES; do NPCELLS+=("numpyb$B $T"); done; done
case $ST in
  dry) NS=1000; REPS=1; export SB_MAXQ=60 SB_WARM_S=1 SB_BUDGET_S=2; MARK=dry-java; NPCELLS=();;
  drynp) NS="1000 10000"; REPS=1; export SB_MAXQ=60 SB_WARM_S=1 SB_BUDGET_S=2; JCELLS=();;
  full) NS="1000 3000 10000 30000 100000 300000"; REPS=5;;
  big) NS=999000; REPS=3; JCELLS=("scalar 1" "vec 1" "vec 2" "vec 4");;
  *) echo "bad stage $ST" >&2; exit 2;;
esac
case $ST in full|big) [ ! -e "$MK/dry.OK" ] && { echo "run_all.sh: $MK/dry.OK missing: the dry runs (Java and numpy) did not both pass, not starting $ST" >&2; exit 3; };; esac
OUT=${OUT:-$H/out-$ST}; mkdir -p "$OUT"; rm -f "$MK/$MARK.OK" "$MK/$MARK.FAILED"
case $ST in dry|drynp) rm -f "$MK/dry.OK" "$MK/dry.FAILED";; esac   # a dry stage that runs again withdraws the combined marker until both have passed
{ date -Is; uname -a; lscpu | grep -E 'Model name|Thread|Core|Socket|MHz|L2|L3'; echo "no_turbo=$(cat /sys/devices/system/cpu/intel_pstate/no_turbo 2>/dev/null)"
  for c in 8 9 10 11; do echo "cpu$c governor=$(cat /sys/devices/system/cpu/cpu$c/cpufreq/scaling_governor 2>/dev/null) max_khz=$(cat /sys/devices/system/cpu/cpu$c/cpufreq/cpuinfo_max_freq 2>/dev/null)"; done
  grep -m1 '^flags' /proc/cpuinfo | tr ' ' '\n' | grep -E '^(avx|fma|sse4|amx)' | tr '\n' ' '; echo; echo "load: $(cat /proc/loadavg)"; free -m | head -2; } > "$OUT/host.txt"
read -ra JL <<< "$JDKS"; fail=0
runcell() {   # runcell TAG(jdk version or -) KIND T N DIM DIR LABEL
  local v=$1 kind=$2 T=$3 N=$4 dim=$5 d=$6 rep=$7 label=$8
  grep -a -q '^CHECK ok' "$d/run.txt" 2>/dev/null && return 0
  rm -rf "$d"; "$H/run_cell.sh" "$v" "$kind" "$N" "$T" "$dim" "$d"; local rc=$?
  echo "$(date +%T) rep $rep $label $kind T$T N $N dim $dim rc $rc"
  if [ $rc != 0 ] || ! grep -a -q '^CHECK ok' "$d/run.txt"; then fail=$((fail+1)); echo "cell failed: $d (stderr tail: $(tail -n 2 "$d/run.err" 2>/dev/null | tr '\n' ' '))"; fi
  return 0
}
for rep in $(seq 1 "$REPS"); do
  order=("${JL[@]}")
  if [ $((rep % 2)) = 0 ]; then order=(); for ((i=${#JL[@]}-1;i>=0;i--)); do order+=("${JL[$i]}"); done; fi
  if [ ${#JCELLS[@]} -gt 0 ]; then
    for v in "${order[@]}"; do for dim in $DIMS; do for N in $NS; do
      for cell in "${JCELLS[@]}"; do
        set -- $cell; runcell "$v" "$1" "$2" "$N" "$dim" "$OUT/r$rep/jdk$v/$1-t$2-n$N-d$dim" "$rep" "jdk $v"
      done
    done; done; done
  fi
  if [ ${#NPCELLS[@]} -gt 0 ]; then
    for dim in $DIMS; do for N in $NS; do
      for cell in "${NPCELLS[@]}"; do
        set -- $cell; runcell - "$1" "$2" "$N" "$dim" "$OUT/r$rep/numpy/$1-t$2-n$N-d$dim" "$rep" "numpy"
      done
    done; done
  fi
done
if [ $fail = 0 ]; then echo "$ST ok $(date -Is)" > "$MK/$MARK.OK"; else echo "$ST: $fail cells failed $(date -Is)" > "$MK/$MARK.FAILED"; fi
case $ST in dry|drynp)   # the combined marker the full and big stages wait for
  if [ $fail != 0 ]; then echo "$ST failed $(date -Is)" > "$MK/dry.FAILED"
  elif [ -e "$MK/dry-java.OK" ] && [ -e "$MK/drynp.OK" ]; then echo "dry-java.OK and drynp.OK $(date -Is)" > "$MK/dry.OK"; fi;;
esac
echo "run_all $ST: fail=$fail"; exit $((fail > 0))
