#!/usr/bin/env bash
# REMOVE WHEN: the exact-vs-graph-agent-memory-20261101 study is reported or dropped. dry.sh: the UNTIMED dry run (no timed claim), started by release.sh through its MEASURE-QUEUE line (quiet_build). WRITTEN 2026-11-01, NOT RUN.
# Cores 14,15, NIGHT_DRY=1 (no gates), a throwaway lock. Part 1: a tiny world (unit n2000: 2000 preloaded vectors, 50 set queries, 1500 turns, explicit build every 500 turns) prepared in its own BASE and run through the REAL run_ab.sh and score.py
# on BOTH wheels (rounds 0..1, arms G X Z): every arm must print CHECK ok. Part 2 (only when the real prep exists): the real databases, a probe of 12 turns of G and X per unit and package (T_OVERRIDE=12): validates the copied/built databases and
# prints the per-row cost of the SQL scan (x_us_per_row) that the README estimate rests on. Outputs: dry-<pkg>/ (part 1), probe/ (part 2), dry.log.
H=$(cd "$(dirname "$0")" && pwd)
. "$H/env.sh" || exit 1
DB=$HOME/build-scratch/exact-vs-graph-20261106-rel-dry; REAL=$HOME/build-scratch/exact-vs-graph-20261106-rel
[ -n "$HOME" ] && case $DB in "$HOME"/build-scratch/exact-vs-graph-20261106-rel-dry) rm -rf "${DB:?}" && mkdir -p "$DB" ;; *) exit 2 ;; esac
( cd "$H" && sha256sum -c --quiet SHA256SUMS ) || { echo "dry: a pinned file differs from SHA256SUMS (run_ab.sh would stop at once); not starting"; exit 1; }   # 2026-11-06: fail fast, the first release gate ran 80 s into run_ab.sh's own refusal
rm -rf "$H/dry-native" "$H/dry-jvm" "$H/probe"; mkdir -p "$H/probe"
for i in $(seq 1 300); do python3 -I "$H/../../tools/timed_idle.py" --own $$ > /dev/null 2>&1; [ $? = 1 ] || break; sleep 3; done
echo "$(date +%T) dry run starts (idle wait $((i * 3)) s at most)"
unset PREP WORK
export CPUS=14,15 NIGHT_DRY=1 NIGHT_LOCK=$HOME/build-scratch/exact-vs-graph-dry.lock NIGHT_DEADLINE=$(( $(date +%s) + 7200 ))
( export BASE=$DB PREP_CPUS=14,15 UNITS=n2000; bash "$H/prep.sh" 2000 1500 50 ) || { echo "dry: tiny prep failed"; exit 1; }
for pk in native jvm; do
  if [ $pk = native ]; then W=$NATIVE_WHEEL; else W=$JVM_WHEEL; fi
  ( export BASE=$DB UNITS=n2000 UNITS_ONLY=n2000 SMOKE_T=1500 AM_M=500 NROUNDS=1 MAXR=1 NROUNDS_N100000=1 MAXR_N100000=1 WHEELFILE=$W OUT=$H/dry-$pk; bash "$H/run_ab.sh" ) > "$H/dry-$pk.log" 2>&1
  rcab=$?; echo "$(date +%T) dry $pk: run_ab rc $rcab"; tail -n 3 "$H/dry-$pk.log"   # 2026-11-06: rc taken before the echo ($(date) inside the echo had reset $? to 0 and hid a refusal)
  [ "$rcab" = 0 ] && grep -a -q '^ALLDONE' "$H/dry-$pk.log" || { echo "dry: run_ab failed or did not reach ALLDONE on $pk"; exit 1; }
done
if [ -s "$REAL/prep/prep.txt" ]; then
  for pk in native jvm; do
    if [ $pk = native ]; then W=$NATIVE_WHEEL; else W=$JVM_WHEEL; fi
    for u in n10000 n30000 n100000; do for a in G X; do
      ( unset BASE; export WHEELFILE=$W T_OVERRIDE=12 NAME=evg-probe-$pk-$u-$a; bash "$H/run_one.sh" $u $a ) > "$H/probe/$pk.$u.$a.txt" 2>&1
      echo "$(date +%T) probe $pk $u $a rc $?: $(grep -a -m1 '^SUMMARY' "$H/probe/$pk.$u.$a.txt" | cut -c1-200)"
    done; done
  done
else echo "probe skipped: $REAL/prep/prep.txt missing (queue exact-graph-prep first)"; fi
echo "dry.sh finished $(date +%T)"
