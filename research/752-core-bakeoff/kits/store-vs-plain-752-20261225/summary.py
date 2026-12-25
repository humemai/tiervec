"""One table for each test and core type: the median of the counted runs of plain and store, and their ratio.

uv run --no-project python -I summary.py <results folder>
"""

import json
import statistics
import sys
from pathlib import Path

FIGURES = [
    ("recall_min", ["recall_min"]),
    ("search p50 back to back, us", ["search", "p50_us"]),
    ("search p99 back to back, us", ["search", "p99_us"]),
    ("add p50, us", ["add", "p50_us"]),
    ("update p50, us", ["update", "p50_us"]),
    ("delete p50, us", ["delete", "p50_us"]),
    ("CPU s per 1,000 operations", ["cpu_s_per_1000_ops"]),
    ("load s", ["load_s"]),
]


def get(row, keys):
    for k in keys:
        row = row.get(k) if isinstance(row, dict) else None
    return row if isinstance(row, (int, float)) else None


def main(results):
    runs = {}
    for ran in sorted(Path(results).glob("*/RAN")):
        parts = ran.parent.name.split("-")
        if len(parts) != 4:
            continue
        arm, mix, core, _ = parts
        runs.setdefault((mix, core), {}).setdefault(arm, []).append(json.loads((ran.parent / "result.jsonl").read_text()))
    for (mix, core), arms in sorted(runs.items()):
        print(f"\n## {mix}, {core} cores ({', '.join(f'{a}: {len(r)} runs' for a, r in sorted(arms.items()))})\n")
        print("| figure | plain | store | store / plain |\n| --- | ---: | ---: | ---: |")
        for name, keys in FIGURES:
            cells, medians = [], []
            for arm in ("plain", "store"):
                values = [v for v in (get(r, keys) for r in arms.get(arm, [])) if v is not None]
                medians.append(statistics.median(values) if values else None)
                cells.append(f"{medians[-1]:g} ({min(values):g} to {max(values):g})" if values else "")
            ratio = f"{medians[1] / medians[0]:.2f}" if medians[0] and medians[1] is not None else ""
            print(f"| {name} | {cells[0]} | {cells[1]} | {ratio} |")


if __name__ == "__main__":
    main(sys.argv[1])
