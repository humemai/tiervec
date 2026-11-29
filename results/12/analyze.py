#!/usr/bin/env python3
"""Judge the filter range study of issue #12: the counting screen S19 (docs/SCREEN-IDEAS.md, "The filter range screen") and its timed runs.

    uv run --no-project --python 3.12 results/12/analyze.py > results/12/analysis.txt

It reads the filter.tsv files of the screen run under results/screen/<run>/ and the timed.tsv files of results/12/timed/r<round>/<set>-<rows>/.
The rules it applies are those written before the runs: the recall bound of the walk, the candidate share of the counts, and the verdicts and
the candidate share of the timed runs.
"""
from __future__ import annotations

import csv
import json
import statistics
from collections import defaultdict
from pathlib import Path

RUN = "46287299837"
HERE = Path(__file__).resolve().parent
SCREEN = HERE.parent / "screen" / RUN
DATA = ["sift-128", "dbpedia-768", "dbpedia-1536"]
KINDS = ["random", "positive", "negative"]
SIZES = [10_000, 100_000]
TIE = 0.001
WALK_BOUND = 0.95
CANDIDATES: dict[tuple, tuple[str, str]] = {}
TIMED_CELLS: dict[tuple, dict] = {}


def name(data: str) -> str:
    """The data column of the program, from the directory of the set and its dimension, as the name used in the tables."""
    head, dim = data.rsplit("-", 1)
    return ("sift" if head.startswith("sift") else "dbpedia") + "-" + dim


def rows_of(path: Path) -> list[dict[str, str]]:
    with path.open(newline="") as f:
        return list(csv.DictReader(f, delimiter="\t"))


def candidate(shares: list[float], holds) -> str:
    """The largest share T such that holds(s) is true at every share s at or below T; '-' when it fails at the smallest."""
    best = "-"
    for s in sorted(shares):
        if not holds(s):
            break
        best = f"{s:g}"
    return best


def counts() -> None:
    cells: dict[tuple, dict[str, list[dict[str, float]]]] = defaultdict(lambda: defaultdict(list))
    files = sorted(SCREEN.rglob("filter.tsv"))
    for path in files:
        for r in rows_of(path):
            key = (name(r["data"]), int(r["rows"]), r["filter"], float(r["share"]))
            cells[key][r["arm"]].append({k: float(r[k]) for k in
                                         ("allowed", "recall", "distancesPerQuery", "beforeScanPerQuery", "filterCallsPerQuery", "scanRate", "shortAnswers")})
    seeds = {len(v) for cell in cells.values() for v in cell.values()}
    print(f"COUNTS run={RUN} files={len(files)} cells={len(cells)} seedsPerCellAndArm={sorted(seeds)}")
    shares = sorted({k[3] for k in cells}, reverse=True)

    def mean(key: tuple, arm: str, col: str) -> float:
        return statistics.fmean(x[col] for x in cells[key][arm])

    for data in DATA:
        for rows in SIZES:
            print(f"\n### {data}, {rows:,} rows (means of the seeds; recall@10 / distances per search / share of searches that scanned)\n")
            print("| Share | " + " | ".join(f"{k}: walk | {k}: scan first" for k in KINDS) + " |")
            print("|---|" + "---|" * (2 * len(KINDS)))
            for s in shares:
                out = [f"{s:g}"]
                for kind in KINDS:
                    key = (data, rows, kind, s)
                    for arm in ("walk", "scanfirst"):
                        out.append(f"{mean(key, arm, 'recall'):.4f} / {mean(key, arm, 'distancesPerQuery'):,.0f} / {mean(key, arm, 'scanRate'):.2f}")
                print("| " + " | ".join(out) + " |")

    print("\n### Walk recall bound (at least 0.95 in every cell with every seed)\n")
    low = [(min(x["recall"] for x in v["walk"]), k) for k, v in cells.items()]
    bad = sorted(x for x in low if x[0] < WALK_BOUND)
    print(f"cells below the bound: {len(bad)} of {len(low)}; lowest recall@10 of any cell and seed: {min(low)[0]:.4f}")
    for value, key in bad:
        print(f"  {key[0]} rows={key[1]} {key[2]} share={key[3]:g} lowest={value:.4f}")

    print("\n### Candidate shares from the counts (scan first computes no more distances and loses no recall, every kind and seed)\n")
    print("| Data | Rows | Candidate T | Largest T with random filters only |")
    print("|---|---|---|---|")
    for data in DATA:
        for rows in SIZES:
            def holds(s: float, kinds=KINDS, data=data, rows=rows) -> bool:
                for kind in kinds:
                    cell = cells[(data, rows, kind, s)]
                    for w, c in zip(cell["walk"], cell["scanfirst"], strict=True):
                        if c["distancesPerQuery"] > w["distancesPerQuery"] or c["recall"] < w["recall"] - TIE:
                            return False
                return True
            print(f"| {data} | {rows:,} | {candidate(shares, holds)} | {candidate(shares, lambda s: holds(s, ['random']))} |")

    print("\n### Cells in which the walk scanned every search with every seed (its work before the scan is thrown away)\n")
    print("| Data | Rows | Filter | Shares | Distances thrown away per search | As a share of the scan |")
    print("|---|---|---|---|---|---|")
    for data in DATA:
        for rows in SIZES:
            for kind in KINDS:
                always = [s for s in shares if all(x["scanRate"] == 1.0 for x in cells[(data, rows, kind, s)]["walk"])]
                if not always:
                    continue
                waste = [mean((data, rows, kind, s), "walk", "beforeScanPerQuery") for s in always]
                part = [mean((data, rows, kind, s), "walk", "beforeScanPerQuery") / mean((data, rows, kind, s), "walk", "allowed") for s in always]
                print(f"| {data} | {rows:,} | {kind} | {', '.join(f'{s:g}' for s in always)} | {min(waste):,.0f} to {max(waste):,.0f} | "
                      f"{min(part):.2f} to {max(part):.1f} |")

    hinted = [(k, x) for k, v in cells.items() for x in v["hint"] if x["allowed"] <= 100]
    wrong = [k for k, x in hinted if x["distancesPerQuery"] != x["allowed"] or x["scanRate"] != 1.0]
    print(f"\nhint arm: cells and seeds with a count of at most ef = {len(hinted)}, of which not a scan alone: {len(wrong)}")
    short = sum(int(x["shortAnswers"]) for v in cells.values() for arm in v.values() for x in arm)
    print(f"short answers in all arms: {short}")


