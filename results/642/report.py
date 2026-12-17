#!/usr/bin/env python3
"""Judge screens S45 and S46 (#642) by their three bars from the result files of one folder of results/screen/.

    uv run --no-project python results/642/report.py results/screen/50058834316 > results/642/analysis.txt

Per run (folders: data x seed, and for S46 also the architecture), for fp16 and sq8 (and sq8sym when the folders have that arm) against fp32:
Bar 1: the largest recall@10 deficit over the ef grid is at most 0.005.
Bar 2: the build time is at most 2.0 times that of fp32.
Bar 3: the bytes per vector that construction reads are at most 0.51 (fp16) and 0.30 (sq8 and sq8sym) times those of fp32.
An arm passes a bar only when it holds in all runs of one architecture. The Rust screen (S46) writes the columns `arch`, `kernel`, and `cpu` to
arm.tsv: runs are judged per architecture, and the kernel that ran and the CPU are printed beside the verdict. Everything is recomputed from
arm.tsv and curve.tsv; summary.md of the job is not read.
"""

import sys
from pathlib import Path

BOUND1, BOUND2 = 0.005, 2.0
BOUND3 = {"fp16": 0.51, "sq8": 0.30, "sq8sym": 0.30}
folder = Path(sys.argv[1])


def tsv(path):
    lines = path.read_text(encoding="utf-8").splitlines()
    head = lines[0].split("\t")
    return [dict(zip(head, line.split("\t"))) for line in lines[1:]]


dirs = sorted(p for p in folder.iterdir() if p.is_dir())
# the fourth arm is read when every run has it
ALL = ("fp32", "fp16", "sq8") + (("sq8sym",) if dirs and all((d / "sq8sym" / "arm.tsv").exists() for d in dirs) else ())
TESTED = ALL[1:]
runs = {}
for d in dirs:
    arms = {}
    for arm in ALL:
        meta = tsv(d / arm / "arm.tsv")[0]
        curve = {int(r["ef"]): float(r["recall"]) for r in tsv(d / arm / "curve.tsv")}
        arms[arm] = (meta, curve)
    runs[d.name] = arms
print(f"runs: {len(runs)}")
print("\nWhat each folder holds (the job name is the matrix entry; dim is what the program wrote to arm.tsv)")
print("| Run | rows | dim | seed | data sha256 (vectors, first 12) |")
print("|---|---|---|---|---|")
for name, arms in runs.items():
    m = arms["fp32"][0]
    sha = (folder / name / "data.sha256").read_text(encoding="utf-8").split()[0][:12]
    print(f"| {name} | {m['rows']} | {m['dim']} | {m['seed']} | {sha} |")

RUST = bool(runs) and all("kernel" in a[arm][0] for a in runs.values() for arm in ALL)
if RUST:
    print("\nThe kernel that ran in each arm and the CPU (written by the program)")
    print("| Run | Arch | CPU | " + " | ".join(f"{arm} kernel" for arm in ALL) + " |")
    print("|---|---|---|" + "---|" * len(ALL))
    for name, arms in runs.items():
        m = arms["fp32"][0]
        print(f"| {name} | {m['arch']} | {m['cpu']} | " + " | ".join(arms[arm][0]["kernel"] for arm in ALL) + " |")


def first_ef(curve, target):
    for ef in sorted(curve):
        if curve[ef] >= target:
            return ef
    return -1


def judge(runs, title):
    n = len(runs)
    if title:
        print(f"\n## {title}: {n} runs")
    held = {(a, b): 0 for a in TESTED for b in (1, 2, 3)}
    print("\nPer run")
    print("| Run | Arm | Bar 1 largest deficit | Bar 2 build time ratio | Bar 3 bytes ratio | Bars held |")
    print("|---|---|---|---|---|---|")
    for name, arms in runs.items():
        base_meta, base_curve = arms["fp32"]
        for arm in TESTED:
            meta, curve = arms[arm]
            assert sorted(curve) == sorted(base_curve)
            deficit = max(base_curve[e] - curve[e] for e in base_curve)
            time_ratio = float(meta["buildSeconds"]) / float(base_meta["buildSeconds"])
            byte_ratio = float(meta["constructionReadBytesPerVector"]) / float(
                base_meta["constructionReadBytesPerVector"]
            )
            ok = (deficit <= BOUND1, time_ratio <= BOUND2, byte_ratio <= BOUND3[arm])
            for i, o in enumerate(ok, 1):
                held[(arm, i)] += o
            print(
                f"| {name} | {arm} | {deficit:.4f} | {time_ratio:.2f} | {byte_ratio:.3f} | {','.join(str(i) for i, o in enumerate(ok, 1) if o) or 'none'} |"
            )

    print("\nRuns where each bar held")
    print("| Arm | Bar 1 | Bar 2 | Bar 3 | Verdict |")
    print("|---|---|---|---|---|")
    for arm in TESTED:
        cells = [held[(arm, b)] for b in (1, 2, 3)]
        print(
            f"| {arm} | {cells[0]} of {n} | {cells[1]} of {n} | {cells[2]} of {n} | {'pass' if all(c == n for c in cells) else 'miss'} |"
        )

    print(
        "\nReported, not judged: first ef that reaches recall 0.95 and 0.99, build seconds, heap after the build, heap peak (bytes)"
    )
    print("| Run | Arm | ef at 0.95 | ef at 0.99 | build s | heap after build | heap peak |")
    print("|---|---|---|---|---|---|---|")
    for name, arms in runs.items():
        for arm in ALL:
            meta, curve = arms[arm]
            print(
                f"| {name} | {arm} | {first_ef(curve, 0.95)} | {first_ef(curve, 0.99)} | {meta['buildSeconds']} | {meta['heapAfterBuild']} | {meta['heapPeakDuringBuild']} |"
            )

    print("\nMeans over the runs against fp32 (reported)")
    for arm in TESTED:
        t = [float(a[arm][0]["buildSeconds"]) / float(a["fp32"][0]["buildSeconds"]) for a in runs.values()]
        hp = [
            float(a[arm][0]["heapPeakDuringBuild"]) / float(a["fp32"][0]["heapPeakDuringBuild"]) for a in runs.values()
        ]
        ha = [float(a[arm][0]["heapAfterBuild"]) / float(a["fp32"][0]["heapAfterBuild"]) for a in runs.values()]
        print(
            f"{arm}: build time {min(t):.2f} to {max(t):.2f} (mean {sum(t) / n:.2f}); heap after build {min(ha):.3f} to {max(ha):.3f}; heap peak {min(hp):.3f} to {max(hp):.3f}"
        )


if RUST:
    # one verdict per architecture and per kernel set: a result of one CPU says nothing about another
    groups = {}
    for name, arms in runs.items():
        key = (arms["fp32"][0]["arch"], tuple(arms[arm][0]["kernel"] for arm in ALL))
        groups.setdefault(key, {})[name] = arms
    for (arch, kernels), g in sorted(groups.items()):
        judge(g, f"Architecture {arch}, kernels " + ", ".join(f"{a} {k}" for a, k in zip(ALL, kernels)))
else:
    judge(runs, "")
