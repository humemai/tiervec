#!/usr/bin/env bash
# REMOVE WHEN: the exact-vs-graph-agent-memory-20261101 study is reported or dropped.
# run_ab.sh (TIMED, laptop cores 6,7; WRITTEN 2026-11-01, NOT RUN): the agent-memory workload (1 insert + 4 queries per turn, read-your-writes check) with arms G (graph, explicit idle builds), X (exact SQL scan, no index), Z (= G, A/A) at n10000, n30000, n100000, on the package of WHEELFILE (one OUT per package).
# Protocol = ../agent-memory-20261028/run_ab.sh (night_lib gates): ONE UNIT-ROUND = every arm of the unit once, one fresh process each, under ONE hold of the shared timed lock (night_take / night_release); night_arm_gate before every run;
# arms run in a rotated order (rotated by (round / 2) places, reversed on odd rounds); the pairs (G -> X, G -> Z) are formed afterwards from the runs of the same unit and round (score.py); round 0 is dropped by ab.py (warm-up); tools/ab.py --noise.
# Rounds PER UNIT (env.sh rounds_of / cap_of): n10000 and n30000 rounds 0..10, n100000 rounds 0..4; a weak unit gets +2 rounds at a time up to its cap (16 / 8). No unit-round starts after $NIGHT_DEADLINE; one that cannot finish is deleted whole and the script exits 75; at every start an incomplete unit-round is deleted.
# Exit 0 = ALLDONE (ab-score.md says whether a unit is weak at its cap), 75 = paused, 1 = refused (pins changed, 3 runs in a row without CHECK ok, score.py crashed).
# Env: OUT (default ab), CPUS (default 6,7; dry runs elsewhere), NIGHT_DRY=1, NIGHT_LOCK (dry runs), UNITS_ONLY="n10000" (a subset), NROUNDS NROUNDS_N100000 MAXR MAXR_N100000, WHEELFILE, env.sh.
set -u
H=$(cd "$(dirname "$0")" && pwd); . "$H/env.sh" || exit 1; . "$H/../laptop-night-queue-20261022/night_lib.sh"
export NIGHT_DEADLINE=${NIGHT_DEADLINE:-$(( $(date +%s) + 43200 ))}
CPUS=${CPUS:-6,7}; T0=${CPUS%,*}; T1=${CPUS#*,}; export CPUS; export CS_FROM_RUN_AB=1
O=${OUT:-ab}; case $O in /*) ;; *) O=$H/$O;; esac; D=$O/ab; mkdir -p "$D"
[ -x "$H/run_one.sh" ] || { echo "run_one.sh is not executable: stop"; exit 1; }
# ---- pins: the code, the wheel, the data and the prebuilt databases must be the ones that were prepared ----
( cd "$H" && nice -n 19 sha256sum -c --quiet SHA256SUMS ) || { echo "pinned file changed: stop"; exit 1; }
[ "$(sha256sum < "$WHEELFILE" | cut -d' ' -f1)" = "$WANT_SHA" ] || { echo "wheel sha256 differs from the pin of the matched pair: stop"; exit 1; }
[ -s "$PREP/prep.txt" ] && [ -s "$PREP/db.pins" ] && [ -s "$PREP/data.sha256" ] || { echo "$PREP is not prepared (prep.sh): stop"; exit 1; }
( cd "$PREP/data" && nice -n 19 sha256sum -c --quiet "$PREP/data.sha256" ) || { echo "data files changed: stop"; exit 1; }
[ "$( cd "$PREP/db" && find . -type f ! -name '*.lck' -printf '%P %s\n' | LC_ALL=C sort )" = "$(cat "$PREP/db.pins")" ] || { echo "database files differ from db.pins: stop"; exit 1; }
ID="pkg $PKG wheel $WHEEL $(sha256sum < "$WHEELFILE") engine $ENGINE_BUILD py $PY $(cat "$PREP/prep.txt" | tr '\n' ' ') $(sha256sum < "$PREP/db.pins") $(sha256sum < "$PREP/data.sha256") turns $(for u in $UNITS; do printf '%s=%s ' "$u" "$(turns_of "$u")"; done) M $AM_M"
if [ -s "$O/pins.txt" ] && [ "$(cat "$O/pins.txt")" != "$ID" ]; then echo "$O was started on other pins: stop (use another OUT)"; exit 1; fi
echo "$ID" > "$O/pins.txt"
printf 'package %s (%s), wheel %s, engine build %s, file %s (python %s, uv run --no-project); units %s; arms: %s\nQPT %s EF %s POLL %s HEAP %s M %s\ncpus %s; %s; %s; rounds %s cap %s; deadline %s; started %s\n' \
  "$PKG" "$([ "$PKG" = jvm ] && echo arcadedb-jvm || echo arcadedb)" "$WHEEL" "$ENGINE_BUILD" "$WHEELFILE" "$PY" "${UNITS_ONLY:-$UNITS}" "$(arms_of n10000)" "$AM_QPT" "$AM_EF" "$AM_POLL" "$AM_HEAP" "$AM_M" "$CPUS" "$(uname -r)" "$(grep -m1 'model name' /proc/cpuinfo)" \
  "$(for u in ${UNITS_ONLY:-$UNITS}; do printf '%s:%s ' "$u" "$(rounds_of "$u")"; done)" "$(for u in ${UNITS_ONLY:-$UNITS}; do printf '%s:%s ' "$u" "$(cap_of "$u")"; done)" "$(date -d @"$NIGHT_DEADLINE" '+%F %T')" "$(date '+%F %T')" > "$O/arms.txt"
cat "$H/SHA256SUMS" >> "$O/arms.txt"; cat "$PREP/prep.txt" >> "$O/arms.txt"
thr() { echo $(( $(cat /sys/devices/system/cpu/cpu$T0/thermal_throttle/core_throttle_total_time_ms) + $(cat /sys/devices/system/cpu/cpu$T1/thermal_throttle/core_throttle_total_time_ms) )); }
temp() { night_temp_c || echo 0; }
KINDS="${UNITS_ONLY:-$UNITS}"
perm() { local k=$1; shift; local a=("$@") n=$# s i r=() rr=(); s=$(( (k / 2) % n )); for ((i = 0; i < n; i++)); do r+=("${a[$(( (i + s) % n ))]}"); done
  if [ $((k % 2)) = 1 ]; then for ((i = n - 1; i >= 0; i--)); do rr+=("${r[$i]}"); done; r=("${rr[@]}"); fi; echo "${r[@]}"; }
timed_done() { local u=$1 k=$2 s n=0 t=0; for s in $(arms_of "$u"); do t=$((t + 1)); [ -s "$D/$u.$s.$k.txt" ] && [ -s "$D/$u.$s.$k.meta" ] && n=$((n + 1)); done; [ "$n" = "$t" ]; }
drop_unit() { local u=$1 k=$2 s; for s in $(arms_of "$u"); do rm -f "${D:?}/$u.$s.$k.txt" "${D:?}/$u.$s.$k.meta"; done; }
sweep() { local f p u k; for f in "$D"/*.txt "$D"/*.meta; do [ -e "$f" ] || continue; p=$(basename "${f%.*}"); u=${p%%.*}; k=${p##*.}
  timed_done "$u" "$k" || { echo "$(date +%T) unit $u round $k incomplete from an earlier start: deleted"; drop_unit "$u" "$k"; }; done; }
last_round_of() { local u=$1 f k m=-1 p; for f in "$D/$u".*.meta; do [ -e "$f" ] || continue; p=$(basename "${f%.meta}"); k=${p##*.}; [ "$k" -gt "$m" ] && m=$k; done; echo "$m"; }
analyse() { if night_take; then nice -n 19 uv run --no-project python -I "$H/score.py" "$O" > "$O/score.out" 2>&1; SCORE_RC=$?; night_release; else nice -n 19 uv run --no-project python -I "$H/score.py" "$O" > "$O/score.out" 2>&1; SCORE_RC=$?; fi; }
FAILS=0; SCORE_RC=0
timed() { # unit arm k: 0 done, 1 night_arm_gate gave up (drop the unit-round); exits 1 after three runs in a row without CHECK ok
  local u=$1 s=$2 k=$3 f=$D/$1.$2.$3 t0 p0 m0
  [ -s "$f.txt" ] && [ -s "$f.meta" ] && { night_arm_ref_from_meta "$f.meta"; return 0; }
  night_arm_gate || return 1
  p0=$(temp); m0=$(thr); t0=$(date +%s.%N)
  NAME=nightq-evg-$u-$s-$k "$H/run_one.sh" "$u" "$s" > "$f.txt" 2>&1
  echo "{\"t0\": $t0, \"t1\": $(date +%s.%N), \"pkg_c\": $p0, \"throttle_ms\": $(( $(thr) - m0 ))}" > "$f.meta"
  if grep -a -q "^CHECK ok $u.$s\$" "$f.txt"; then FAILS=0; else FAILS=$((FAILS + 1)); echo "$(date +%T) $u.$s round $k: no CHECK ok ($FAILS in a row; see $f.txt)"; fi
  echo "$(date +%T) $u.$s round $k done"
  [ "$FAILS" -ge 3 ] && { echo "3 runs in a row without CHECK ok: stop; outputs in $D"; night_release; exit 1; }
  return 0; }
unit() { # unit k
  local u=$1 k=$2 s
  timed_done "$u" "$k" && return 0
  night_take || { echo "$(date +%T) deadline: $u round $k not started"; analyse; exit 75; }
  for s in $(perm "$k" $(arms_of "$u")); do
    timed "$u" "$s" "$k" || { night_release; drop_unit "$u" "$k"; echo "$(date +%T) $u round $k dropped (deadline + 30 min)"; analyse; exit 75; }
  done
  night_release
  if [ "$k" = 0 ]; then for s in $(arms_of "$u"); do grep -a -q "^CHECK ok $u.$s\$" "$D/$u.$s.0.txt" || { echo "$(date +%T) round 0 failed its checks ($u.$s)"; exit 2; }; done; fi; }
round() { local u; for u in $KINDS; do [ "$1" -le "$(rounds_of "$u")" ] && unit "$u" "$1"; done; return 0; }
NMAX=0; for u in $KINDS; do r=$(rounds_of "$u"); [ "$r" -gt "$NMAX" ] && NMAX=$r; done
sweep
for k in $(seq 0 "$NMAX"); do round "$k"; done
while :; do
  analyse; [ $SCORE_RC = 0 ] && break
  [ $SCORE_RC = 3 ] || { echo "score.py failed (rc $SCORE_RC): see $O/score.out"; exit 1; }
  prog=0
  for u in $(awk '{print $1}' "$O/weak.txt" | sort -u); do
    case " $KINDS " in *" $u "*) ;; *) continue;; esac     # weak lines start with the unit; a line about failed runs starts with "(all)" and is skipped
    a=$(last_round_of "$u"); for k in $((a + 1)) $((a + 2)); do [ "$k" -le "$(cap_of "$u")" ] && { unit "$u" "$k"; prog=1; }; done
  done
  [ $prog = 1 ] || break
done
echo "weak list ($O/weak.txt):"; cat "$O/weak.txt"; grep -E "^==|clean pairs|VERDICT|median" "$O/ab.txt" | head -150; echo ALLDONE
