#!/usr/bin/env bash
# REMOVE WHEN: the exact-vs-graph-agent-memory-20261101 study is reported or dropped. run_one.sh UNIT ARM: ONE fresh process of am_exact.py run (uv run --no-project, the wheel of WHEELFILE) on a COPY of the prebuilt database, pinned to $CPUS (default 6,7).
# Never times by itself: run_ab.sh (night_take lock, night_arm_gate) is the only caller on 6,7 and exports CS_FROM_RUN_AB=1; on 6,7 this script refuses without it (exit 4). Env: CPUS, NAME, SMOKE_T (unit n2000 only), T_OVERRIDE (probes), env.sh. stdout = INFO / RESULT / SUMMARY / CHECK lines.
# MODE: this file must stay executable (chmod +x): the 2026-11-01 incident of the old study was a rewrite that dropped the mode bit. run_ab.sh checks it.
set -u
H=$(cd "$(dirname "$0")" && pwd); . "$H/env.sh" || exit 1; UNIT=$1; ARM=$2; CPUS=${CPUS:-6,7}
[ "$CPUS" = 6,7 ] && [ -z "${CS_FROM_RUN_AB:-}" ] && { echo "run_one.sh: cores 6,7 only through run_ab.sh (shared timed lock, night_take): refusing" >&2; exit 4; }
[ -s "$PREP/prep.txt" ] || { echo "run_one.sh: $PREP is not prepared (prep.sh)" >&2; exit 3; }
V=$(variant_of "$ARM"); SRC=$PREP/db/$UNIT-$V; [ -d "$SRC" ] || { echo "run_one.sh: $SRC missing" >&2; exit 3; }
NAME=${NAME:-am-$$}; DST=$WORK/$NAME; mkdir -p "$WORK" || exit 1
case $DST in "$WORK"/?*) ;; *) echo "run_one.sh: bad copy path" >&2; exit 2;; esac
rm -rf "${DST:?}" && taskset -c "$CPUS" cp -a "$SRC" "$DST" || { echo "run_one.sh: copy failed" >&2; exit 3; }
export AM_PREP=$PREP/data AM_T=$(turns_of "$UNIT")
env -u ARCADEDB_NATIVE_LIB -u ARCADEDB_BACKEND -u ARCADEDB_JVM_ARGS -u ARCADEDB_NATIVE_ISOLATE_ARGS -u PYTHONPATH ARCADEDB_VECTOR_PROVIDER=native \
  taskset -c "$CPUS" nice -n 0 "${UVRUN[@]}" "$H/am_exact.py" run "$UNIT" "$ARM" "$DST" 2>&1 < /dev/null \
  | grep -a -E "^(RESULT|CHECK|INFO |SUMMARY)|^Traceback|^[A-Za-z.]*(Error|Exception)|^\s+File|AssertionError" | cut -c1-900
rc=${PIPESTATUS[0]}
rm -rf "${DST:?}"
exit "$rc"
