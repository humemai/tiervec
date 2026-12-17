"""One table from the result files of the timed churn study (humemai/tiervec#632): reads <cell>/result.txt of the cells in a kit folder
(AgentMemoryTimed and churn_sqlite.py write the same RUNG keys) and prints, per size and mix, the median over the valid runs of every arm, and the
bars of PREREG.md. Usage: uv run --no-project python -I summarize.py <kit folder>"""

import re
import statistics as st
import sys
from collections import defaultdict
from pathlib import Path

ARMS = ["tier", "lucene", "arcadedb", "sqlite-vec", "vec1", "libsql"]
CELL = re.compile(r"^(tier|lucene|arcadedb|sqlite-vec|vec1|libsql)-(wiki-100k|wiki-1m|gen-100k)-(read|write)-r([1-5])$")


def rung(text):
    m = re.search(r"^RUNG (.*)$", text, re.M)
    if not m:
        return None
    line = m[1]
    g = lambda k: float(re.search(r"\b" + k + r"=(-?[0-9.]+)", line)[1])
    lat = lambda which, p: float(re.search(which + r"LatencyUs\(.*?" + p + r"=(\d+)", line)[1])
    return {
        "recall": g("recallAt10"),
        "scored": g("scoredQueries"),
        "s50": lat("search", "p50"),
        "s99": lat("search", "p99"),
        "w99": lat("write", "p99"),
        "rows_s": g("writeRowsPerSecond"),
        "sustained": "sustained=true" in line,
        "refused": g("refused"),
        "live": g("liveRows"),
        "rss": g("rssDeltaBytes"),
        "hwm": g("hwmDeltaBytes"),
        "cpu": g("cpuSecondsPer1000Ops"),
    }


def main(root):
    cells = defaultdict(list)
    for d in sorted(Path(root).iterdir()):
        m = CELL.match(d.name)
        f = d / "result.txt"
        if m and f.exists():
            r = rung(f.read_text())
            if r and r["refused"] == 0 and r["scored"] > 0:
                cells[(m[2], m[3], m[1])].append(r)
    for size, mix in sorted({(k[0], k[1]) for k in cells}):
        print(f"\n### {size}, {mix} mix\n")
        print("| arm | runs | recall@10 | search p50 us | search p99 us | write rows/s | sustained | engine MiB per 1000 rows | CPU s per 1000 ops | p50 spread |")
        print("|---|---|---|---|---|---|---|---|---|---|")
        med = {}
        for arm in ARMS:
            rs = cells.get((size, mix, arm))
            if not rs:
                continue
            md = lambda k: st.median(r[k] for r in rs)
            p50s = [r["s50"] for r in rs]
            spread = (max(p50s) - min(p50s)) / st.median(p50s) if st.median(p50s) else 0
            mem = md("rss") / md("live") * 1000 / 2**20
            med[arm] = {"recall": md("recall"), "s99": md("s99"), "mem": mem, "sus": all(r["sustained"] for r in rs), "rows_s": md("rows_s")}
            print(
                f"| {arm} | {len(rs)} | {md('recall'):.4f} | {md('s50'):.0f} | {md('s99'):.0f} | {md('rows_s'):.1f} | {sum(r['sustained'] for r in rs)}/{len(rs)} | "
                f"{mem:.1f} | {md('cpu'):.2f} | {spread:.1%} |"
            )
        holds = {a: v for a, v in med.items() if v["recall"] >= 0.95 and v["sus"]}
        print(f"\nBars (PREREG.md): arms that hold recall >= 0.95 and sustain the rate: {', '.join(holds) or 'none'}.")
        if "tier" in med and holds:
            best99 = min(v["s99"] for v in holds.values())
            bestmem = min(v["mem"] for v in holds.values())
            t = med["tier"]
            print(
                f"tier: holds={'tier' in holds}; search p99 {t['s99'] / best99:.2f}x the best holding arm (bar 1.20x); "
                f"memory per row {t['mem'] / bestmem:.2f}x the lowest holding arm (bar 1.50x)."
            )


if __name__ == "__main__":
    main(sys.argv[1])
