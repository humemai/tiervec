"""The tables and the verdicts of the walk-first check of issue #298, in either port.

Usage: uv run --no-project python -I analyze.py OUTDIR [--min-rounds 10]

Reads every `OUTDIR/r*/*.tsv` that `rust/examples/scan_below.rs` or `src/bench/java/ai/humem/tiervec/ScanBelow.java`
wrote with `--walk-first 1` (one file per round and layout) and prints the pass rule of `README.md`, a table by share,
and every cell. Standard library only. It is the analysis of `results/280` and `results/298` with two changes: arm B is
0.02 with walk first, and rule 3 counts only the cells whose walk at 0 asks the filter more than the walk-first budget.
"""

import csv
import glob
import os
import random
import statistics
import sys
from collections import defaultdict

ARMS = ("A", "B", "Z")
MEASURES = ("p50_us", "mean_us", "p95_us")
EF = 100
WALK_FIRST = 5  # the filter calls per ef that a walk first may spend before the sample (WALK_FIRST in both ports)


def budget(label):
    """The walk-first budget of filter calls per search of a layout: per segment, and 8 segments in a tier of 8."""
    return WALK_FIRST * EF * (8 if label.startswith("tier8") else 1)


def interval(values, resamples=10000, seed=1):
    """The median and the 2.5 and 97.5 percent points of the resampled medians."""
    r = random.Random(seed)
    meds = sorted(statistics.median(r.choices(values, k=len(values))) for _ in range(resamples))
    return statistics.median(values), meds[int(0.025 * resamples) - 1], meds[int(0.975 * resamples) - 1]


def verdict(lo, hi):
    if hi < 0.95:
        return "faster"
    if lo > 1.05:
        return "slower"
    return "same"


