#!/usr/bin/env bash
# test-pinned.sh (queue line ownvec-pinned-build-test): proves that the harness builds and runs against the tiervec REPOSITORY sources at a pinned SHA (build-pinned.sh, run-pinned.sh, PINNED=<sha12> in suite.sh), 2026-11-08.
#  1. syntax: bash -n of the new scripts and suite.sh, compile() and pyflakes of the two Python files, heap_formula.py --check suite.sh (the PINNED lines left the defaults alone), the refusals of run-pinned.sh;
#  2. build-pinned.sh $PINNED_REF (default origin/main as the clone has it) with PINNED_SUFFIX=-test-<time> (a fresh directory per run, the real directory of the SHA stays free), a second call that must REFUSE (immutable), the
#     record PINNED-SOURCES.txt, proof that the classes are the repo's (NKernels, settleFloor of the race fix #26) and that the default classes directory was not touched;
#  3. the tiny smoke through run-pinned.sh, sift128 n=3000 nq=50: flat exact, graph tier (efSearch 50 and 100), the tier merged into one segment (sealEvery 1500 + mergeAll, efSearch 50 and 100), tier mixed with seals and merges
#     (tailLimit 200); every row and the header carry the column "sources"; recall and latency columns printed (pinned_check.py smoke);
#  4. one regression cell: the smallest scored T17 cell, sift128 n=100000, tier layout (99750, 250) split beam, efSearch 20 50 100 200, at the pinned build, printed next to the harness-copy rows of tag
#     own-vector-20261107-fix7 and the scored row of research/own-vector-t17-t20-layout-20261108.md (pinned_check.py regress: it asserts only that the cell ran with the intended layout and that no column of the old row is missing).
# Untimed, descriptive, one JVM at a time through run-pinned.sh (taskset by the queue runner). The test directory stays (about 30 MB). Never by hand: the queue guard denies javac and java in a session shell.
set -euo pipefail
HERE=$(cd "$(dirname "$0")" && pwd); SRC=$(cd "$HERE/.." && pwd); STUDY=$(cd "$SRC/.." && pwd); BENCH=$(cd "$STUDY/../.." && pwd)
B=${PINNED_BASE:-~/build-scratch/own-vector-20261107}
REF=${PINNED_REF:-origin/main}
TS=$(date +%Y%m%d%H%M%S)
PY=(uv run --no-project python -I)
NOTE=$BENCH/research/own-vector-t17-t20-layout-20261108.md
OLD=$B/results/recall.jsonl
OLDTAG=own-vector-20261107-fix7
DEFAULT_TIER_CLASS=$B/harness/classes/com/humemai/vec/TieredIndex.class
echo "=== test-pinned.sh start $(date -Is) ref=$REF ts=$TS ==="
echo "=== 1/4 syntax, defaults, refusals ==="
for f in build-pinned.sh run-pinned.sh pinned-env.sh test-pinned.sh suite.sh; do bash -n "$HERE/$f" && echo "bash -n ok $f"; done
for f in "$HERE/pinned_check.py" "$SRC/pinned-shims/patch_bench.py"; do
  "${PY[@]}" -c "import sys; src = open(sys.argv[1]).read(); compile(src, sys.argv[1], 'exec'); print('compile ok', sys.argv[1])" "$f"
