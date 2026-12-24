"""Median and range of the seal and merge times in build100k.tsv, for both walks."""

import statistics
import sys

times = {}
for line in open(sys.argv[1]).read().splitlines()[1:]:
    _, walk, step, seconds, _ = line.split("\t")
    times.setdefault((step, walk), []).append(float(seconds))

print("| step | 8-bit walk, s | 1-bit walk, s |")
print("|---|---|---|")
for step, name in [("seal", "seal of 90,000 rows"), ("merge_INSERT", "merge that keeps the graph, 100,000 rows"), ("merge_REBUILD", "merge that rebuilds, 100,000 rows")]:
    cells = [f"{statistics.median(v):.1f} ({min(v):.1f} to {max(v):.1f})" for v in (times[step, "false"], times[step, "AUTO"])]
    print(f"| {name} | {cells[0]} | {cells[1]} |")
