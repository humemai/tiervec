"""Tables from the result files of the timed churn study (humemai/tiervec#632, #640): reads <claim>/<arm>/result.txt of the timed claims in a kit folder
(churn_sqlite.py and `vec1-head-to-head churn` write the same RUNG keys) and prints, per data set, size and mix, the median over the valid runs of every arm,
the paired ratios to `tv-sqlite` per claim (same claim, same minutes, same neighbours), the A/A band, and the bars of PREREG.md. Nothing is typed by hand.
Usage: uv run --no-project python -I summarize.py <kit folder>"""

import re
import statistics as st
import sys
from collections import defaultdict
from pathlib import Path

ARMS = ["tv-sqlite", "tv-sqlite-aa", "vec1", "sqlite-vec", "libsql"]
CORE = "tv-sqlite"
CLAIM = re.compile(r"^(wiki-100k|wiki-1m|gen-100k)-(read|write)-r([1-5])$")
MIN_BAND = 0.05  # the A/A band is at least 5 percent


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
        "cpu": g("cpuSecondsPer1000Ops"),
        "aborted": "abortedAtOp=" in line,
    }


def main(root):
    cells = defaultdict(dict)  # (data-size, mix) -> run -> arm -> result
    failures = []  # engine failures (a refused write), reported apart: they have no scored rows
    for d in sorted(Path(root).iterdir()):
        m = CLAIM.match(d.name)
        if not m:
            continue
        for arm in ARMS:
            f = d / arm / "result.txt"
            if f.exists():
                text = f.read_text()
                r = rung(text)
                if r is None and "SUMMARY status=FAILED" in text:
                    err = re.search(r"error=(\S+)", text)
                    failures.append(f"{d.name} {arm}: failed before or after the window ({err[1] if err else 'no message'}), no scored rows")
                elif r and r["refused"] > 0:
                    failures.append(f"{d.name} {arm}: {int(r['refused'])} refused write(s), the run ended there (an engine failure, a result of that engine)")
                elif r and r["scored"] > 0:
                    cells[(m[1], m[2])].setdefault(int(m[3]), {})[arm] = r
    for size, mix in sorted(cells):
        runs = cells[(size, mix)]
        print(f"\n### {size}, {mix} mix ({len(runs)} claims: r{', r'.join(map(str, sorted(runs)))})\n")
        print("| arm | runs | cutoff runs | recall@10 | search p50 us | search p99 us | write p99 us | write rows/s | sustained | engine MiB per 1000 rows | CPU s per 1000 ops |")
        print("|---|---|---|---|---|---|---|---|---|---|---|")
        med = {}
        for arm in ARMS:
            rs = [r[arm] for r in runs.values() if arm in r]
            if not rs:
                continue
            md = lambda k: st.median(x[k] for x in rs)
            mem = md("rss") / md("live") * 1000 / 2**20
            # a run stopped by the 30 s cutoff scored recall on the rows applied by then: it is not pooled with full-window runs
            full = [x for x in rs if not x["aborted"]]
            recall = st.median(x["recall"] for x in full) if full else None
            cut = len(rs) - len(full)
            rtxt = f"{recall:.4f}" if full else "n/a"
            med[arm] = {"recall": recall, "s99": md("s99"), "mem": mem, "sus": sum(x["sustained"] for x in rs) * 2 > len(rs)}
            print(
                f"| {arm} | {len(rs)} | {cut} | {rtxt} | {md('s50'):.0f} | {md('s99'):.0f} | {md('w99'):.0f} | {md('rows_s'):.1f} | "
                f"{sum(x['sustained'] for x in rs)}/{len(rs)} | {mem:.1f} | {md('cpu'):.2f} |"
            )
        # the A/A band: the ratio of the same arm run twice in one claim, per claim; the band is the largest distance from 1 (at least 5 percent)
        aa = {k: [r["tv-sqlite-aa"][k] / r[CORE][k] for r in runs.values() if CORE in r and "tv-sqlite-aa" in r and r[CORE][k] > 0] for k in ("s50", "s99", "cpu")}
        band = {k: max([MIN_BAND] + [abs(x - 1) for x in v]) for k, v in aa.items()}
        if aa["s99"]:
            print("\nA/A (tv-sqlite-aa / tv-sqlite, per claim): " + "; ".join(f"{k} {', '.join(f'{x:.3f}' for x in v)} (band {band[k]:.1%})" for k, v in aa.items()))
        else:
            print("\nA/A: no claim with both tv-sqlite and tv-sqlite-aa valid: no time difference can be read.")
        print("\nPaired ratios to tv-sqlite (search p99; per claim, the claims in run order) and the reading of PREREG.md:\n")
        print("| arm | ratios | reading |")
        print("|---|---|---|")
        for arm in ARMS:
            if arm in (CORE, "tv-sqlite-aa"):
                continue
            ratios = [r[arm]["s99"] / r[CORE]["s99"] for _, r in sorted(runs.items()) if arm in r and CORE in r and r[CORE]["s99"] > 0]
            if not ratios:
                continue
            b = band["s99"]
            if not aa["s99"]:
                reading = "no reading (no valid A/A pair, no band)"
                print(f"| {arm} / tv-sqlite | {', '.join(f'{x:.2f}' for x in ratios)} | {reading} |")
                continue
            if all(x > 1 + b for x in ratios):
                reading = "tv-sqlite faster"
            elif all(x < 1 - b for x in ratios):
                reading = "tv-sqlite slower"
            else:
                reading = "not separated"
            print(f"| {arm} / tv-sqlite | {', '.join(f'{x:.2f}' for x in ratios)} | {reading} (band {b:.1%}) |")
        holds = {a: v for a, v in med.items() if v["recall"] is not None and v["recall"] >= 0.95 and v["sus"] and a != "tv-sqlite-aa"}
        print(f"\nBars (PREREG.md): arms that hold recall >= 0.95 and are sustained in most valid runs: {', '.join(holds) or 'none'}.")
        if CORE in med and holds:
            best99 = min(v["s99"] for v in holds.values())
            bestmem = min(v["mem"] for v in holds.values())
            t = med[CORE]
            print(
                f"{CORE}: holds={CORE in holds}; search p99 {t['s99'] / best99:.2f}x the best holding arm (bar 1.20x; "
                f"{'readable: a valid A/A pair gives a band' if aa['s99'] else 'NOT READABLE: no valid A/A pair, so the search bar is not passed'}); "
                f"memory per row {t['mem'] / bestmem:.2f}x the lowest holding arm (bar 1.50x)."
            )


    if failures:
        print("\n### Engine failures\n")
        print("\n".join(f"- {x}" for x in failures))


if __name__ == "__main__":
    main(sys.argv[1])
