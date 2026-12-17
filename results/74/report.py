#!/usr/bin/env python3
"""Tabulate screen S47 (#74): the walk on SQ8 codes against the walk on RaBitQ codes of 1, 2 and 4 bits, from the result files of one folder.

    uv run --no-project python results/74/report.py results/screen/<run id> > results/74/analysis.txt

One folder per run (data x seed x architecture), one subfolder per arm (fp32, sq8, sq8sym, rabitq1, rabitq2, rabitq4) with arm.tsv and curve.tsv as
rust/examples/build642.rs writes them. The arms fp32, sq8 and sq8sym walk on SQ8 codes and differ in the construction (results/642); the arms
rabitq1, rabitq2 and rabitq4 build from fp32 and walk on RaBitQ codes (`graph.codes`). Every arm ranks its answer on the fp32 vectors. This script
sets no bar: it prints the recall@10 at the beam grid, the build time, the resident bytes after the build, and the kernel and CPU of each run. The
arms are compared at one beam: the smallest ef at which an arm reaches the recall of the fp32 arm minus 0.005 is printed as `ef at fp32 - 0.005`.
Everything is recomputed from arm.tsv and curve.tsv; summary.md of the job is not read.
"""

import sys
from pathlib import Path

ARMS = ("fp32", "sq8", "sq8sym", "rabitq1", "rabitq2", "rabitq4")
SHOWN = (10, 20, 40, 80, 140, 280, 560)
GAP = 0.005
folder = Path(sys.argv[1])


def tsv(path):
    lines = path.read_text(encoding="utf-8").splitlines()
    head = lines[0].split("\t")
    return [dict(zip(head, line.split("\t"))) for line in lines[1:]]


runs = {}
for d in sorted(p for p in folder.iterdir() if p.is_dir()):
    arms = {}
    for arm in ARMS:
        meta = tsv(d / arm / "arm.tsv")[0]
        curve = {int(r["ef"]): float(r["recall"]) for r in tsv(d / arm / "curve.tsv")}
        arms[arm] = (meta, curve)
    runs[d.name] = arms
print(f"runs: {len(runs)}")
for name, arms in runs.items():
    m = arms["fp32"][0]
    print(f"\n## {name}: {m['rows']} rows, dim {m['dim']}, seed {m['seed']}, {m['arch']}, {m['cpu']}")
    print("\n| Arm | kernel | build s | resident bytes after build | ef at fp32 - 0.005 |")
    print("|---|---|---|---|---|")
    target = max(arms["fp32"][1].values()) - GAP
    for arm in ARMS:
        meta, curve = arms[arm]
        reach = next((ef for ef in sorted(curve) if curve[ef] >= target), None)
        print(f"| {arm} | {meta['kernel']} | {meta['buildSeconds']} | {meta['heapAfterBuild']} | {reach if reach is not None else 'not reached'} |")
    print("\n| Arm | " + " | ".join(f"recall@10, ef {ef}" for ef in SHOWN) + " |")
    print("|---|" + "---|" * len(SHOWN))
    for arm in ARMS:
        curve = arms[arm][1]
        print(f"| {arm} | " + " | ".join(f"{curve[ef]:.4f}" for ef in SHOWN) + " |")
