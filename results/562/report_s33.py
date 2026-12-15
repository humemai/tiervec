"""The S33 table of issue #562 (SQ8 codes without the fp32 rerank, `sq8-only`, against the rescored `sq8` walk), read from the artifacts of
`quant-recall.yml -f study=sq8-only`: per set and seed the first `ef` of the grid at which `sq8-only` reaches recall@10 of 0.95 and of 0.99 on all
queries, its code distances per query against those of `sq8` at the same recall (bar 2: at most 1.5), and the largest error of a returned score
against its exact fp32 score over the grid. Every figure is read from `matched.tsv`, `onebit.tsv` and the `BAR` lines of `result.txt`; the bar counts come from the `holds` of the `BAR` lines, the ratio columns are for reading only.

    uv run --no-project --python 3.12 python results/562/report_s33.py ARTIFACT_DIR [--ratios FILE ...]

ARTIFACT_DIR holds `quant-sq8-only-<set>-seed-<seed>` folders. Standard library only.
"""

import csv
import json
import re
import sys
from pathlib import Path

root = Path(sys.argv[1])
ratios = {}
args = sys.argv[2:]
if args and args[0] == "--ratios":
    args = args[1:]
for f in args:
    for line in Path(f).read_text().splitlines():
        r = json.loads(line)
        ratios[r["name"]] = r["median"]

rows, bars, holds = [], {}, {}
for d in sorted(root.glob("quant-sq8-only-*-seed-*")):
    m = re.fullmatch(r"quant-sq8-only-(.+)-seed-(\d+)", d.name)
    name, seed = m.group(1), int(m.group(2))
    matched = {}
    with open(next(d.rglob("matched.tsv"))) as fh:
        for r in csv.DictReader(fh, delimiter="\t"):
            if r["subset"] == "all":
                matched[(r["variant"], float(r["target"]))] = r
    with open(next(d.rglob("onebit.tsv"))) as fh:
        worst = max(
            float(r["scoreError"])
            for r in csv.DictReader(fh, delimiter="\t")
            if r["variant"] == "sq8-only" and r["subset"] == "all"
        )
    for line in next(d.rglob("result.txt")).read_text().splitlines():
        if line.startswith("BAR arm=sq8-only"):
            kv = dict(p.split("=", 1) for p in line.split()[1:])
            bars.setdefault((name, seed), []).append(kv["holds"] == "true")
            holds[(name, seed, int(kv["bar"]), float(kv["target"]))] = kv["holds"] == "true"
    for target in (0.95, 0.99):
        a, b = matched[("sq8-only", target)], matched[("sq8", target)]
        reached = a["firstEf"] != "-"
        ratio = float(a["codeDistances"]) / float(b["codeDistances"]) if reached and b["firstEf"] != "-" else None
        rows.append(
            (name, seed, target, a["firstEf"], a["recallThere"], a["codeDistances"], b["codeDistances"], ratio, worst)
        )

print(
    "| set | median ratio | seed | recall target | first `ef` reached | code distances, `sq8-only` | code distances, `sq8` | ratio (bar 2: at most 1.5) | largest score error |"
)
print("|---|---|---|---|---|---|---|---|---|")
for name, seed, target, ef, rec, ca, cb, ratio, worst in sorted(
    rows, key=lambda r: (-ratios.get(r[0], 0), r[0], r[1], r[2])
):
    print(
        f"| {name} | {ratios.get(name, float('nan')):.2f} | {seed} | {target} | {ef} | {ca} | {cb} | {'-' if ratio is None else f'{ratio:.4f}'} | {worst:.4f} |"
    )
print()
for key in sorted(bars):
    print(f"bars {key[0]} seed {key[1]}: {sum(bars[key])} of {len(bars[key])} hold", file=sys.stderr)

# the short table: per set, over seeds 1 to 3
print(
    "| set | median ratio | recall@10 of `sq8-only` at `ef` 3200 | recall@10 of `sq8` at `ef` 3200 | bar 1 (reach 0.95 and 0.99), cells held | bar 2 (code distances at most 1.5 times `sq8`), cells held | code distances over `sq8` at 0.95 | at 0.99 | largest score error |"
)
print("|---|---|---|---|---|---|---|---|---|")


def span(values, digits=4):
    values = list(values)
    return (
        "-"
        if not values
        else f"{min(values):.{digits}f}"
        if min(values) == max(values)
        else f"{min(values):.{digits}f} to {max(values):.{digits}f}"
    )


for name in sorted({r[0] for r in rows}, key=lambda n: -ratios.get(n, 0)):
    mine = [r for r in rows if r[0] == name]
    seeds = sorted({r[1] for r in mine})
    only, base = [], []
    for seed in seeds:
        d = root / f"quant-sq8-only-{name}-seed-{seed}"
        with open(next(d.rglob("onebit.tsv"))) as fh:
            for r in csv.DictReader(fh, delimiter="\t"):
                if r["subset"] == "all" and r["ef"] == "3200":
                    (only if r["variant"] == "sq8-only" else base if r["variant"] == "sq8" else []).append(
                        float(r["recall"])
                    )
    # bars 1 and 2 are counted from the recorded verdicts (unrounded), not from the rounded columns of matched.tsv
    reach = sum(holds[(name, r[1], 1, r[2])] for r in mine)
    within = sum(holds[(name, r[1], 2, r[2])] for r in mine)
    r95 = [r[7] for r in mine if r[2] == 0.95 and r[7] is not None]
    r99 = [r[7] for r in mine if r[2] == 0.99 and r[7] is not None]
    worst = [r[8] for r in mine]
    print(
        f"| {name} | {ratios.get(name, float('nan')):.2f} | {span(only)} | {span(base)} | {reach} of {len(mine)} | {within} of {len(mine)} | {span(r95)} | {span(r99)} | {span(worst)} |"
    )
