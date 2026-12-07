#!/usr/bin/env bash
# test-ridreuse-v2.sh <sha12> (queue line ownvec-ridreuse-v2-test): proves, before the study line starts, that the probe v2 pipeline works end to end on the pinned build (research/ridreuse-v2-AMENDMENT-20261108.md):
#  1. syntax: bash -n of the two scripts and of the old test-ridreuse.sh (unchanged), compile(src, name, "exec") and pyflakes of the scorer, the scorer's --selftest (synthetic outputs: Q1 holds, Q1 fails on a
#     differing X0, Q2 fails on a stale hit, VOID on a wrong class directory or reader mode);
#  2. the pinned build <sha12> must exist (build-pinned.sh: one directory per SHA, made by the queue line ownvec-pinned-build-<sha12>); this test builds nothing in it;
#  3. run-ridreuse-v2.sh <sha12> smoke: the probe compiled against the pinned classes, the repo's TieredIndex.java byte-checked against the build record and found to contain settleFloor (#26), then every
#     variant (R0, X0a, X0b, M1, M2, M3 reader off; REAL reader on) on matrix `one` (n3000d32c, seed 11, about 50 s per variant, about 6 to 8 minutes in all), the scorer on that smoke result;
#  4. assertions on the smoke result: every variant has its output with the header `reader=` as intended and `oldrank1=own-score`; M1, M2 and M3 are caught (the probe can still fail); the report has a Verdicts
#     table. The smoke is NOT a result: whether X0a equals X0b, and whether the pinned build's counters are 0, are printed here and decided only by the registered run.
# Writes only under ~/build-scratch/own-vector-20261107/ridreuse-v2-<sha12>-smoke-<time>/ (small). Never by hand: the queue guard denies javac and java in a session shell.
set -euo pipefail
HERE=$(cd "$(dirname "$0")" && pwd); SRC=$(cd "$HERE/.." && pwd); STUDY=$(cd "$SRC/.." && pwd); BENCH=$(cd "$STUDY/../.." && pwd)
PIN12=${1:?usage: test-ridreuse-v2.sh <sha12>}
B=~/build-scratch/own-vector-20261107
SCORER=$BENCH/research/own-vector-ridreuse-v2-20261108.py
PY=(uv run --no-project python -I)
echo "=== test-ridreuse-v2.sh start $(date -Is) pinned=$PIN12 ==="
echo "=== 1/4 syntax and the scorer's selftest ==="
for f in run-ridreuse-v2.sh test-ridreuse-v2.sh test-ridreuse.sh pinned-env.sh; do bash -n "$HERE/$f" && echo "bash -n ok $f"; done
"${PY[@]}" -c "import sys; src = open(sys.argv[1]).read(); compile(src, sys.argv[1], 'exec'); print('compile ok', sys.argv[1])" "$SCORER"
uv run --no-project --with pyflakes python -m pyflakes "$SCORER"
echo "pyflakes ok"
"${PY[@]}" "$SCORER" --selftest
echo "=== 2/4 the pinned build ==="
[ -s "$B/harness-pinned-$PIN12/PINNED-SOURCES.txt" ] && [ -s "$B/harness-pinned-$PIN12/classes/com/humemai/vec/TieredIndex.class" ] || { echo "test-ridreuse-v2.sh: no pinned build $B/harness-pinned-$PIN12 (build-pinned.sh first)" >&2; exit 2; }
sed -n 1,6p "$B/harness-pinned-$PIN12/PINNED-SOURCES.txt" | cut -c1-200
echo "=== 3/4 run-ridreuse-v2.sh $PIN12 smoke ($(date -u +%FT%TZ)) ==="
LOG=$B/ridreuse-v2-smoke-$(date +%Y%m%d%H%M%S).log
rc=0
bash "$HERE/run-ridreuse-v2.sh" "$PIN12" smoke > "$LOG" 2>&1 || rc=$?
tail -40 "$LOG"
[ "$rc" = 0 ] || { echo "test-ridreuse-v2.sh: run-ridreuse-v2.sh smoke exited $rc, log $LOG" >&2; exit 1; }
echo "=== 4/4 assertions on the smoke result ==="
BASE=$(sed -n 's/^=== run-ridreuse-v2.sh start .* base=\(.*\) ===$/\1/p' "$LOG" | head -1)
[ -n "$BASE" ] && [ -d "$BASE/results" ] || { echo "test-ridreuse-v2.sh: no base directory in $LOG" >&2; exit 1; }
for V in R0 X0a X0b M1 M2 M3; do
  grep -q '^RidReuseProbe .* reader=off oldrank1=own-score ' "$BASE/results/$V.out" || { echo "test-ridreuse-v2.sh: $V header is not reader=off oldrank1=own-score" >&2; exit 1; }
  [ "$(grep -c '^RUN ' "$BASE/results/$V.out")" = 1 ] || { echo "test-ridreuse-v2.sh: $V has not exactly one RUN line" >&2; exit 1; }
done
grep -q '^RidReuseProbe .* reader=on oldrank1=own-score ' "$BASE/results/REAL.out" || { echo "test-ridreuse-v2.sh: REAL header is not reader=on" >&2; exit 1; }
grep -q '^\*\*T25\*\*: X0 passes in both runs: .*; M1 caught: True; M2 caught: True; M3 caught: True' "$BASE/ridreuse-v2-report.md" || { echo "test-ridreuse-v2.sh: the mutants are not all caught in the smoke" >&2; grep -n 'T25' "$BASE/ridreuse-v2-report.md" >&2; exit 1; }
grep -q '^| validity | VALID |' "$BASE/ridreuse-v2-report.md" || { echo "test-ridreuse-v2.sh: the smoke report is not VALID" >&2; exit 1; }
echo "smoke assertions ok; for the record (NOT a result):"
grep -E '^\*\*Q[12] |^Descriptive' "$BASE/ridreuse-v2-report.md" | cut -c1-300
echo "test-ridreuse-v2.sh: ALL OK $(date -Is) smoke directory $BASE"
