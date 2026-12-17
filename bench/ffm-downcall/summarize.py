"""Reads the raw JSON lines of a run directory and writes the results table (markdown) to stdout.
Usage: uv run python summarize.py RAW_DIR
Per harness and case: the median of each run (ns per call), the median of those, and the worst p99 over the runs."""

import json
import statistics
import sys
from collections import defaultdict
from pathlib import Path

raw = Path(sys.argv[1])
rows = defaultdict(list)
for f in sorted(raw.glob("*.jsonl")):
    for line in f.read_text().splitlines():
        if line.startswith("{"):
            r = json.loads(line)
            rows[(r["harness"], r["case"])].append(r)

order = ["nanotime_pair", "empty", "empty_addr_arg", "empty_critical", "search_flat_sq8", "rerank_100x768"]
harness = ["corretto-25-hotspot", "ubuntu-openjdk-25-hotspot", "graalvm-ce-25.4.4.1.1-native-image", "rust-inproc"]


def fmt(ns: float) -> str:
    return f"{ns / 1e6:.2f} ms" if ns >= 1e6 else (f"{ns / 1e3:.2f} us" if ns >= 1e3 else f"{ns:.1f} ns")


print("| harness | case | runs | median per run | median of runs | worst p99 |")
print("|---|---|---|---|---|---|")
for c in order:
    for h in harness:
        rs = rows.get((h, c))
        if not rs:
            continue
        meds = [r["median_ns"] for r in rs]
        print(
            f"| {h} | {c} | {len(rs)} | {', '.join(fmt(m) for m in meds)} | {fmt(statistics.median(meds))} | {fmt(max(r['p99_ns'] for r in rs))} |"
        )

# overhead against the in-process Rust call, same case
print()
print("| harness | case | median of runs | in-process Rust | difference | share of the call |")
print("|---|---|---|---|---|---|")
for c in ["empty", "empty_addr_arg", "search_flat_sq8", "rerank_100x768"]:
    base = rows.get(("rust-inproc", c))
    if not base:
        continue
    b = statistics.median(r["median_ns"] for r in base)
    for h in harness[:3]:
        rs = rows.get((h, c))
        if not rs:
            continue
        m = statistics.median(r["median_ns"] for r in rs)
        d = m - b
        print(f"| {h} | {c} | {fmt(m)} | {fmt(b)} | {fmt(d)} | {100 * d / m:.4f} % |")
