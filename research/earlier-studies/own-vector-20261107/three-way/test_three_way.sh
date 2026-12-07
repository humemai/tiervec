#!/usr/bin/env bash
# test_three_way.sh: queue line ownvec-three-way-test. Proves, before the run lines start, that the wrapper, the VOID checks of T40 and the scorer work end to end:
#  1. bash -n of the two shell files; compile(src, name, "exec") and pyflakes of the scorer and the section generator;
#  2. the scorer's --selftest (synthetic studies: clean outcome 1, one VOID reason per T40 rule, behind, parity, T43 miss, guards, top-up, smoke shape, two batches), --check-wrapper (the arm table of
#     run_three_way.sh equals the scorer's, tag, sweep, pin and quiet bar present) and --crosscheck (the 32 table rows of the DRAFT reproduced string for string from the existing rows);
#  3. the wrapper's refusals (unknown dataset, extra argument, THREEWAY_ARMS outside the smoke), none of which touches a directory;
#  4. the wrapper in THREEWAY_SMOKE=1 mode: sift128, n=3000, nq=50, 2 repetitions of 2 arms (tier: recall T1-100 and mixed T-100; jvector: recall JV-100 and mixed JV-100), so 8 real JVMs through
#     run-pinned.sh with the pin to 8-11, the wait-for-quiet, GC logs and stderr logs. It builds the pinned directory of the SHA if it does not exist (build-pinned.sh, reused afterwards: the run lines
#     then start without a build). The scorer on that result (--smoke): all 8 runs ok with no VOID reason, the INCOMPLETE notice (the smoke has 2 reps and 2 arms against 5 and 8 required) and outcome 0;
#     the smoke rows carry cpus 4 and one `sources` SHA, one .waited.txt per run;
#  5. the scorer on a CORRUPTED COPY of the smoke result (--make-voids: cpus 5 in one run, an ef row dropped from another, tier_failures 1 in a third, a foreign-load file for the first) must print the
#     four VOID reasons it is built to name.
# The smoke result directories carry a time suffix and stay (small). Needs the sift128 files and the n=3000 ground truth the other groups use (read, never written by the wrapper).
set -euo pipefail
STUDY=~/repos/humemai/arcadedb-embedded-python/.notes/bench/repros/own-vector-20261107
BENCH=~/repos/humemai/arcadedb-embedded-python/.notes/bench
TDIR=$STUDY/three-way
SCORER=$BENCH/research/own-vector-three-way-20261108.py
GEN=$BENCH/research/tiervec-three-way-gen-20261108.py
B=~/build-scratch/own-vector-20261107
PY=(uv run --no-project python -I)
echo "test_three_way.sh: start $(date -Is)"
echo "== 1. syntax"
bash -n "$TDIR/run_three_way.sh" && bash -n "$TDIR/test_three_way.sh"
for f in "$SCORER" "$GEN"; do
  "${PY[@]}" -c "import sys; src = open(sys.argv[1]).read(); compile(src, sys.argv[1], 'exec'); print('compile ok', sys.argv[1])" "$f"
