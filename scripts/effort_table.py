#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.10"
# dependencies = []
# ///
"""Prints the table of "Measured effort" in docs/DESIGN.md from results/effort-746/exp.ndjson. No number in the table is typed.

    uv run scripts/effort_table.py            print the table
    uv run scripts/effort_table.py --write    put it between the markers of docs/DESIGN.md
    uv run scripts/effort_table.py --check    exit 1 when the page differs from what the file says

Each line of the file is one data set: `loo` is the recall@10 that the leave-one-out walks of the stored rows reach at each beam (the estimate), and
`held` is the recall@10 of 2,000 separate queries at the same beam (real queries). The beam is the first with an estimate of at least TARGET.
"""

from __future__ import annotations

import argparse
import json
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
DATA = ROOT / "results" / "effort-746" / "exp.ndjson"
PAGE = ROOT / "docs" / "DESIGN.md"
BEGIN, END = "<!-- effort-table:begin -->", "<!-- effort-table:end -->"
TARGET = 0.98  # rust/src/effort.rs
AIM = 0.95


def table() -> str:
    rows = [json.loads(line) for line in DATA.read_text().splitlines() if line.strip()]
    out = [
        "| data | rows | queries | metric | beam chosen | estimate at it | real recall at it | estimate minus real | real recall at 80 |",
        "|---|---:|---:|---|---:|---:|---:|---:|---:|",
    ]
    low = 1.0
    for r in rows:
        loo, held = dict(map(tuple, r["loo"])), dict(map(tuple, r["held"]))
        chosen = next((ef for ef in sorted(loo) if loo[ef] >= TARGET), max(loo))
        low = min(low, held[chosen])
        name = r["base"].split("_")[0].split(".")[0]
        out.append(
            f"| {name} | {r['rows']:,} | {r['queries']:,} | {r['metric']} | {chosen} | {loo[chosen]:.3f} | {held[chosen]:.4f} | "
            f"{loo[chosen] - held[chosen]:+.3f} | {held[80]:.4f} |"
        )
    out.append("")
    out.append(
        f"Lowest real recall at the chosen beam: {low:.4f} (aim {AIM}). Estimate above real recall: "
        f"{sum(1 for r in rows if dict(map(tuple, r['loo']))[80] > dict(map(tuple, r['held']))[80])} of {len(rows)} data sets at beam 80."
    )
    return "\n".join(out)


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--write", action="store_true")
    ap.add_argument("--check", action="store_true")
    a = ap.parse_args()
    t = table()
    if not (a.write or a.check):
        print(t)
        return 0
    page = PAGE.read_text()
    i, j = page.index(BEGIN) + len(BEGIN), page.index(END)
    new = page[:i] + "\n" + t + "\n" + page[j:]
    if a.check:
        if new != page:
            print("docs/DESIGN.md differs from results/effort-746/exp.ndjson", file=sys.stderr)
            return 1
        return 0
    PAGE.write_text(new)
    return 0


if __name__ == "__main__":
    sys.exit(main())
