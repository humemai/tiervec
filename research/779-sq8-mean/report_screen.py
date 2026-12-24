# Screen S48 (issue #779): the bars of screen S33 (issue #562) for SQ8 codes with and without the mean of the segment subtracted.
# Usage: report_screen.py DIR. DIR holds one folder per data set and seed (quant-sq8-centered-NAME-seed-N), each with the folders of the arms (s33.tsv in each).
# Bar 1: the arm reaches recall@10 of 0.95 and of 0.99 on all queries at some ef of the grid. Bar 2: at the first ef that reaches the target,
# at most 1.5 times the code distances of the rescored walk without the mean (arm fp32) at its own first ef. Prints markdown.
import csv
import sys
from pathlib import Path

ARMS = ["fp32", "fp32-centered", "fp32-only", "fp32-only-centered", "sq8sym", "sq8sym-centered"]
NAMES = {
    "fp32": "sq8 with rescore, fp32 build",
    "fp32-centered": "sq8 centered with rescore, fp32 build",
    "fp32-only": "sq8Only, fp32 build",
    "fp32-only-centered": "sq8Only centered, fp32 build",
    "sq8sym": "sq8 with rescore, build on codes",
    "sq8sym-centered": "sq8 centered with rescore, build on codes",
}


def rows(path):
    with open(path) as f:
        return list(csv.DictReader(f, delimiter="\t"))


def first(curve, target):
    return next((r for r in curve if float(r["recall"]) >= target), None)


def main():
    root = Path(sys.argv[1])
    print(
        "| set, seed | arm | largest recall@10 | ef for 0.95 | code distances | times `fp32` | ef for 0.99 | code distances | times `fp32` | largest score error |"
    )
    print("|---|---|---|---|---|---|---|---|---|---|")
    for run in sorted(p for p in root.iterdir() if p.is_dir()):
        curves = {a: rows(run / a / "s33.tsv") for a in ARMS if (run / a / "s33.tsv").exists()}
        for arm, curve in curves.items():
            cells = [run.name.removeprefix("quant-sq8-centered-"), NAMES[arm], f"{max(float(r['recall']) for r in curve):.4f}"]
            for target in (0.95, 0.99):
                mine, base = first(curve, target), first(curves.get("fp32", []), target)
                if mine is None:
                    cells += ["not reached", "-", "-"]
                    continue
                ratio = f"{float(mine['codeDistances']) / float(base['codeDistances']):.2f}" if base else "-"
                cells += [mine["ef"], f"{float(mine['codeDistances']):.0f}", ratio]
            cells.append(f"{max(float(r['largestScoreError']) for r in curve):.4f}")
            print("| " + " | ".join(cells) + " |")


main()
