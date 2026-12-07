#!/usr/bin/env bash
# test_scanbelow.sh <sha12> (queue line ownvec-filter-scanbelow-test): proves, before the two run lines start, that --scanBelow works on the pinned build end to end (research/filter-scanbelow-rerun-SECTION-20261108.md):
#  1. syntax: bash -n of run_scanbelow.sh, this script, src/harness/run-filter.sh and run-pinned.sh; compile(src, name, "exec") and pyflakes of the scorer; its --selftest (synthetic rows: T58 and T59 verdicts both ways,
#     VOID on a missing arm or a wrong cpu count);
#  2. the pinned build <sha12> must exist and contain the classes of PR #57 (FilterPlan.class) and the harness FilterBench with the option (the string scanBelow in FilterBench.class): a build made BEFORE the edit of
#     FilterBench.java or at a SHA before PR #57 is refused here (build-pinned.sh stages the harness sources at build time);
#  3. run_scanbelow.sh <sha12> smoke with SB_DS=sift128: n 3000, nq 50, the same 13 JVMs as the real line (4 arms x scanBelow 0.03, 0.1, off, plus flat), about 5 to 8 minutes;
#  4. assertions on the smoke rows (small n, so only structure and exactness, no timing): every arm has rows at the three settings; scan_below read back equals the setting in every row of 0.03 and 0.1 and the column is
#     absent without the option; violations, duplicates and exceptions 0 everywhere; at s = 0.01 and 0.001 under scanBelow 0.03 the random cells have recall10 at least 0.9995 and every query took the scan (calls_p50_frac
#     at least 0.99); at s = 0.5 under 0.03 the walk ran (calls_p50_frac below 0.95: a scan-first query calls at least n times) with recall10 within 0.0005 of the control ONLY where the two rows have equal tier_segmentSizes (Amendment 1 of T58, research/filter-scanbelow-rerun-AMENDMENT-20261109.md: the settings are separate builds, a tier's seal timing differs between builds, and one neighbour is 0.002 of recall10 at nq 50, so recall of different layouts is not an answer to the question; the number of cells not comparable is printed); walk_bound of a graph or sealed row is exactly 256 above the control's (the sample slack).
# Writes only under ~/build-scratch/own-vector-20261107/ (results-filter-scanbelow-<sha12>-sift128-smoke-<time>/, small). Never by hand: the queue guard denies java in a session shell.
set -euo pipefail
HERE=$(cd "$(dirname "$0")" && pwd); STUDY=$(cd "$HERE/.." && pwd); HARN=$STUDY/src/harness; BENCH=$(cd "$STUDY/../.." && pwd)
PIN12=${1:?usage: test_scanbelow.sh <sha12>}
B=~/build-scratch/own-vector-20261107
SCORER=$BENCH/research/own-vector-filter-scanbelow-rerun-20261108.py
PY=(uv run --no-project python -I)
echo "=== test_scanbelow.sh start $(date -Is) pinned=$PIN12 ==="
echo "=== 1/4 syntax and the scorer's selftest ==="
bash -n "$HERE/run_scanbelow.sh" && bash -n "$HERE/test_scanbelow.sh" && bash -n "$HARN/run-filter.sh" && bash -n "$HARN/run-pinned.sh" && echo "bash -n ok"
"${PY[@]}" -c "import sys; src = open(sys.argv[1]).read(); compile(src, sys.argv[1], 'exec'); print('compile ok', sys.argv[1])" "$SCORER"
uv run --no-project --with pyflakes python -m pyflakes "$SCORER"
echo "pyflakes ok"
"${PY[@]}" "$SCORER" --selftest
echo "=== 2/4 the pinned build ==="
PD=$B/harness-pinned-$PIN12
[ -s "$PD/PINNED-SOURCES.txt" ] && [ -s "$PD/classes/com/humemai/vec/FilterPlan.class" ] || { echo "test_scanbelow.sh: no pinned build $PD with FilterPlan.class (tiervec PR #57)" >&2; exit 2; }
grep -q -a 'scanBelow' "$PD/classes/com/humemai/vec/harness/FilterBench.class" || { echo "test_scanbelow.sh: FilterBench.class of $PD has no --scanBelow (the build predates the edit of FilterBench.java)" >&2; exit 2; }
sed -n 1,6p "$PD/PINNED-SOURCES.txt" | cut -c1-200
echo "=== 3/4 run_scanbelow.sh $PIN12 smoke, sift128 ($(date -u +%FT%TZ)) ==="
LOG=$B/filter-scanbelow-smoke-$(date +%Y%m%d%H%M%S).log
rc=0
SB_DS=sift128 bash "$HERE/run_scanbelow.sh" "$PIN12" smoke > "$LOG" 2>&1 || rc=$?
tail -15 "$LOG"
[ "$rc" = 0 ] || { echo "test_scanbelow.sh: run_scanbelow.sh smoke exited $rc, log $LOG" >&2; exit 1; }
RES=$(sed -n 's/^run_scanbelow.sh: start .* results=\([^ ]*\) dir=.*$/\1/p' "$LOG" | head -1)
[ -n "$RES" ] && [ -s "$RES/filter.jsonl" ] || { echo "test_scanbelow.sh: no results directory in $LOG" >&2; exit 1; }
echo "=== 4/4 assertions on $RES/filter.jsonl ==="
"${PY[@]}" - "$RES/filter.jsonl" <<'PYEOF'
import json, sys
rows = [json.loads(l) for l in open(sys.argv[1]) if l.startswith("{")]
rows = [r for r in rows if r.get("cmd") == "filter" and r.get("harness") == "own-vector-20261107-fix11-smoke"]
assert rows, "no fix11-smoke rows"
CAP1 = "maxSegments=1,mergeFan=2,mergeRatePerSec=0"
arms = {"graph": ("graph", ""), "sealed": ("graph", "sealed=true"), "tier": ("tier", ""), "tiercap1": ("tier", CAP1)}
def sel(arm, st, pat, s, ef):
    i, c = arms[arm]
    out = [r for r in rows if r["index"] == i and r["ctor"] == c and r["pattern"] == pat and abs(r["sel"] - s) < 1e-9 and r["sweep_val"] == ef and float(r.get("scan_below") or 0.0) == st]
    assert len(out) == 1, (arm, st, pat, s, ef, len(out))
    return out[0]
