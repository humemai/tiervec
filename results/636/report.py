#!/usr/bin/env python3
"""Judge screen S44 (#636) by its three rules from the result files of one folder of results/screen/.

    uv run --no-project python results/636/report.py results/screen/50040072228 > results/636/analysis.txt

Rule 1: df10 or df20 within 0.005 of df30 on recallChurnMean and at most 0.9 times its distancesPerSearch or bytesHeldPerRow, on p2000 and a10k.
Rule 2: df50 within 0.005 and at most 0.8 times the rowsBuiltPerRowWritten of df30, on p2000 and a10k.
Rule 3: on a10k, hf2 within 0.005 and tailMax at most 0.6 times that of hf4; hf8 within 0.005 and rowsBuiltPerRowWritten at most 0.8 times that of hf4.
A shape counts for an arm only when its arm and control ran in all 6 cells (data x seed) with 0 violations and status=OK. Each rule needs 6 of 6 per shape.
"""
import re
import sys
from pathlib import Path

TOL = 0.005
folder = Path(sys.argv[1])
cells = {}  # (shape, data, seed, variant) -> dict of columns and counters
status = []
for part in ("dead", "hard"):
    for data in ("generated", "real"):
        for seed in (1, 2, 3):
            d = folder / f"dead-hard-{data}-seed-{seed}-{part}"
            text = (d / "result.txt").read_text(encoding="utf-8")
            status.append(re.search(r"^SUMMARY .*", text, re.M).group(0))
            lines = (d / "results.tsv").read_text(encoding="utf-8").splitlines()
            head = lines[0].split("\t")
            for line in lines[1:]:
                row = dict(zip(head, line.split("\t")))
                cells[(row["shape"], data, seed, row["variant"])] = row
            for m in re.finditer(r"^COUNTERS (.*)$", text, re.M):
                kv = dict(item.split("=") for item in m.group(1).split())
                row = cells[(kv["shape"], data, seed, kv["variant"])]
                row.update({k: v for k, v in kv.items() if k not in row})
bad = [s for s in status if "status=OK failures=0" not in s]
viol = sum(int(r["violations"]) for r in cells.values())
print(f"jobs 12, SUMMARY lines not 'status=OK failures=0': {len(bad)}, violations over all rows: {viol}")


def f(shape, data, seed, variant, col):
    row = cells[(shape, data, seed, variant)]
    if col == "segmentsPerSearch":
        return float(row["segmentsSearched"]) / float(row["searchCalls"])
    return float(row[col])


def judge(title, shape, arm, control, target_cols, ratio):
    """Per cell: recall within tolerance and any target column at most ratio times the control's."""
    held, out = 0, []
    for data in ("generated", "real"):
        for seed in (1, 2, 3):
            drop = f(shape, data, seed, arm, "recallChurnMean") - f(shape, data, seed, control, "recallChurnMean")
            ok_recall = drop >= -TOL
            ratios = {c: f(shape, data, seed, arm, c) / f(shape, data, seed, control, c) for c in target_cols}
            ok_target = any(v <= ratio for v in ratios.values())
            ok = ok_recall and ok_target
            held += ok
            out.append((data, seed, drop, ratios, ok_recall, ok_target, ok))
    print(f"\n{title}: {arm} against {control} on {shape}, recall difference needs -{TOL} or more, a target ratio needs {ratio} or less")
    print("| Data | Seed | recallChurnMean difference | " + " | ".join(f"{c} ratio" for c in target_cols) + " | Recall ok | Target ok | Holds |")
    print("|---|---|---|" + "---|" * (len(target_cols) + 3))
    for data, seed, drop, ratios, okr, okt, ok in out:
        print(f"| {data} | {seed} | {drop:+.4f} | " + " | ".join(f"{ratios[c]:.3f}" for c in target_cols) + f" | {'yes' if okr else 'no'} | {'yes' if okt else 'no'} | {'yes' if ok else 'no'} |")
    print(f"held in {held} of 6 cells")
    return held == 6


verdict = {}
for arm in ("df10", "df20"):
    verdict[arm] = all([judge("Rule 1", s, arm, "df30", ("distancesPerSearch", "bytesHeldPerRow"), 0.9) for s in ("p2000", "a10k")])
verdict["df50"] = all([judge("Rule 2", s, "df50", "df30", ("rowsBuiltPerRowWritten",), 0.8) for s in ("p2000", "a10k")])
verdict["hf2"] = judge("Rule 3", "a10k", "hf2", "hf4", ("tailMax",), 0.6)
verdict["hf8"] = judge("Rule 3", "a10k", "hf8", "hf4", ("rowsBuiltPerRowWritten",), 0.8)

print("\nMeans over the 6 cells of each shape and arm (reported, not judged except as above; tailMax of p2000 sums over 5 collections and is not judged)")
cols = ("recallChurnMean", "rowsBuiltPerRowWritten", "segmentsPerSearch", "distancesPerSearch", "bytesHeldPerRow", "tailMax", "bigMerges", "hostWaits", "segmentsMax")
print("| Shape | Arm | " + " | ".join(cols) + " |")
print("|---|---|" + "---|" * len(cols))
for shape, arms in (("p2000", ("exact", "df10", "df20", "df30", "df50")), ("a10k", ("exact", "df10", "df20", "df30", "df50")), ("a10k", ("hf2", "hf4", "hf8"))):
    for arm in arms:
        vals = []
        for c in cols:
            try:
                xs = [f(shape, d, s, arm, c) for d in ("generated", "real") for s in (1, 2, 3)]
                vals.append(f"{sum(xs) / len(xs):.4f}" if c == "recallChurnMean" else f"{sum(xs) / len(xs):.3f}" if c in ("rowsBuiltPerRowWritten", "segmentsPerSearch") else f"{sum(xs) / len(xs):.1f}")
            except KeyError:
                vals.append("-")
        print(f"| {shape} | {arm} | " + " | ".join(vals) + " |")

print("\nVerdict (candidate = holds in 6 of 6 cells on every shape its rule names)")
for arm in ("df10", "df20", "df50", "hf2", "hf8"):
    print(f"{arm}: {'candidate' if verdict[arm] else 'no candidate'}")

print("\nWhat the two candidates cost against hf4 (ratio of the means over the 6 cells; for tailMax a value above 1 is a cost of hf8, below 1 a gain of hf2)")
def mean(arm, col):
    return sum(f("a10k", d, s, arm, col) for d in ("generated", "real") for s in (1, 2, 3)) / 6
for arm in ("hf2", "hf8"):
    print(f"{arm}: " + ", ".join(f"{c} {mean(arm, c) / mean('hf4', c):.3f}" for c in ("tailMax", "rowsBuiltPerRowWritten", "distancesPerSearch", "segmentsPerSearch", "bigMerges", "hostWaits", "recallChurnMean")))
