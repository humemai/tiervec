#!/usr/bin/env bash
# run_scanbelow.sh <sha12> [smoke]: group filter-scanbelow, rules T58 and T59 (research/filter-scanbelow-rerun-SECTION-20261108.md), the filter pushdown cells of T26 to T29 rerun on the PINNED tiervec build with the
# opt-in filterScanBelow of tiervec PR #57. Modeled on tier-merge-diag/run_diag.sh: it edits no existing script (suite.sh is NOT changed, the group `filter` of suite.sh stays the fix9 rerun recipe), calls run-filter.sh
# exactly as suite.sh does, and writes only under its own tag (own-vector-20261107-fix11), its own results directory and its own log.
#   <sha12>  the pinned build harness-pinned-<sha12>/ (build-pinned.sh, tiervec at that SHA; FilterBench of this tree compiled in, with --scanBelow). pinned-env.sh gives CLASSES and OWNVEC_SOURCES (the column `sources`).
#   smoke    n 3000, nq 50, own directory with a time suffix, tag own-vector-20261107-fix11-smoke (test_scanbelow.sh only).
# Datasets: sift128 and dbpedia768, run as two queue lines (DS below is part of the line: this script takes it from SB_DS, required, one dataset per call).
# Cells: exactly the grid of T26 to T29 (selectivities 0.5 0.1 0.01 0.001, patterns random range clustered, efSearch 50 and 100 for every cell and 200 for the baselines and the cells at selectivity <= 0.01, 1000
# queries, one untimed warm pass and 3 timed passes) for the four graph-based arms: live graph, sealed graph, tier default, tier cap 1 (the arm strings of the suite group filter), at --scanBelow 0.03, 0.1, and then
# WITHOUT the option (the same-build control: nothing called, the index's own default). The flat exact arm runs once (the same-build exact p50 for the T28 comparison). IVF is not rerun: the option does not touch it.
# Each JVM: pinned to cores 8-11 by taskset in this script with an assert that the pinned process sees exactly 4 cpus (the rows carry cpus; the scorer VOIDs any other value), after a wait for a quiet 8-11 (busy share
# at most 0.05 over 3 s, up to 120 s; the seconds go to <arm>.waited.txt, a non-empty .foreign.txt is a note in the report). One JVM per (arm, setting), so a setting never shares a JVM with another.
# env: XMX (4g), MEMMAX (6G), TIMEOUT (14400) as suite.sh for the filter group. The queue line declares cores 8-11. Never by hand: the queue guard denies java in a session shell.
set -euo pipefail
HERE=$(cd "$(dirname "$0")" && pwd); STUDY=$(cd "$HERE/.." && pwd); HARN=$STUDY/src/harness; BENCH=$(cd "$STUDY/../.." && pwd)
PIN12=${1:?usage: SB_DS=<sift128|dbpedia768> run_scanbelow.sh <sha12> [smoke]}
SMOKE=0
if [ "${2:-}" = smoke ]; then SMOKE=1; elif [ $# -ne 1 ]; then echo "run_scanbelow.sh: usage: SB_DS=<ds> run_scanbelow.sh <sha12> [smoke]" >&2; exit 2; fi
DS=${SB_DS:?SB_DS=sift128 or dbpedia768}
case "$DS" in sift128|dbpedia768) ;; *) echo "run_scanbelow.sh: SB_DS must be sift128 or dbpedia768" >&2; exit 2;; esac
B=~/build-scratch/own-vector-20261107
PINNED=$PIN12
# shellcheck source=../src/harness/pinned-env.sh
. "$HARN/pinned-env.sh"   # CLASSES, OWNVEC_SOURCES (OWNVEC_RESULTS is replaced below)
if [ "$SMOKE" = 1 ]; then
  SUF=-smoke-$(date +%Y%m%d%H%M%S); N=3000; NQ=50; TAG=own-vector-20261107-fix11-smoke
  export XMX=${XMX:-1g} MEMMAX=${MEMMAX:-3G} TIMEOUT=${TIMEOUT:-1800}
else
  :
  SUF=""; N=100000; NQ=1000; TAG=own-vector-20261107-fix11
  export XMX=${XMX:-4g} MEMMAX=${MEMMAX:-6G} TIMEOUT=${TIMEOUT:-14400}