for r in rows:
    assert not r["violations"] and not r["duplicates"] and not r["exceptions"], r
    assert str(r.get("sources", "")).startswith("tiervec@"), r.get("sources")
for st in (0.03, 0.1):
    assert all(r.get("scan_below") == st for r in rows if float(r.get("scan_below") or 0.0) == st)
assert sum(1 for r in rows if r["index"] == "flat") > 0, "no flat rows"
assert not any("scan_below" in r for r in rows if r["index"] == "flat")
n_scan = n_nc = n_eq = 0
for arm in arms:
    for pat in ("random", "range", "clustered"):
        for ef in (50, 100):
            on, off = sel(arm, 0.03, pat, 0.5, ef), sel(arm, 0.0, pat, 0.5, ef)
            assert on["calls_p50_frac"] < 0.95, ("walk expected at s=0.5 (a scan-first query calls at least n)", arm, pat, on["calls_p50_frac"])
            lon, loff = on.get("tier_segmentSizes"), off.get("tier_segmentSizes")
            assert (lon is not None and loff is not None) == (arm in ("tier", "tiercap1")), (arm, lon, loff)
            if lon == loff:  # equal layouts (graph arms: both None): the comparison is the same index
                assert abs(on["recall10"] - off["recall10"]) <= 0.0005, (arm, pat, ef, on["recall10"], off["recall10"], lon)
                n_eq += 1
            else:
                n_nc += 1
                print("not comparable (layout differs):", arm, pat, ef, lon, loff, on["recall10"], off["recall10"])
            assert "scan_first_bound" in on and "walk_then_scan_any_share" in on
            if arm in ("graph", "sealed"):
                assert on["walk_bound"] - off["walk_bound"] == 256, (arm, on["walk_bound"], off["walk_bound"])
            else:
                assert on["walk_bound"] > off["walk_bound"], (arm, on["walk_bound"], off["walk_bound"])
        for s in (0.01, 0.001):
            r = sel(arm, 0.03, pat, s, 50)
            if pat == "random":
                assert r["recall10"] >= 0.9995 and r["calls_p50_frac"] >= 0.99, (arm, s, r["recall10"], r["calls_p50_frac"])
                n_scan += 1
print("smoke assertions ok:", len(rows), "rows;", n_scan, "random scan-first cells exact;", n_eq, "walk cells with equal layout (recall within 0.0005),", n_nc, "not comparable (layout differs)")
PYEOF
echo "test_scanbelow.sh: ALL OK $(date -Is) smoke results $RES (log $LOG)"
