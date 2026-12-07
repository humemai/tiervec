#!/usr/bin/env bash
# REMOVE WHEN: humemai/tiervec#105 (the fixed-order lane sum of the JVM graph kernels, closes #104) is merged or closed and the numbers are in it (README.md in this folder).
# run_ab.sh (timed): the cost of the fixed-order lane sum. A = tiervec 70d5dee6c3 (0.1.0 code, reduceLanes(ADD) in VKern), B = b36c9ce1de (head of PR 105, the lane sum of VKern.dot/l2/dotQ8 in a fixed order), Z = A again (the A/A control).
# Two JVM families (separate gating families, never pooled): j25 = JDK 25.0.5, j21 = JDK 21.0.12. Two workloads per family: micro (VKernMicro: ns per call of VKern.dot, l2, dotQ8 at n = 768 and 128 after a long warm-up, one JVM per run)
# and bench (BenchMain: GraphTest.bench(20000, 1), single-thread search p50/p99/recall at ef 20 to 400, build seconds). Rules: README.md (written before any run).
# One UNIT = one workload of one family of one round, all three arms, under ONE hold of the shared timed lock (night_lib.sh night_take/night_release); night_arm_gate (night_lib.sh) runs before every timed arm: night_gate, then the arms after
# the first wait until the package is within 2 C of the first arm's start temperature (at most NIGHT_COOL_CAP_S, default 120 s). Arm order inside a unit: the arm string ABZ rotated by (k/2) positions and REVERSED on odd rounds (ABBA over blocks of rounds).
# Round 0 is dropped by ab.py (warm-up of the machine) but it runs every check: a round-0 arm without its CHECK ok ends the study (exit 2).
# Untimed prep (prep.sh: worktrees, javac, class identity) runs once at the first start, under the lock, on the study cores; every later start re-hashes the class directories and refuses (exit 1) when one changed.
# Stop rule (score.py): rounds 0..NROUNDS (default 12), then +2 rounds at a time while score.py reports WEAK (exit 3), at most round MAXR (default 22). No round is added because a result looks close.
# Deadline: no unit starts after $NIGHT_DEADLINE (the queue's; by hand without one: now + 12 h); a unit that cannot finish by DEADLINE + 30 min is deleted whole and the script exits 75; at every start a unit with only some of its runs finished is deleted too.
# Exit 0 = ALLDONE (ab-score.md says whether it is reportable, weak or invalid), 75 = paused (start again to resume), 1 = refused (a pinned file or a class directory changed, or 3 runs in a row without CHECK ok, or score.py crashed), 2 = prep failed or a round-0 arm failed its checks.
# Env: OUT (default ab, relative to this folder), NROUNDS, MAXR (a given NROUNDS also caps the top-up unless MAXR is given: dry runs), CPUS (default 6,7; dry runs 14,15), FAMS, WLS, NIGHT_DRY=1 (no gates, no cool-down), NIGHT_LOCK (dry runs: a throwaway),
#      VM_WARM / VM_BLOCKS / VM_B768 / VM_B128 (dry runs: smaller), PREP (a replacement for prep.sh: self-test only), W (build directory: self-test only).
set -u
H=$(cd "$(dirname "$0")" && pwd); . "$H/env.sh" || exit 1; . "$H/../laptop-night-queue-20261022/night_lib.sh"
export NIGHT_DEADLINE=${NIGHT_DEADLINE:-$(( $(date +%s) + 43200 ))}
N=${NROUNDS:-12}; MAX=${MAXR:-${NROUNDS:-22}}; [ "$MAX" -lt "$N" ] && MAX=$N
CPUS=${CPUS:-6,7}; T0=${CPUS%,*}; T1=${CPUS#*,}; export CPUS
O=${OUT:-ab}; case $O in /*) ;; *) O=$H/$O;; esac; D=$O/ab; mkdir -p "$D" "$W"
( cd "$H" && nice -n 19 grep -v ' README.md$' SHA256SUMS | nice -n 19 sha256sum -c --quiet - ) || { echo "pinned file changed: stop"; exit 1; }
ensure_prep() {
  if [ -s "$W/ident.env" ] && verify_ident; then return 0; fi
  night_take || { echo "$(date +%T) deadline before the prep"; exit 75; }
  echo "$(date +%T) prep (untimed, lock held, cores $CPUS)"
  bash "${PREP:-$H/prep.sh}" > "$W/prep.log" 2>&1; local rc=$?
  night_release
  [ $rc = 0 ] || { echo "prep failed (rc $rc, see $W/prep.log):"; tail -n 20 "$W/prep.log"; exit 2; }
  verify_ident || { echo "prep ran but the class directories do not match ident.env"; exit 2; }
  echo "$(date +%T) $(tail -n 1 "$W/prep.log")"
}
ensure_prep
verify_ident || { echo "a class directory changed since prep: stop"; exit 1; }
. "$W/ident.env"
cp "$W/ident.env" "$O/ident.env"
{ printf 'A,Z = tiervec %s (VKern.class sha256 %s, classes tree %s)\nB = tiervec %s (VKern.class sha256 %s, classes tree %s)\nharness classes tree %s (GraphTest, GraphT, VKernMicro, BenchMain; the same directory in every arm)\n' \
    "$SHA_A" "$VKERN_SHA_A" "$TREE_SHA_A" "$SHA_B" "$VKERN_SHA_B" "$TREE_SHA_B" "$HARN_SHA"
  printf 'families: %s ; workloads: %s ; JVM flags -Xms1g -Xmx1g --add-modules jdk.incubator.vector, default collector and compiler settings, taskset cores %s, nice 0\n' "$(for f in $FAMS; do printf '%s=%s ' "$f" "$(grep -m1 '^JAVA_VERSION=' "$(fam_jdk "$f")/release")"; done)" "$WLS" "$CPUS"
  printf 'micro: warm %s rotations x 10000 calls per cell, %s blocks, block calls %s (n=768) %s (n=128); bench: bench(20000, 1)\n' "$VM_WARM" "$VM_BLOCKS" "$VM_B768" "$VM_B128"
  printf '%s; %s; rounds %s cap %s; deadline %s; started %s\n' "$(uname -r)" "$(grep -m1 'model name' /proc/cpuinfo)" "$N" "$MAX" "$(date -d @"$NIGHT_DEADLINE" '+%F %T')" "$(date '+%F %T')"
  cat "$H/SHA256SUMS"; } > "$O/arms.txt"
thr() { local a b; a=$(cat /sys/devices/system/cpu/cpu$T0/thermal_throttle/core_throttle_total_time_ms 2> /dev/null || echo 0); b=$(cat /sys/devices/system/cpu/cpu$T1/thermal_throttle/core_throttle_total_time_ms 2> /dev/null || echo 0); echo $(( a + b )); }
temp() { night_temp_c || echo 0; }   # by thermal-zone TYPE (night_lib.sh)
arms_of() { echo ABZ; }
perm() { local a=$1 k=$2 s r; s=$(( (k / 2) % ${#a} )); r="${a:s}${a:0:s}"; [ $((k % 2)) = 1 ] && r=$(printf '%s' "$r" | rev); echo "$r"; }
timed_done() { local fam=$1 wl=$2 k=$3 a n=0 t=0; for a in $(arms_of | grep -o .); do t=$((t + 1)); [ -s "$D/$fam.$wl.$a.$k.txt" ] && [ -s "$D/$fam.$wl.$a.$k.meta" ] && n=$((n + 1)); done; [ "$n" = "$t" ]; }
drop_unit() { local fam=$1 wl=$2 k=$3 a; for a in $(arms_of | grep -o .); do rm -f "${D:?}/$fam.$wl.$a.$k".{txt,meta,stderr}; done; }
sweep() { local f p fam wl k; for f in "$D"/*.txt "$D"/*.meta; do [ -e "$f" ] || continue; p=$(basename "${f%.*}"); fam=${p%%.*}; k=${p##*.}; wl=${p#*.}; wl=${wl%%.*}
  timed_done "$fam" "$wl" "$k" || { echo "$(date +%T) unit $fam $wl round $k incomplete from an earlier start: deleted"; drop_unit "$fam" "$wl" "$k"; }; done; }
last_round() { local f k m=-1 p; for f in "$D"/*.meta; do [ -e "$f" ] || continue; p=$(basename "${f%.meta}"); k=${p##*.}; [ "$k" -gt "$m" ] && m=$k; done; echo "$m"; }
analyse() { # score.py: ab.py figures, ab-score.md, ab.txt, weak.txt; under the lock when it is free (the queue may be timing), at low priority
  if night_take; then nice -n 19 python3 -I "$H/score.py" "$O" > "$O/score.out" 2>&1; SCORE_RC=$?; night_release; else nice -n 19 python3 -I "$H/score.py" "$O" > "$O/score.out" 2>&1; SCORE_RC=$?; fi; }
FAILS=0; SCORE_RC=0
timed() { # fam wl arm k: 0 done, 1 night_arm_gate gave up (drop the unit); exits 1 after three runs in a row without CHECK ok
  local fam=$1 wl=$2 arm=$3 k=$4 f=$D/$1.$2.$3.$4 t0 p0 m0
  [ -s "$f.txt" ] && [ -s "$f.meta" ] && return 0
  night_arm_gate || return 1
  p0=$(temp); m0=$(thr); t0=$(date +%s.%N)
  bash "$H/run_one.sh" "$fam" "$wl" "$arm" "$f" > /dev/null 2>&1
  echo "{\"t0\": $t0, \"t1\": $(date +%s.%N), \"pkg_c\": $p0, \"throttle_ms\": $(( $(thr) - m0 )), \"ncores\": 2}" > "$f.meta"
  if grep -a -q "^CHECK ok vkern-$wl\$" "$f.txt" 2> /dev/null; then FAILS=0; else FAILS=$((FAILS + 1)); echo "$(date +%T) $fam $wl $arm round $k: no CHECK ok ($FAILS in a row; see $f.txt)"; fi
  echo "$(date +%T) $fam $wl $arm round $k done: $(grep -a -m1 -E '^(MICRO kernel=dot n=768|  BENCH n=20000 ef=100 )' "$f.txt" | cut -c1-100)"
  [ "$FAILS" -ge 3 ] && { echo "3 runs in a row without CHECK ok: stop; outputs in $D"; night_release; exit 1; }
  return 0; }
unit() { # fam wl k
  local fam=$1 wl=$2 k=$3 a rc
  timed_done "$fam" "$wl" "$k" && return 0
  night_take || { echo "$(date +%T) deadline: $fam $wl round $k not started"; analyse; exit 75; }
  for a in $(perm "$(arms_of)" "$k" | grep -o .); do
    timed "$fam" "$wl" "$a" "$k"; rc=$?
    [ $rc = 0 ] && continue
    night_release; drop_unit "$fam" "$wl" "$k"
    echo "$(date +%T) $fam $wl round $k dropped (deadline + 30 min)"
    analyse; exit 75
  done
  night_release
  if [ "$k" = 0 ]; then for a in $(arms_of | grep -o .); do grep -a -q "^CHECK ok vkern-$wl\$" "$D/$fam.$wl.$a.0.txt" || { echo "$(date +%T) round 0 failed its checks ($fam $wl $a): see $D/$fam.$wl.$a.0.txt"; exit 2; }; done; fi; }
round() { local f w; for f in $FAMS; do for w in $WLS; do unit "$f" "$w" "$1"; done; done; }
sweep
for k in $(seq 0 "$N"); do round "$k"; done
while :; do
  analyse; { [ $SCORE_RC = 0 ] || [ $SCORE_RC = 4 ]; } && break
  [ $SCORE_RC = 3 ] || { echo "score.py failed (rc $SCORE_RC): see $O/score.out"; exit 1; }
  a=$(last_round); [ "$a" -ge "$MAX" ] && break
  for k in $((a + 1)) $((a + 2)); do [ "$k" -le "$MAX" ] && round "$k"; done
done
echo "rounds 0..$(last_round); score.py rc $SCORE_RC (0 reportable, 3 weak at the cap, 4 invalid); weak list ($O/weak.txt):"; cat "$O/weak.txt"; tail -n 14 "$O/ab-score.md"; echo ALLDONE
