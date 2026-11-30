"""Tables and verdicts of the timed study of filterScanBelow 0.02 against the default 0 (tiervec#12), from the result files.

Usage: uv run --no-project python -I analyze.py DIR   (DIR holds timed/r<round>/<layout>-<data>-<rows>/)
"""

import json
import statistics
import sys
from pathlib import Path

ROUNDS = 3
SHARES = [0.001, 0.005, 0.01, 0.015, 0.02, 0.03, 0.05, 0.1, 0.5]
KINDS = ["random", "positive", "negative"]
LAYOUTS = [("single", d, n) for n in (10000, 100000) for d in ("sift128", "dbpedia768", "dbpedia1536")]
LAYOUTS += [("tier8", d, 100000) for d in ("sift128", "dbpedia768", "dbpedia1536")]
LAYOUTS.sort(key=lambda x: (x[0], x[2], ["sift128", "dbpedia768", "dbpedia1536"].index(x[1])))
MEASURES = {"p50": "p50us", "mean": "meanus", "p95": "p95us"}


def valid(meta):
    return (
        meta["rc"] == 0
        and meta["throttle_ms"] * 100 <= meta["wall_ms"]
        and meta["other_cpu_ms"] * 5 <= meta["wall_ms"]
    )


def read(root):
    cells, runs, invalid = {}, [], []
    for rnd in range(1, ROUNDS + 1):
        for directory in sorted((root / "timed" / f"r{rnd}").glob("*")):
            meta_file = directory / "meta.json"
            if not meta_file.is_file():
                continue
            meta = json.loads(meta_file.read_text())
            if ".invalid" in directory.name or not valid(meta):
                invalid.append(f"r{rnd}/{directory.name}")
                continue
            runs.append((rnd, meta))
            rows = [line.split("\t") for line in (directory / "timed.tsv").read_text().splitlines()]
            for values in rows[1:]:
                row = dict(zip(rows[0], values, strict=True))
                key = (meta["layout"], meta["set"], meta["rows"], row["filter"], float(row["share"]))
                cells.setdefault(key, {}).setdefault(rnd, {})[row["arm"]] = row
    return cells, runs, invalid


def verdict(ratios):
    if len(ratios) < ROUNDS:
        return "incomplete"
    if all(x < 0.95 for x in ratios):
        return "faster"
    if all(x > 1.05 for x in ratios):
        return "slower"
    return "same"


def judge(rounds):
    out = {"rounds": len(rounds)}
    for name, column in MEASURES.items():
        ratios = [float(r["below"][column]) / float(r["walk"][column]) for r in rounds.values()]
        out[name] = statistics.median(ratios)
        out[name + "_all"] = ratios
        out[name + "_verdict"] = verdict(ratios)
    out["recall_diff"] = min(float(r["below"]["recall"]) - float(r["walk"]["recall"]) for r in rounds.values())
    first = next(iter(rounds.values()))
    out["recall_walk"] = float(first["walk"]["recall"])
    out["recall_below"] = float(first["below"]["recall"])
    out["first_rate"] = float(first["below"]["scanFirstRate"])
    out["first_queries"] = float(first["below"]["scanFirstQueries"])
    out["walk_ends"] = float(first["walk"]["scanRate"])
    out["below_ends"] = float(first["below"]["scanRate"])
    for arm in ("walk", "below"):
        for name, column in MEASURES.items():
            out[f"{arm}_{name}_us"] = statistics.median(float(r[arm][column]) for r in rounds.values())
    return out


def span(values, digits=2):
    if not values:
        return "no data"
    low, high = f"{min(values):.{digits}f}", f"{max(values):.{digits}f}"
    return low if low == high else f"{low} to {high}"


def counts(judged, measure):
    tally = {v: 0 for v in ("faster", "same", "slower", "incomplete")}
    for j in judged:
        tally[j[measure + "_verdict"]] += 1
    text = f"{tally['faster']} / {tally['same']} / {tally['slower']}"
    return text + (f" ({tally['incomplete']} incomplete)" if tally["incomplete"] else "")


def label(layout, data, rows):
    kind = "one graph" if layout == "single" else "tier, 8 segments"
    return f"{data} | {rows:,} | {kind}"