fi
export OWNVEC_TAG=$TAG
export OWNVEC_RESULTS=$B/results-filter-scanbelow-$PIN12-$DS$SUF
DD=$B/filter-scanbelow-$DS-$PIN12$SUF
[ ! -e "$OWNVEC_RESULTS/filter.jsonl" ] || { echo "run_scanbelow.sh: $OWNVEC_RESULTS/filter.jsonl exists (rows of one dataset would be appended to an earlier run)" >&2; exit 2; }
mkdir -p "$OWNVEC_RESULTS" "$DD"
PIN=8-11
echo "run_scanbelow.sh: start $(date -Is) ds=$DS n=$N nq=$NQ tag=$TAG sources=$OWNVEC_SOURCES classes=$CLASSES results=$OWNVEC_RESULTS dir=$DD smoke=$SMOKE"
bash -n "$HERE/run_scanbelow.sh" && bash -n "$HERE/test_scanbelow.sh"
C=(--dataset "$DS" --n "$N" --nq "$NQ" --mmap 0 --passes 3)
CAP1="maxSegments=1,mergeFan=2,mergeRatePerSec=0"

busy_sample() { awk '$1 ~ /^cpu(8|9|10|11)$/ { t = 0; for (i = 2; i <= 9; i++) t += $i; tot += t; idle += $5 + $6 } END { print tot, idle }' /proc/stat; }
foreign_check() { # foreign_check FOREIGNFILE WAITFILE (see run_diag.sh)
  local t0=$SECONDS a b sh
  : > "$1"
  while :; do
    a=$(busy_sample); sleep 3; b=$(busy_sample)
    sh=$(awk -v a="$a" -v b="$b" 'BEGIN { split(a, x, " "); split(b, y, " "); dt = y[1] - x[1]; di = y[2] - x[2]; printf "%.3f", (dt > 0) ? 1 - di / dt : 1 }')
    if awk -v s="$sh" 'BEGIN { exit !(s <= 0.05) }'; then echo "waited $((SECONDS - t0)) s, last busy share $sh" > "$2"; return 0; fi
    if [ $((SECONDS - t0)) -ge 120 ]; then
      echo "busy share $sh of cores 8-11 in the last 3 s window; never at most 0.05 within 120 s" > "$1"
      echo "waited $((SECONDS - t0)) s, never quiet (last busy share $sh)" > "$2"
      return 0
    fi
  done
}

FAILED=0
fbrun() { # fbrun NAME [FilterBench args...]: one JVM, pinned, after the quiet check; NAME names the .waited/.foreign files
  local name=$1 rc=0; shift
  [ "$(taskset -c "$PIN" nproc)" = 4 ] || { echo "run_scanbelow.sh: a process pinned to $PIN does not see exactly 4 cpus" >&2; exit 4; }
  foreign_check "$DD/$name.foreign.txt" "$DD/$name.waited.txt"
  echo "== $name: run-filter.sh $* ($(date -u +%FT%TZ))"
  taskset -c "$PIN" "$HARN/run-filter.sh" "${C[@]}" "$@" || rc=$?
  [ "$rc" = 0 ] || { echo "run_scanbelow.sh: $name exited $rc" >&2; FAILED=$((FAILED + 1)); }
}
arms() { # arms SETTING-LABEL [--scanBelow x]: the four graph-based arms of the suite group filter, in its order
  local label=$1; shift
  fbrun "graph-$label" --index graph --skey efSearch --efs 50:100 --efLow 200 "$@"
  fbrun "sealed-$label" --index graph --ctor sealed=true --skey efSearch --efs 50:100 --efLow 200 "$@"
  fbrun "tier-$label" --index tier --skey efSearch --efs 50:100 --efLow 200 "$@"
  fbrun "tiercap1-$label" --index tier --ctor "$CAP1" --skey efSearch --efs 50:100 --efLow 200 "$@"
}
# ARM-TABLE-BEGIN
arms sb003 --scanBelow 0.03
arms sb010 --scanBelow 0.1
arms off
fbrun flat --index flat --ctor quant=NONE --skey none --efs 0
# ARM-TABLE-END
# empty runs fail loudly: the rows file must exist and every JVM must have exited 0 (the scorer counts the rows per arm and setting)
[ -s "$OWNVEC_RESULTS/filter.jsonl" ] || { echo "run_scanbelow.sh: no rows in $OWNVEC_RESULTS/filter.jsonl" >&2; exit 3; }
for name in graph sealed tier tiercap1; do for l in sb003 sb010 off; do
  [ -e "$DD/$name-$l.waited.txt" ] || { echo "run_scanbelow.sh: no quiet-check file for $name-$l" >&2; FAILED=$((FAILED + 1)); }
  [ ! -s "$DD/$name-$l.foreign.txt" ] || echo "run_scanbelow.sh: FOREIGN LOAD before $name-$l: $(cat "$DD/$name-$l.foreign.txt")"
done; done
[ "$FAILED" = 0 ] || { echo "run_scanbelow.sh: $FAILED JVM runs failed" >&2; exit 3; }
echo "run_scanbelow.sh: done $(date -Is); score both datasets with: uv run --no-project python -I research/own-vector-filter-scanbelow-rerun-20261108.py (it reads results-filter-scanbelow-<sha12>-<ds>/filter.jsonl)"