def timed() -> None:
    cells: dict[tuple, dict[int, dict[str, dict[str, float]]]] = defaultdict(lambda: defaultdict(dict))
    runs = sorted(p for p in (HERE / "timed").glob("r*/*/timed.tsv") if "invalid" not in p.parent.name)
    throttle = []
    for path in runs:
        rnd = int(path.parent.parent.name[1:])
        meta = json.loads((path.parent / "meta.json").read_text())
        throttle.append(meta["throttle_ms"] / meta["wall_ms"])
        for r in rows_of(path):
            key = (name(r["data"]), int(r["rows"]), r["filter"], float(r["share"]))
            cells[key][rnd][r["arm"]] = {k: float(r[k]) for k in ("recall", "p50us", "meanus", "p95us", "filterCallsPerQuery", "scanRate")}
    invalid = len(list((HERE / "timed").glob("r*/*.invalid*")))
    if not runs:
        print("\nTIMED no runs")
        return
    print(f"\nTIMED runs={len(runs)} invalidRunsKept={invalid} largestThrottleShareOfAValidRun={max(throttle):.4f}")
    shares = sorted({k[3] for k in cells}, reverse=True)

    def verdict(key: tuple) -> tuple[str, float, float, float, int]:
        ratios = [v["scanfirst"]["p50us"] / v["walk"]["p50us"] for _, v in sorted(cells[key].items())]
        n = len(ratios)
        if n < 3:
            word = "too few rounds"
        elif max(ratios) < 0.95:
            word = "faster"
        elif min(ratios) > 1.05:
            word = "slower"
        else:
            word = "no difference"
        return word, statistics.median(ratios), min(ratios), max(ratios), n

    for data in DATA:
        for rows in SIZES:
            keys = [k for k in cells if k[0] == data and k[1] == rows]
            if not keys:
                continue
            print(f"\n### {data}, {rows:,} rows (p50 per search in microseconds, medians of the rounds; ratio is scan first over walk)\n")
            print("| Filter | Share | Walk p50 | Scan first p50 | Ratio (range) | Rounds | Scan first is | Walk recall | Walk scanned | Walk filter calls | Scan filter calls |")
            print("|---|---|---|---|---|---|---|---|---|---|---|")
            for kind in KINDS:
                for s in shares:
                    key = (data, rows, kind, s)
                    if key not in cells:
                        continue
                    word, med, lo, hi, n = verdict(key)
                    per = cells[key].values()

                    def m(arm: str, col: str, per=per) -> float:
                        return statistics.median(v[arm][col] for v in per)
                    print(f"| {kind} | {s:g} | {m('walk', 'p50us'):,.0f} | {m('scanfirst', 'p50us'):,.0f} | {med:.2f} ({lo:.2f} to {hi:.2f}) | {n} | {word} | "
                          f"{m('walk', 'recall'):.4f} | {m('walk', 'scanRate'):.2f} | {m('walk', 'filterCallsPerQuery'):,.0f} | {m('scanfirst', 'filterCallsPerQuery'):,.0f} |")

    print("\n### Candidate shares from the timed runs (scan first faster or no different at every share at or below T, every kind, no recall lost)\n")
    print("| Data | Rows | Candidate T | Largest T with random filters only | Walk p50 over scan first p50 at or below T |")
    print("|---|---|---|---|---|")
    for data in DATA:
        for rows in SIZES:
            if not any(k[0] == data and k[1] == rows for k in cells):
                continue

            def holds(s: float, kinds=KINDS, data=data, rows=rows) -> bool:
                for kind in kinds:
                    key = (data, rows, kind, s)
                    if key not in cells or verdict(key)[0] not in ("faster", "no difference"):
                        return False
                    if any(v["scanfirst"]["recall"] < v["walk"]["recall"] - TIE for v in cells[key].values()):
                        return False
                return True
            t = candidate(shares, holds)
            gain = "-"
            if t != "-":
                g = [1 / verdict((data, rows, k, s))[1] for k in KINDS for s in shares if s <= float(t)]
                gain = f"{min(g):.2f} to {max(g):.1f}"
            alone = candidate(shares, lambda s: holds(s, ['random']))
            CANDIDATES[(data, rows)] = (t, alone)
            TIMED_CELLS.update({k: v for k, v in cells.items() if k[0] == data and k[1] == rows})
            print(f"| {data} | {rows:,} | {t} | {alone} | {gain} |")