def main():
    root = Path(sys.argv[1])
    cells, runs, invalid = read(root)
    judged = {key: judge(rounds) for key, rounds in cells.items()}
    expected = [(*lay, kind, share) for lay in LAYOUTS for kind in KINDS for share in SHARES]
    missing = [key for key in expected if key not in judged or judged[key]["rounds"] < ROUNDS]
    have = [key for key in expected if key in judged]
    full = [key for key in have if judged[key]["rounds"] >= ROUNDS]

    print(f"runs valid: {len(runs)} of {ROUNDS * len(LAYOUTS)}; invalid directories: {len(invalid)} {' '.join(invalid)}")
    print(f"cells with {ROUNDS} rounds: {len(full)} of {len(expected)}")
    if runs:
        temps = [m["start_pkg_c"] for _, m in runs if m["start_pkg_c"] is not None]
        print(f"start temperature C: {span(temps, 0)}; throttle ms: {span([m['throttle_ms'] for _, m in runs], 0)}")
        share_other = [m["other_cpu_ms"] / m["wall_ms"] for _, m in runs]
        print(f"other processes on cores 6 and 7, share of one core: {span(share_other, 3)}")

    print("\n== Pass rule ==")
    worst = min((judged[k]["recall_diff"] for k in have), default=float("nan"))
    bad_recall = [k for k in have if judged[k]["recall_diff"] < -0.001 - 1e-9]
    print(f"1 recall: smallest recall difference (0.02 minus default) {worst:+.4f}; cells below -0.001: {len(bad_recall)}")
    slower = [k for k in full if "slower" in (judged[k]["p50_verdict"], judged[k]["mean_verdict"])]
    print(f"2 no cost: cells slower in p50 or mean: {len(slower)}")
    low = [k for k in expected if k[4] <= 0.01]
    not_faster = [k for k in low if k in full and judged[k]["p50_verdict"] != "faster"]
    print(f"3 gain: cells at shares up to 0.01 that are not faster in p50: {len(not_faster)} (of {sum(k in full for k in low)} complete)")
    if bad_recall or slower or not_faster:
        outcome = "NOT PASSED"
    elif missing:
        outcome = "NOT PASSED (incomplete)"
    else:
        outcome = "PASSED"
    print(f"outcome: {outcome}")
    for title, keys in (("recall", bad_recall), ("slower", slower), ("not faster", not_faster)):
        for k in keys:
            j = judged[k]
            print(
                f"  {title}: {' '.join(map(str, k))}: p50 ratios {' '.join(f'{x:.3f}' for x in j['p50_all'])}, mean ratios "
                f"{' '.join(f'{x:.3f}' for x in j['mean_all'])}, scan from start {j['first_queries']:.3f}, recall diff {j['recall_diff']:+.4f}"
            )

    print("\n== By share, all layouts, data sets, sizes, and filter kinds ==")
    print("speed = default time / 0.02 time (median over rounds), above 1: 0.02 is faster; counts are faster / same / slower cells\n")
    print("| Share | Segments scanned from the start | p50 speed | mean speed | p95 speed | Cells by p50 | Cells by mean |")
    print("|---|---|---|---|---|---|---|")
    for share in SHARES:
        keys = [k for k in have if k[4] == share]
        js = [judged[k] for k in keys]
        print(
            f"| {share} | {span([j['first_rate'] for j in js])} | {span([1 / j['p50'] for j in js])} | "
            f"{span([1 / j['mean'] for j in js])} | {span([1 / j['p95'] for j in js])} | {counts(js, 'p50')} | {counts(js, 'mean')} |"
        )

    print("\n== By data set, size, and layout (all filter kinds) ==\n")
    print(
        "| Data | Rows | Layout | p50 speed, shares up to 0.01 | p50 speed, 0.015 to 0.03 | p50 speed, 0.05 and above | "
        "Queries with a scan from the start at 0.02 | Slower cells (p50 or mean) | Lowest recall difference |"
    )
    print("|---|---|---|---|---|---|---|---|---|")
    for lay in LAYOUTS:
        keys = [k for k in have if k[:3] == lay]
        if not keys:
            continue

        def speed(keep, keys=keys):
            return span([1 / judged[k]["p50"] for k in keys if keep(k[4])])

        print(
            f"| {label(*lay)} | {speed(lambda s: s <= 0.01)} | {speed(lambda s: 0.01 < s <= 0.03)} | {speed(lambda s: s >= 0.05)} | "
            f"{span([judged[k]['first_queries'] for k in keys if k[4] == 0.02])} | {sum(k in slower for k in keys)} | "
            f"{min(judged[k]['recall_diff'] for k in keys):+.4f} |"
        )

    print("\n== Every cell ==")
    header = (
        "layout data rows filter share rounds walk_p50us below_p50us walk_meanus below_meanus ratio_p50 ratio_mean ratio_p95 "
        "p50 mean recall_walk recall_below scan_first_segments scan_first_queries walk_ends_in_scan below_ends_in_scan"
    )
    print(header.replace(" ", "\t"))
    for k in have:
        j = judged[k]
        values = [
            *map(str, k),
            str(j["rounds"]),
            *(f"{j[x]:.1f}" for x in ("walk_p50_us", "below_p50_us", "walk_mean_us", "below_mean_us")),
            *(f"{j[x]:.3f}" for x in MEASURES),
            j["p50_verdict"],
            j["mean_verdict"],
            *(f"{j[x]:.4f}" for x in ("recall_walk", "recall_below", "first_rate", "first_queries", "walk_ends", "below_ends")),
        ]
        print("\t".join(values))


if __name__ == "__main__":
    main()
