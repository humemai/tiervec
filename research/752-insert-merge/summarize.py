"""Tables from the raw files of rust/examples/insert_merge.rs: `summarize.py <results dir>`, files `<codes>-<arm>-s<seed>.jsonl`."""

import json
import re
import sys
from collections import defaultdict
from pathlib import Path
from statistics import mean

NAME = re.compile(r"(sq8|rabitq4)-(rebuild|insert|limit0\.5)-s(\d+)\.jsonl")


def load(folder: Path) -> dict:
    runs = {}
    for f in sorted(folder.glob("*.jsonl")):
        m = NAME.fullmatch(f.name)
        if not m:
            continue
        rows = [json.loads(x) for x in f.read_text().splitlines()]
        if not rows or rows[-1]["event"] != "done":
            print(f"NOT COMPLETE: {f.name}")
            continue
        runs[(m[1], m[2], int(m[3]))] = rows
    return runs


def main() -> None:
    runs = load(Path(sys.argv[1]))
    groups = defaultdict(list)
    for (codes, arm, seed), rows in runs.items():
        groups[(codes, arm)].append((seed, rows))
    counts = {sum(r["event"] == "checkpoint" for r in rows) for rows in runs.values()}
    if len(counts) != 1:
        sys.exit(f"the runs have different numbers of checkpoints: {sorted(counts)}")
    points = counts.pop()
    last_merge = points - 1

    print("## Per merge that takes the largest segment (mean over merges and seeds; peak = max)\n")
    print("| codes | arm | seeds | merges | inserted | distances M | CPU s | written MB | image MB | peak anon MB | peak above before MB |")
    print("|---|---|---|---|---|---|---|---|---|---|---|")
    for (codes, arm), seeds in sorted(groups.items()):
        big = [r for _, rows in seeds for r in rows if r["event"] == "merge" and r["big"]]
        print(
            f"| {codes} | {arm} | {len(seeds)} | {len(big)} | {sum(r['insert'] is not None for r in big)} "
            f"| {mean(r['distances'] for r in big) / 1e6:.1f} | {mean(r['cpu_s'] for r in big):.1f} "
            f"| {mean(r['written_bytes'] for r in big) / 1e6:.0f} | {mean(r['image_bytes'] for r in big) / 1e6:.1f} "
            f"| {max(r['anon_peak_kib'] for r in big) * 1024 / 1e6:.0f} "
            f"| {mean(r['anon_peak_kib'] - r['anon_before_kib'] for r in big) * 1024 / 1e6:.0f} |"
        )

    print("\n## Whole stream, all merges (sum per run, mean over seeds)\n")
    print("| codes | arm | merges | distances M | CPU s | written GB |")
    print("|---|---|---|---|---|---|")
    for (codes, arm), seeds in sorted(groups.items()):
        per = [[r for r in rows if r["event"] == "merge"] for _, rows in seeds]
        print(
            f"| {codes} | {arm} | {mean(len(p) for p in per):.1f} "
            f"| {mean(sum(r['distances'] for r in p) for p in per) / 1e6:.0f} "
            f"| {mean(sum(r['cpu_s'] for r in p) for p in per):.0f} "
            f"| {mean(sum(r['written_bytes'] for r in p) for p in per) / 1e9:.2f} |"
        )

    for key, title in [("recall_auto", "default effort"), ("recall_ef100", "ef 100"), ("recall_ef400", "ef 400")]:
        print(f"\n## recall@10 at {title}, after N large merges (mean over seeds)\n")
        print("| codes | arm | " + " | ".join(str(i) for i in range(points)) + f" | min of 1-{last_merge}, any seed |")
        print("|---" * (points + 3) + "|")
        for (codes, arm), seeds in sorted(groups.items()):
            cps = [[r for r in rows if r["event"] == "checkpoint"] for _, rows in seeds]
            cells = [f"{mean(c[i][key] for c in cps):.4f}" for i in range(points)]
            low = min(r[key] for c in cps for r in c[1:])
            print(f"| {codes} | {arm} | " + " | ".join(cells) + f" | {low:.4f} |")

    print(f"\n## Insert minus rebuild, recall@10 after large merges 1-{last_merge}, per seed (mean of the {last_merge} checkpoints; last)\n")
    print("| codes | seed | default: mean | default: last | ef 100: mean | ef 100: last | ef 400: mean | ef 400: last |")
    print("|---|---|---|---|---|---|---|---|")
    for codes, seed in sorted({(c, s) for c, a, s in runs if a == "insert"}):
        if (codes, "rebuild", seed) not in runs:
            continue
        a, b = ([r for r in runs[(codes, arm, seed)] if r["event"] == "checkpoint"][1:] for arm in ("insert", "rebuild"))
        cells = []
        for key in ("recall_auto", "recall_ef100", "recall_ef400"):
            cells.append(f"{mean(x[key] - y[key] for x, y in zip(a, b)):+.4f}")
            cells.append(f"{a[-1][key] - b[-1][key]:+.4f}")
        print(f"| {codes} | {seed} | " + " | ".join(cells) + " |")

    print("\n## Unreached rows, live rows, effort, and final segment list\n")
    print("| codes | arm | seed | max unreached | live at end | efforts seen | churn at end | final segments (rows/hidden) |")
    print("|---|---|---|---|---|---|---|---|")
    for (codes, arm), seeds in sorted(groups.items()):
        for seed, rows in seeds:
            cps = [r for r in rows if r["event"] == "checkpoint"]
            efforts = sorted({s["effort"] for c in cps for s in c["segments"]})
            last = cps[-1]
            segs = ", ".join(f"{s['rows']}/{s['hidden']}" for s in last["segments"])
            print(
                f"| {codes} | {arm} | {seed} | {max(c['unreached'] for c in cps)} | {last['live']} | {efforts} "
                f"| {max(s['churn'] for s in last['segments'])} | {segs} |"
            )

    print("\n## Path of each large merge (I = insert, R = build from all rows)\n")
    for (codes, arm), seeds in sorted(groups.items()):
        for seed, rows in seeds:
            path = "".join("I" if r["insert"] else "R" for r in rows if r["event"] == "merge" and r["big"])
            print(f"- {codes} {arm} s{seed}: {path}")


main()
