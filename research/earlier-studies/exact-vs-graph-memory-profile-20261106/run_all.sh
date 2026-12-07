#!/usr/bin/env bash
# REMOVE WHEN: the exact-vs-graph-memory-profile-20261106 study is reported or dropped. run_all.sh STAGE: one stage of the matrix, resumable (a cell whose run.txt has `CHECK ok` is skipped). Stages (README "Matrix"):
#   dry     N 1000, dims 768 and 1536, 1 rep, both packages            (plumbing; writes $BASE/markers/dry.OK or dry.FAILED)
#   main768 dim 768, N 1000 3000 10000 30000 100000 300000, 3 reps, both packages
#   d1536   dim 1536, N 1000 10000 100000 300000, 3 reps, both packages
#   m1      dim 768, N 999000 (the 1M cell has 999,000 base rows), 3 reps, both packages, heap 8g
# Order inside a rep: for pkg, dim, N: build G, build X, then the query processes in a rotated order of G X Z (Z = a second process on the same G database: the A/A), then the databases are deleted (disk). Layout: $OUT/r<rep>/<pkg>-d<dim>-n<N>/<mode>-<arm>/.
# Every stage but dry needs $BASE/markers/dry.OK (else exit 3 and the line is marked failed, nothing waits). Writes $BASE/markers/<stage>.OK when every cell passed, <stage>.FAILED otherwise.
set -u
H=$(cd "$(dirname "$0")" && pwd); . "$H/env.sh" || exit 1
ST=${1:?usage: run_all.sh dry|main768|d1536|m1}; MK=$BASE/markers; mkdir -p "$MK"
case $ST in
  dry) NS="1000"; DIMS="768 1536"; REPS=1;;
  main768) NS="1000 3000 10000 30000 100000 300000"; DIMS="768"; REPS=3;;
  d1536) NS="1000 10000 100000 300000"; DIMS="1536"; REPS=3;;
  m1) NS="999000"; DIMS="768"; REPS=3;;
  *) echo "bad stage $ST" >&2; exit 2;;
esac
[ "$ST" != dry ] && [ ! -e "$MK/dry.OK" ] && { echo "run_all.sh: $MK/dry.OK missing: the dry run did not pass, not starting $ST" >&2; exit 3; }
OUT=$H/out-$ST; mkdir -p "$OUT"; rm -f "$MK/$ST.OK" "$MK/$ST.FAILED"
{ date -Is; uname -a; lscpu | grep -E 'Model name|Thread|Core|Socket'; free -m | head -2; df -h "$BASE" | tail -1; echo "load: $(cat /proc/loadavg)"; echo "swap: $(grep -E 'SwapTotal|SwapFree' /proc/meminfo | tr '\n' ' ')"; } > "$OUT/host.txt"
rot=("G X Z" "X Z G" "Z G X"); fail=0
for rep in $(seq 1 "$REPS"); do for pkg in native jvm; do for dim in $DIMS; do for N in $NS; do
  c="$OUT/r$rep/$pkg-d$dim-n$N"; DBG=$BASE/db/$pkg-d$dim-n$N-r$rep-G; DBX=$BASE/db/$pkg-d$dim-n$N-r$rep-X
  run() { # MODE ARM DB
    local d="$c/$1-$2"; grep -a -q '^CHECK ok' "$d/run.txt" 2>/dev/null && return 0
    rm -rf "$d"; "$H/run_cell.sh" "$pkg" "$1" "$N" "$dim" "${2/Z/G}" "$3" "$d"; local rc=$?
    echo "$(date +%T) rep $rep $pkg d$dim n$N $1 $2 rc $rc"
    if [ $rc != 0 ] || ! grep -a -q '^CHECK ok' "$d/run.txt"; then fail=$((fail+1)); echo "cell failed: $d (stderr tail: $(tail -n 2 "$d/run.err" 2>/dev/null | tr '\n' ' '))"; return 1; fi; }
  mkdir -p "$BASE/db" "$c"
  run build G "$DBG" && run build X "$DBX" || { rm -rf "${DBG:?}" "${DBX:?}"; continue; }
  for a in ${rot[$(( (rep - 1) % 3 ))]}; do case $a in X) run query X "$DBX";; *) run query "$a" "$DBG";; esac; done
  rm -rf "${DBG:?}" "${DBX:?}"
done; done; done; done
if [ $fail = 0 ]; then echo "$ST ok $(date -Is)" > "$MK/$ST.OK"; else echo "$ST: $fail cells failed $(date -Is)" > "$MK/$ST.FAILED"; fi
echo "run_all $ST: fail=$fail"; exit $((fail > 0))