done
uv run --no-project --with pyflakes python -m pyflakes "$HERE/pinned_check.py" "$SRC/pinned-shims/patch_bench.py"
echo "pyflakes ok"
(cd "$HERE" && "${PY[@]}" heap_formula.py --check suite.sh | tail -1)
rc=0; env -u PINNED bash "$HERE/run-pinned.sh" recall > /dev/null 2>&1 || rc=$?
[ "$rc" = 2 ] || { echo "test-pinned.sh: run-pinned.sh without PINNED must exit 2, got $rc" >&2; exit 1; }
rc=0; PINNED=does-not-exist bash "$HERE/run-pinned.sh" recall > /dev/null 2>&1 || rc=$?
[ "$rc" = 2 ] || { echo "test-pinned.sh: run-pinned.sh with a missing build must exit 2, got $rc" >&2; exit 1; }
echo "refusals ok (no PINNED, missing build)"
echo "=== 2/4 build-pinned.sh $REF with the suffix -test-$TS ==="
T0=$(stat -c %Y "$DEFAULT_TIER_CLASS" 2>/dev/null || echo none)
BL=$B/pinned-build-test-$TS.log
PINNED_SUFFIX=-test-$TS bash "$HERE/build-pinned.sh" "$REF" > "$BL" 2>&1 || { cat "$BL"; echo "test-pinned.sh: build-pinned.sh failed, log $BL" >&2; exit 1; }
tail -3 "$BL"
PIN=$(sed -n 's/^PINNED=\([^ ]*\) .*/\1/p' "$BL" | tail -1)
[ -n "$PIN" ] || { echo "test-pinned.sh: no PINNED= line in $BL" >&2; exit 1; }
PD=$B/harness-pinned-$PIN
rc=0; PINNED_SUFFIX=-test-$TS bash "$HERE/build-pinned.sh" "$REF" > "$B/pinned-build-test-$TS.again.log" 2>&1 || rc=$?
[ "$rc" = 2 ] && grep -q 'immutable' "$B/pinned-build-test-$TS.again.log" || { echo "test-pinned.sh: the second build-pinned.sh did not refuse (rc $rc)" >&2; exit 1; }
echo "second build refused (immutable): $(cut -c1-120 "$B/pinned-build-test-$TS.again.log")"
sed -n '1,13p' "$PD/PINNED-SOURCES.txt" | cut -c1-200
nl=$(grep -c ' ' "$PD/PINNED-SOURCES.txt"); echo "PINNED-SOURCES.txt: $nl lines"
SHA=$(sed -n 's/^tiervec_sha: //p' "$PD/PINNED-SOURCES.txt")
[ "${#SHA}" = 40 ] || { echo "test-pinned.sh: bad SHA in the record" >&2; exit 1; }
CL=$PD/classes/com/humemai/vec
test -s "$CL/NKernels.class" && echo "classes: NKernels.class present (the repo has the native-image kernels; the harness copy has none)"
grep -q -a settleFloor "$CL/TieredIndex.class" && echo "classes: TieredIndex.class has settleFloor (tiervec #26, held views and the floor settled on publish)"
grep -q -a OWNVEC_SOURCES "$CL/harness/Bench.class" && echo "classes: Bench.class reads OWNVEC_SOURCES"
T1=$(stat -c %Y "$DEFAULT_TIER_CLASS" 2>/dev/null || echo none)
[ "$T0" = "$T1" ] || { echo "test-pinned.sh: the default classes directory changed during this test ($T0 -> $T1)" >&2; exit 1; }
echo "default classes directory untouched (TieredIndex.class mtime $T1)"
echo "=== 3/4 tiny smoke through run-pinned.sh (sift128 n=3000 nq=50) ==="
export PINNED=$PIN
export OWNVEC_RESULTS=$B/results-pinned-$PIN
export OWNVEC_TAG=own-vector-20261107-pinned-test
export XMX=2g MEMMAX=3G TIMEOUT=1200
[ ! -e "$OWNVEC_RESULTS" ] || { echo "test-pinned.sh: $OWNVEC_RESULTS exists" >&2; exit 1; }
mkdir -p "$OWNVEC_RESULTS"
C=(--dataset sift128 --n 3000 --nq 50 --mmap 0)
TD="tailLimit=1000000000,tailAgeMs=0,maxSegments=1000000,mergeRatePerSec=0"
r() { # r Bench-args: one JVM through run-pinned.sh; the pipe only drops two launcher lines, the exit status is the JVM's
  local rc; echo "== run-pinned.sh $*"
  set +e; bash "$HERE/run-pinned.sh" "$@" 2>&1 | grep -v -E '^(Running as unit|WARNING: Using incubator)'; rc=${PIPESTATUS[0]}; set -e
  [ "$rc" -eq 0 ] || { echo "test-pinned.sh: FAILED (rc $rc): $*" >&2; exit 1; }
}
r recall "${C[@]}" --index flat --ctor quant=NONE
r recall "${C[@]}" --index graph --sweep efSearch=50:100
r recall "${C[@]}" --index tier --ctor "$TD,sealEvery=1500,mergeAll=true" --sweep efSearch=50:100
r mixed "${C[@]}" --index tier --ctor "maxSegments=2,mergeFan=2,mergeRatePerSec=0,tailLimit=200" --turns 30 --insertsPerTurn 20
"${PY[@]}" "$HERE/pinned_check.py" smoke "$OWNVEC_RESULTS" "tiervec@$SHA"
echo "=== 4/4 regression cell: T17 (99750, 250) split beam at the pinned build, sift128 n=100000 ==="
RR=$B/results-pinned-$PIN-cell
[ ! -e "$RR" ] || { echo "test-pinned.sh: $RR exists" >&2; exit 1; }
mkdir -p "$RR"
(
  export OWNVEC_RESULTS=$RR OWNVEC_TAG=own-vector-20261107-pinned-test-cell
  r recall --dataset sift128 --n 100000 --nq 1000 --mmap 0 --index tier --ctor "$TD,sealEvery=99750,splitBeam=true" --sweep efSearch=20:50:100:200
)
"${PY[@]}" "$HERE/pinned_check.py" regress "$RR" "tiervec@$SHA" "$OLD" "$OLDTAG" "$NOTE"
echo "test-pinned.sh: done $(date -Is) pinned build $PD, smoke rows $OWNVEC_RESULTS, cell rows $RR"
