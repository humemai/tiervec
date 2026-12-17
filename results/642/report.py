#!/usr/bin/env python3
"""Judge screen S45 (#642) by its three bars from the result files of one folder of results/screen/.

    uv run --no-project python results/642/report.py results/screen/50058834316 > results/642/analysis.txt

Per run (6 folders: data x seed), for fp16 and sq8 against fp32:
Bar 1: the largest recall@10 deficit over the ef grid is at most 0.005.
Bar 2: the build time is at most 2.0 times that of fp32.
Bar 3: the bytes per vector that construction reads are at most 0.51 (fp16) and 0.30 (sq8) times those of fp32.
An arm passes a bar only when it holds in all 6 runs. Everything is recomputed from arm.tsv and curve.tsv; summary.md of the job is not read.
"""
import sys
from pathlib import Path

BOUND1, BOUND2 = 0.005, 2.0
BOUND3 = {"fp16": 0.51, "sq8": 0.30}
folder = Path(sys.argv[1])


def tsv(path):
    lines = path.read_text(encoding="utf-8").splitlines()
    head = lines[0].split("\t")
    return [dict(zip(head, line.split("\t"))) for line in lines[1:]]


runs = {}
for d in sorted(p for p in folder.iterdir() if p.is_dir()):
    arms = {}
    for arm in ("fp32", "fp16", "sq8"):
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


def first_ef(curve, target):
    for ef in sorted(curve):
        if curve[ef] >= target:
            return ef
    return -1


held = {(a, b): 0 for a in ("fp16", "sq8") for b in (1, 2, 3)}
print("\nPer run")
print("| Run | Arm | Bar 1 largest deficit | Bar 2 build time ratio | Bar 3 bytes ratio | Bars held |")
print("|---|---|---|---|---|---|")
for name, arms in runs.items():
    base_meta, base_curve = arms["fp32"]
    for arm in ("fp16", "sq8"):
        meta, curve = arms[arm]
        assert sorted(curve) == sorted(base_curve)
        deficit = max(base_curve[e] - curve[e] for e in base_curve)
        time_ratio = float(meta["buildSeconds"]) / float(base_meta["buildSeconds"])
        byte_ratio = float(meta["constructionReadBytesPerVector"]) / float(base_meta["constructionReadBytesPerVector"])
        ok = (deficit <= BOUND1, time_ratio <= BOUND2, byte_ratio <= BOUND3[arm])
        for i, o in enumerate(ok, 1):
            held[(arm, i)] += o
        print(f"| {name} | {arm} | {deficit:.4f} | {time_ratio:.2f} | {byte_ratio:.3f} | {','.join(str(i) for i, o in enumerate(ok, 1) if o) or 'none'} |")

n = len(runs)
print("\nRuns where each bar held")
print("| Arm | Bar 1 | Bar 2 | Bar 3 | Verdict |")
print("|---|---|---|---|---|")
for arm in ("fp16", "sq8"):
    cells = [held[(arm, b)] for b in (1, 2, 3)]
    print(f"| {arm} | {cells[0]} of {n} | {cells[1]} of {n} | {cells[2]} of {n} | {'pass' if all(c == n for c in cells) else 'miss'} |")

print("\nReported, not judged: first ef that reaches recall 0.95 and 0.99, build seconds, heap after the build, heap peak (bytes)")
print("| Run | Arm | ef at 0.95 | ef at 0.99 | build s | heap after build | heap peak |")
print("|---|---|---|---|---|---|---|")
for name, arms in runs.items():
    for arm in ("fp32", "fp16", "sq8"):
        meta, curve = arms[arm]
        print(f"| {name} | {arm} | {first_ef(curve, 0.95)} | {first_ef(curve, 0.99)} | {meta['buildSeconds']} | {meta['heapAfterBuild']} | {meta['heapPeakDuringBuild']} |")

print("\nMeans over the runs against fp32 (reported)")
for arm in ("fp16", "sq8"):
    t = [float(a[arm][0]["buildSeconds"]) / float(a["fp32"][0]["buildSeconds"]) for a in runs.values()]
    hp = [float(a[arm][0]["heapPeakDuringBuild"]) / float(a["fp32"][0]["heapPeakDuringBuild"]) for a in runs.values()]
    ha = [float(a[arm][0]["heapAfterBuild"]) / float(a["fp32"][0]["heapAfterBuild"]) for a in runs.values()]
    print(f"{arm}: build time {min(t):.2f} to {max(t):.2f} (mean {sum(t)/n:.2f}); heap after build {min(ha):.3f} to {max(ha):.3f}; heap peak {min(hp):.3f} to {max(hp):.3f}")
