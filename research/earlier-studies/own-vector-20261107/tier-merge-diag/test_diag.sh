#!/usr/bin/env bash
# test_diag.sh: queue line ownvec-tier-merge-diag-test. Proves, before the run lines start, that the wrapper, the VOID checks of T30 and the scorer work end to end:
#  1. bash -n of the two shell files; compile(src, name, "exec") and pyflakes of the two Python files;
#  2. the scorer's --selftest (synthetic trace, tasks, GC log, frequency log, rule logic), --check-wrapper (arm table of run_diag.sh equals the scorer's) and --crosscheck
#     (the 16 long rows of the layout lane rescored with the scorer's own windows equal the draft's tables string for string and the digest's T18 ratios);
#  3. freqlog.py for about 1.5 s on the real sysfs (at least 8 samples, monotonic clock column);
#  4. (attempt 2: the smoke rows must show cpus 4 and cfg_buildThreads 3, one .waited.txt per run, and the JVM is pinned to 8-11 by the wrapper)
#     the wrapper in DIAG_SMOKE=1 mode (n=3000, 30 turns, 2 reps of d400, st2 and m0: a real build.sh, real JVMs, GC logs, traces, the foreign-load check and the sampler), then the
#     scorer on that smoke result with --smoke: 6 runs read, the registered VOID check on m0 fires (loop_bigMerges below 3 at this size), the report ends with the outcome number.
# The smoke result directories carry a time suffix and stay (small). Needs no dataset beyond the sift128 files the other groups use. Writes the .done marker through the queue runner.
set -euo pipefail
STUDY=~/repos/humemai/arcadedb-embedded-python/.notes/bench/repros/own-vector-20261107
BENCH=~/repos/humemai/arcadedb-embedded-python/.notes/bench
TDIR=$STUDY/tier-merge-diag
SCORER=$BENCH/research/own-vector-tier-merge-diag-20261108.py
B=~/build-scratch/own-vector-20261107
PY=(uv run --no-project python -I)
echo "test_diag.sh: start $(date -Is)"
echo "== 1. syntax"
bash -n "$TDIR/run_diag.sh" && bash -n "$TDIR/test_diag.sh"
for f in "$SCORER" "$TDIR/freqlog.py"; do
  "${PY[@]}" -c "import sys; src = open(sys.argv[1]).read(); compile(src, sys.argv[1], 'exec'); print('compile ok', sys.argv[1])" "$f"
done
uv run --no-project --with pyflakes python -m pyflakes "$SCORER" "$TDIR/freqlog.py"
echo "pyflakes ok"
echo "== 2. scorer selftest, wrapper table, crosscheck"
"${PY[@]}" "$SCORER" --selftest > "$B/tmd-selftest.out" 2>&1 || { cat "$B/tmd-selftest.out"; echo "test_diag.sh: scorer selftest failed" >&2; exit 1; }
tail -3 "$B/tmd-selftest.out"
"${PY[@]}" "$SCORER" --check-wrapper
"${PY[@]}" "$SCORER" --crosscheck | tee "$B/tmd-crosscheck.out"
grep -q '^crosscheck: 16 of 16 table rows .* 16 of 16 T18 ratios' "$B/tmd-crosscheck.out" || { echo "test_diag.sh: crosscheck is not 16 of 16" >&2; exit 1; }
echo "== 3. freqlog"
FD=$(mktemp -d "$B/tmd-freq-XXXXXX")
( sleep 1.5; touch "$FD/x.stop" ) &
"${PY[@]}" "$TDIR/freqlog.py" "$FD/x.csv" "$FD/x.stop" 30
wait
nl=$(grep -vc '^#' "$FD/x.csv" || true)
[ "$nl" -ge 8 ] || { echo "test_diag.sh: freqlog wrote only $nl samples in 1.5 s" >&2; exit 1; }
"${PY[@]}" -c "
import sys
t = [int(l.split(',')[0]) for l in open(sys.argv[1]) if not l.startswith('#')]
assert all(b > a for a, b in zip(t, t[1:])), 'the time column is not increasing'
print('freqlog ok: %d samples, mean period %.1f ms' % (len(t), (t[-1] - t[0]) / (len(t) - 1) / 1e6))" "$FD/x.csv"
echo "== 4. wrapper smoke"
SL=$B/tmd-smoke-$(date +%Y%m%d%H%M%S).log
DIAG_SMOKE=1 bash "$TDIR/run_diag.sh" > "$SL" 2>&1 || { tail -30 "$SL"; echo "test_diag.sh: the wrapper smoke failed, log $SL" >&2; exit 1; }
tail -4 "$SL"
RD=$(sed -n 's/^run_diag.sh: start .* results=\([^ ]*\) traces=.*/\1/p' "$SL" | head -1)
[ -n "$RD" ] && [ -s "$RD/mixed.jsonl" ] || { echo "test_diag.sh: no smoke result directory in $SL" >&2; exit 1; }
"${PY[@]}" "$SCORER" --smoke --results "$RD/mixed.jsonl" --tag own-vector-20261107-fix10me-smoke > "$RD/score.md"
"${PY[@]}" -c "
import json, sys
# mixed.jsonl starts with a header row (cmd header, written by Bench when it creates the file): the 6 smoke runs are the rows with cmd mixed
rows = [r for r in (json.loads(l) for l in open(sys.argv[1]) if l.strip()) if r.get('cmd') == 'mixed']
assert len(rows) == 6, len(rows)
bad = [(r['arm'], r['rep'], r['cpus'], r['cfg_buildThreads']) for r in rows if r['cpus'] != 4 or r['cfg_buildThreads'] != 3]
assert not bad, 'cpus must be 4 and cfg_buildThreads 3 in every smoke row: %s' % bad
print('smoke rows: cpus 4 and cfg_buildThreads 3 in all', len(rows))" "$RD/mixed.jsonl"
nw=$(ls "$B/tier-merge-diag${RD##*results-tier-merge-diag}"/*.waited.txt | wc -l)
[ "$nw" = 6 ] || { echo "test_diag.sh: $nw waited files, expected 6" >&2; exit 1; }
grep -q 'Traceback' "$RD/score.md" && { echo "test_diag.sh: scorer traceback" >&2; exit 1; }
nrun=$(grep -c '^| \(d400\|st2\|m0\) | [12] | \(ok\|VOID\|NOKEEPUP\)' "$RD/score.md" || true)
[ "$nrun" = 6 ] || { echo "test_diag.sh: the scorer table has $nrun smoke runs, expected 6 (see $RD/score.md)" >&2; exit 1; }
grep -q 'VOID m0 rep [12]: .*loop_bigMerges' "$RD/score.md" || { echo "test_diag.sh: the VOID check on loop_bigMerges did not fire for m0 (see $RD/score.md)" >&2; exit 1; }
grep -q 'Outcome number' "$RD/score.md" || { echo "test_diag.sh: no outcome number in $RD/score.md" >&2; exit 1; }
echo "smoke score (first runs):"
grep '^| \(d400\|st2\|m0\) | [12] |' "$RD/score.md" | cut -c1-220
ls "$RD/../tier-merge-diag${RD##*results-tier-merge-diag}" | head -30
echo "test_diag.sh: done $(date -Is) smoke results $RD, score $RD/score.md"
