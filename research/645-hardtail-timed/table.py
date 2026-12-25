"""The table of results/645/README.md: each arm's ratio to hardTailFactor 4 in the same round, median (and, for search p99, lowest to highest).

Usage, from the repository root: uv run --no-project python -I research/645-hardtail-timed/table.py results/645/counting"""

import glob
import json
import statistics
import sys

rows = {}
for path in glob.glob(sys.argv[1] + "/*.jsonl"):
    with open(path) as f:
        for line in f:
            d = json.loads(line)
            if d.get("kind") == "result":
                rows[(d["label"], d["round"])] = d
rounds = sorted({r for _, r in rows})


def ratios(arm, key):
    return [rows[(arm, r)][key] / rows[("hf4", r)][key] for r in rounds]


print("| | 2 | 8 |\n|---|---:|---:|")
for name, key, spread in (
    ("search p99", "search_p99_ms", True),
    ("add p99", "add_p99_ms", False),
    ("CPU per 1,000 writes", "cpu_s_per_1000_writes", False),
    ("peak tail rows", "peak_tail_rows", False),
):
    cells = []
    for arm in ("hf2", "hf8"):
        v = ratios(arm, key)
        cell = f"{statistics.median(v):.3f}"
        if spread:
            cell += f" ({min(v):.3f} to {max(v):.3f})"
        cells.append(cell)
    print(f"| {name} | {cells[0]} | {cells[1]} |")
lowest = min(rows[(a, r)]["recall_at_10"] - rows[("hf4", r)]["recall_at_10"] for a in ("hf2", "hf8") for r in rounds)
print(f"\nrounds: {len(rounds)}; lowest recall difference to 4: {lowest:.4f}")