done
uv run --no-project --with pyflakes python -m pyflakes "$SCORER" "$GEN"
echo "pyflakes ok"
echo "== 2. scorer selftest, wrapper table, crosscheck"
"${PY[@]}" "$SCORER" --selftest > "$B/tw-selftest.out" 2>&1 || { cat "$B/tw-selftest.out"; echo "test_three_way.sh: scorer selftest failed" >&2; exit 1; }
tail -2 "$B/tw-selftest.out"
"${PY[@]}" "$SCORER" --check-wrapper
"${PY[@]}" "$SCORER" --crosscheck | tee "$B/tw-crosscheck.out"
grep -q '^crosscheck: 32 of 32 table rows reproduce the DRAFT string for string, 32 of 32 are in the SECTION, 2 of 2 number sentences' "$B/tw-crosscheck.out" || { echo "test_three_way.sh: crosscheck is not 32 of 32" >&2; exit 1; }
echo "== 3. wrapper refusals"
rc=0; bash "$TDIR/run_three_way.sh" nope > /dev/null 2>&1 || rc=$?
[ "$rc" = 2 ] || { echo "test_three_way.sh: unknown dataset must exit 2, got $rc" >&2; exit 1; }
rc=0; bash "$TDIR/run_three_way.sh" sift128 extra > /dev/null 2>&1 || rc=$?
[ "$rc" = 2 ] || { echo "test_three_way.sh: an extra argument must exit 2, got $rc" >&2; exit 1; }
rc=0; THREEWAY_ARMS="T1-100" bash "$TDIR/run_three_way.sh" sift128 > /dev/null 2>&1 || rc=$?
[ "$rc" = 2 ] || { echo "test_three_way.sh: THREEWAY_ARMS outside the smoke must exit 2, got $rc" >&2; exit 1; }
echo "refusals ok (unknown dataset, extra argument, THREEWAY_ARMS outside the smoke)"
echo "== 4. wrapper smoke"
SL=$B/tw-smoke-$(date +%Y%m%d%H%M%S).log
THREEWAY_SMOKE=1 bash "$TDIR/run_three_way.sh" sift128 > "$SL" 2>&1 || { tail -30 "$SL"; echo "test_three_way.sh: the wrapper smoke failed, log $SL" >&2; exit 1; }
tail -4 "$SL"
RD=$(sed -n 's/^run_three_way.sh: start .* results=\([^ ]*\) sidecars=.*/\1/p' "$SL" | head -1)
DD=$(sed -n 's/^run_three_way.sh: start .* sidecars=\([^ ]*\) smoke=.*/\1/p' "$SL" | head -1)
[ -n "$RD" ] && [ -n "$DD" ] && [ -d "$RD" ] && [ -d "$DD" ] || { echo "test_three_way.sh: no smoke result directories in $SL" >&2; exit 1; }
nj=$(ls "$RD"/*.jsonl | wc -l); [ "$nj" = 8 ] || { echo "test_three_way.sh: $nj result files in $RD, expected 8" >&2; exit 1; }
nw=$(ls "$DD"/*.waited.txt | wc -l); [ "$nw" = 8 ] || { echo "test_three_way.sh: $nw waited files, expected 8" >&2; exit 1; }
"${PY[@]}" -c "
import glob, json, sys
rows = [r for f in sorted(glob.glob(sys.argv[1] + '/*.jsonl')) for r in (json.loads(l) for l in open(f) if l.strip()) if r.get('cmd') in ('recall', 'mixed')]
assert len(rows) == 2 * (6 + 1) * 2, len(rows)
bad = [(r['cmd'], r['index'], r['cpus']) for r in rows if r['cpus'] != 4]
assert not bad, 'cpus must be 4 in every smoke row: %s' % bad
srcs = set(r.get('sources') for r in rows)
assert len(srcs) == 1 and list(srcs)[0].startswith('tiervec@') and len(list(srcs)[0]) == 8 + 40, srcs
print('smoke rows: %d rows in 8 files, cpus 4 in all, one sources value %s' % (len(rows), list(srcs)[0]))" "$RD"
"${PY[@]}" "$SCORER" --smoke --results-dir "$RD" --dd-dir "$DD" --dataset sift128 > "$RD/score.md"
grep -q 'Traceback' "$RD/score.md" && { echo "test_three_way.sh: scorer traceback (see $RD/score.md)" >&2; exit 1; }
nrun=$(grep -cE '^\| sift128 \| (recall|mixed) \| [A-Za-z0-9-]+ \| [12] \| ok \|' "$RD/score.md" || true)
[ "$nrun" = 8 ] || { echo "test_three_way.sh: the scorer shows $nrun ok runs, expected 8 (see $RD/score.md)" >&2; exit 1; }
grep -q '^no VOID reasons' "$RD/score.md" || { echo "test_three_way.sh: the clean smoke has VOID reasons (see $RD/score.md)" >&2; grep '^VOID' "$RD/score.md" >&2 || true; exit 1; }
grep -q '^INCOMPLETE:' "$RD/score.md" || { echo "test_three_way.sh: no INCOMPLETE notice in $RD/score.md" >&2; exit 1; }
grep -q '^Outcome number: 0 ' "$RD/score.md" || { echo "test_three_way.sh: outcome is not 0 in $RD/score.md" >&2; exit 1; }
echo "smoke score: 8 runs ok, no VOID reasons, INCOMPLETE notice, outcome 0"
grep -E '^\| sift128 \| (recall|mixed) \| ' "$RD/score.md" | head -8
echo "== 5. corrupted copy"
"${PY[@]}" "$SCORER" --make-voids "$RD" "$DD" "$RD-voids" "$DD-voids"
"${PY[@]}" "$SCORER" --smoke --results-dir "$RD-voids" --dd-dir "$DD-voids" --dataset sift128 > "$RD-voids/score.md"
for frag in 'cpus 5' 'without all six ef points' 'tier_failures is not 0' 'foreign CPU load'; do
  grep -q "^VOID .*$frag" "$RD-voids/score.md" || { echo "test_three_way.sh: the corrupted copy shows no VOID reason '$frag' (see $RD-voids/score.md)" >&2; exit 1; }
done
echo "corrupted copy VOID lines:"
grep '^VOID ' "$RD-voids/score.md" | cut -c1-200
echo "test_three_way.sh: done $(date -Is) smoke results $RD, score $RD/score.md, corrupted copy $RD-voids"