def main(argv):
    if not argv or argv[0].startswith("-"):
        print(__doc__.strip(), file=sys.stderr)
        return 2
    out, min_rounds = argv[0], 10
    if len(argv) == 3 and argv[1] == "--min-rounds":
        min_rounds = int(argv[2])
    files = sorted(glob.glob(os.path.join(out, "r*", "*.tsv")))
    if not files:
        print(f"no rows under {out}/r*/", file=sys.stderr)
        return 2
    # (label, kind, share) -> round -> arm -> measure -> [value per pass]
    cells = defaultdict(lambda: defaultdict(lambda: defaultdict(lambda: defaultdict(list))))
    allowed = {}
    for f in files:
        with open(f, newline="") as fh:
            for row in csv.DictReader(fh, delimiter="\t"):
                key = (row["label"], row["kind"], float(row["share"]))
                allowed[key] = int(row["allowed"])
                arm = cells[key][int(row["round"])][row["arm"]]
                for m in MEASURES + ("recall", "scanned", "calls_per_search"):
                    arm[m].append(float(row[m]))

    lines, results = [], []
    for key in sorted(cells, key=lambda k: (k[0], k[1], k[2])):
        rounds = cells[key]
        full = sorted(r for r in rounds if all(rounds[r][a]["p50_us"] for a in ARMS))
        res = {"key": key, "rounds": len(full)}
        if not full:
            results.append(res)
            continue
        for m in MEASURES:
            per = {a: [statistics.median(rounds[r][a][m]) for r in full] for a in ARMS}
            res[m] = {a: statistics.median(per[a]) for a in ARMS}
            res[m + ":B"] = interval([b / a for a, b in zip(per["A"], per["B"])])
            res[m + ":Z"] = interval([z / a for a, z in zip(per["A"], per["Z"])])
        for m in ("recall", "scanned", "calls_per_search"):
            res[m] = {a: statistics.mean(v for r in full for v in rounds[r][a][m]) for a in ARMS}
        results.append(res)

    done = [r for r in results if r["rounds"] >= min_rounds]
    short = [r for r in results if r["rounds"] < min_rounds]
    have = [r for r in results if r["rounds"] > 0]
    recall_bad = [r for r in have if r["recall"]["B"] < r["recall"]["A"] - 0.001]
    slower = [r for r in have if "slower" in (verdict(*r["p50_us:B"][1:]), verdict(*r["mean_us:B"][1:]))]
    small = [r for r in have if r["key"][2] <= 0.01]
    low = [r for r in small if r["calls_per_search"]["A"] > budget(r["key"][0])]
    within = [r for r in small if r not in low]
    not_faster = [r for r in low if verdict(*r["p50_us:B"][1:]) != "faster"]

    def aa_clean(r):
        _, lo, hi = r["p50_us:Z"]
        return lo <= 1.0 <= hi or (lo >= 0.97 and hi <= 1.03)

    aa_bad = [r for r in have if not aa_clean(r)]
    lines.append(f"files: {len(files)}; cells: {len(results)}; cells with at least {min_rounds} rounds: {len(done)}")
    lines.append("")
    lines.append("== Pass rule (B = 0.02 with walk first) ==")
    lines.append(f"1 recall: cells where recall@10 of B is below recall@10 at 0 minus 0.001: {len(recall_bad)}")
    lines.append(f"2 no cost: cells slower in p50 or mean: {len(slower)}")
    lines.append(
        f"3 gain: cells at shares up to 0.01 whose walk at 0 asks the filter more than the budget, not faster in p50: "
        f"{len(not_faster)} (of {len(low)})"
    )
    lines.append(
        "  cells at shares up to 0.01 whose walk at 0 ends within the budget (rule 2 covers them): "
        + (", ".join(f"{r['key'][0]} {r['key'][1]} {r['key'][2]:g} ({r['calls_per_search']['A']:.0f} calls)" for r in within) or "none")
    )
    lines.append(f"A/A control: cells whose 0 against 0 interval (p50) neither holds 1.0 nor lies within 0.97 to 1.03: {len(aa_bad)} (of {len(have)})")
    if short:
        outcome = f"INCOMPLETE: {len(short)} cells have fewer than {min_rounds} rounds"
    elif len(aa_bad) > 0.1 * len(have):
        outcome = "NOT REPORTABLE: the A/A control is out of band in more than a tenth of the cells"
    elif recall_bad or slower or not_faster:
        outcome = "NOT PASSED"
    else:
        outcome = "PASSED"
    lines.append(f"outcome: {outcome}")
    lines.append("")
    lines.append("== By share, all layouts, data sets, and filter kinds ==")
    lines.append("speed = time at 0 / time of B (median over rounds of the per-round ratio), above 1: B is faster;")
    lines.append("cells are counted faster / same / slower when the 95 percent interval of the ratio is below 0.95 / neither / above 1.05")
    lines.append("")
    lines.append("| Share | Searches with calls >= rows (B) | p50 speed | mean speed | p95 speed | Cells by p50 | Cells by mean |")
    lines.append("|---|---|---|---|---|---|---|")
    for share in sorted({r["key"][2] for r in have}):
        rs = [r for r in have if r["key"][2] == share]

        def rng(vals, fmt="{:.2f}"):
            return f"{fmt.format(min(vals))} to {fmt.format(max(vals))}"

        def count(m):
            v = [verdict(*r[m + ":B"][1:]) for r in rs]
            return f"{v.count('faster')} / {v.count('same')} / {v.count('slower')}"

        lines.append(
            f"| {share:g} | {rng([r['scanned']['B'] for r in rs])} | {rng([1 / r['p50_us:B'][0] for r in rs])} | "
            f"{rng([1 / r['mean_us:B'][0] for r in rs])} | {rng([1 / r['p95_us:B'][0] for r in rs])} | {count('p50_us')} | {count('mean_us')} |"
        )
    lines.append("")
    lines.append("== Every cell ==")
    head = ["layout", "filter", "share", "allowed", "rounds", "A_p50us", "B_p50us", "A_meanus", "B_meanus", "ratio_p50 [95% interval]",
            "ratio_mean [95% interval]", "ratio_p95", "aa_p50 [95% interval]", "p50", "mean", "recall_A", "recall_B", "calls_A", "calls_B"]
    lines.append("\t".join(head))
    for r in results:
        label, kind, share = r["key"]
        if not r["rounds"]:
            lines.append(f"{label}\t{kind}\t{share:g}\t{allowed[r['key']]}\t0")
            continue

        def iv(t):
            return f"{t[0]:.3f} [{t[1]:.3f}, {t[2]:.3f}]"

        lines.append("\t".join([
            label, kind, f"{share:g}", str(allowed[r["key"]]), str(r["rounds"]),
            f"{r['p50_us']['A']:.1f}", f"{r['p50_us']['B']:.1f}", f"{r['mean_us']['A']:.1f}", f"{r['mean_us']['B']:.1f}",
            iv(r["p50_us:B"]), iv(r["mean_us:B"]), f"{r['p95_us:B'][0]:.3f}", iv(r["p50_us:Z"]),
            verdict(*r["p50_us:B"][1:]), verdict(*r["mean_us:B"][1:]),
            f"{r['recall']['A']:.4f}", f"{r['recall']['B']:.4f}",
            f"{r['calls_per_search']['A']:.0f}", f"{r['calls_per_search']['B']:.0f}",
        ]))
    print("\n".join(lines))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