def proposal() -> None:
    """Added after the runs, as a summary: the smallest candidate share of the six, and what scanning first changes at and below it."""
    t0 = min(float(t) for t, _ in CANDIDATES.values() if t != "-")
    print(f"\n### At and below T0={t0:g}, the smallest candidate share of the six: scan first against the walk\n")
    print("| Data | Rows | Candidate T, all filters | Candidate T, random only | Walk p50 over scan first p50 at shares up to T0 | "
          "Lowest share of walks that end in a scan there | Smallest break-even cost of one filter call |")
    print("|---|---|---|---|---|---|---|")
    for (data, rows), (t, alone) in CANDIDATES.items():
        gains, scanned, even = [], [], []
        for key, rounds in TIMED_CELLS.items():
            if key[0] != data or key[1] != rows or key[3] > t0:
                continue

            def m(arm: str, col: str, rounds=rounds) -> float:
                return statistics.median(v[arm][col] for v in rounds.values())
            gains.append(1 / statistics.median(v["scanfirst"]["p50us"] / v["walk"]["p50us"] for v in rounds.values()))
            scanned.append(m("walk", "scanRate"))
            more = m("scanfirst", "filterCallsPerQuery") - m("walk", "filterCallsPerQuery")
            if more > 0:
                even.append((m("walk", "p50us") - m("scanfirst", "p50us")) * 1000 / more)
        cost = f"{min(even):,.0f} ns" if even else "none (scan first asks no more often)"
        print(f"| {data} | {rows:,} | {t} | {alone} | {min(gains):.1f} to {max(gains):.1f} | {min(scanned):.2f} | {cost} |")
    worst, key = max((statistics.median(v["scanfirst"]["p50us"] / v["walk"]["p50us"] for v in r.values()), k) for k, r in TIMED_CELLS.items())
    print(f"\nlargest p50 ratio of scan first over walk in any cell: {worst:.1f} ({key[0]}, {key[1]:,} rows, {key[2]} filter, share {key[3]:g})")


if __name__ == "__main__":
    counts()
    timed()
    proposal()
