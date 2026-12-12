"""The table of the ef sweep of issue #372 (workflow ef-sweep.yml): read the `EFSWEEP` lines that the jobs of the seeds wrote, print as Markdown the recall
of every seed at every ef after the churn, and the minimum, median, and maximum over the seeds at each ef after the load and after the churn, with the
number of seeds under the bar.

    uv run --no-project --python 3.12 python .github/scripts/ef-sweep-summary.py DIR [--expect N]

DIR holds one `seed-S.txt` per seed, each with the `SWEEP` and `EFSWEEP` lines of one run of `ai.humem.tiervec.EfSweep`. Every figure is read from those
lines. `--expect N` fails the run when fewer than N seeds are there. A GitHub runner is a shared machine: the recall does not depend on timing, so the
figures are the recall of the library, and no latency is read or shown. Standard library only.
"""

import argparse
import statistics
import sys
from pathlib import Path


def fields(line):
    out = {}
    for part in line.split()[1:]:
        key, eq, value = part.partition("=")
        if eq:
            out[key] = value
    return out


def read(directory):
    """({seed: {(phase, ef): (recall, wrongHits)}}, bar, default ef, rows, dimension)"""
    seeds, bar, default, rows_n, dim = {}, None, None, None, None
    for path in sorted(Path(directory).glob("seed-*.txt")):
        rows, done = {}, False
        for line in path.read_text().splitlines():
            if line.startswith("SWEEP "):
                f = fields(line)
                bar, default, rows_n, dim = float(f["recallMin"]), int(f["defaultEf"]), int(f["rows"]), int(f["dim"])
            elif line.startswith("EFSWEEP "):
                f = fields(line)
                rows[(f["phase"], int(f["ef"]))] = (float(f["recall"]), int(f["wrongHits"]))
                seed = int(f["seed"])
            elif line.startswith("EFSWEEP-DONE "):
                done = True
        if rows and done:
            seeds[seed] = rows
        elif rows:
            print(f"{path.name}: the run did not finish, left out", file=sys.stderr)
    return seeds, bar, default, rows_n, dim


def table(seeds, bar, default, rows_n, dim):
    efs = sorted({ef for rows in seeds.values() for _, ef in rows})
    lines = []
    lines.append(
        f"Recall@10 of the d{dim} gate at {rows_n:,} rows, {len(seeds)} seeds, bar {bar}, default ef {default}. The seed picks the ids that the churn replaces and "
        "deletes (42 is the seed of the gate); the data, the queries and the answers are the same in every run. Recall is by score, as the gates count it."
    )
    lines.append("")
    lines.append("Distribution over the seeds (min, median, max, and the number of seeds under the bar):")
    lines.append("")
    lines.append("| phase | ef | min | median | max | seeds under the bar |")
    lines.append("|---|---:|---:|---:|---:|---:|")
    for phase in ("afterLoad", "afterChurn"):
        for ef in efs:
            values = [rows[(phase, ef)][0] for rows in seeds.values() if (phase, ef) in rows]
            if not values:
                continue
            under = sum(1 for v in values if v < bar)
            lines.append(
                f"| `{phase}` | {ef} | {min(values):.4f} | {statistics.median(values):.4f} | {max(values):.4f} | {under} of {len(values)} |"
            )
    lines.append("")
    lines.append("`afterChurn` recall of every seed:")
    lines.append("")
    lines.append("| seed | " + " | ".join(f"ef {ef}" for ef in efs) + " |")
    lines.append("|---:|" + "---:|" * len(efs))
    for seed in sorted(seeds):
        cells = []
        for ef in efs:
            r = seeds[seed].get(("afterChurn", ef))
            cells.append("" if r is None else f"{r[0]:.4f}")
        lines.append(f"| {seed} | " + " | ".join(cells) + " |")
    wrong = sum(w for rows in seeds.values() for _, w in rows.values())
    lines.append("")
    lines.append(
        f"Hits that were not live, not allowed, or scored with another vector, over all seeds, phases and ef: {wrong}."
    )
    return "\n".join(lines)


def main():
    p = argparse.ArgumentParser()
    p.add_argument("dir")
    p.add_argument("--expect", type=int, default=1)
    a = p.parse_args()
    seeds, bar, default, rows_n, dim = read(a.dir)
    if len(seeds) < a.expect:
        print(f"expected {a.expect} finished seeds, found {len(seeds)}", file=sys.stderr)
        return 1
    print(table(seeds, bar, default, rows_n, dim))
    return 0


if __name__ == "__main__":
    sys.exit(main())
