"""Writes README.md of this folder from raw/. Run from the worktree root: uv run --no-project python research/784-codes-only-build/tables.py"""

import csv
import json
from collections import defaultdict
from pathlib import Path

HERE = Path(__file__).parent
SETS = ["wiki-cohere-768", "caselaw-1536"]
RUNS = [
    ("load of 100,000 rows", "rebuild", "load"),
    ("merge that builds again (115,000 rows)", "rebuild", "merge"),
    ("merge that inserts into the large graph (115,000 rows)", "insert", "merge"),
]
CODES = [("sq8only", "off"), ("sq8only-centered", "on")]


def memory(name):
    lines = (HERE / "raw" / f"memory-{name}.jsonl").read_text().splitlines()
    return {(r["codes"], r["mode"], r["event"]): r for r in map(json.loads, lines)}


def recall(data_set):
    """(centered, ef) -> build -> mean recall@10 of the seeds, codes-only search"""
    found = defaultdict(lambda: defaultdict(list))
    with open(HERE / "raw" / f"graph-{data_set}.tsv") as f:
        for r in csv.DictReader(f, delimiter="\t"):
            if r["mode"] == "sq8Only":
                found[(r["centered"], int(r["ef"]))][r["build"]].append(float(r["recall"]))
    assert all(len(v) == 3 for b in found.values() for v in b.values())
    return {k: {b: sum(v) / len(v) for b, v in builds.items()} for k, builds in found.items()}


before, after = memory("before"), memory("after")
tables = {s: recall(s) for s in SETS}
losses = {s: max(v["fp32"] - v["codes"] for v in t.values()) for s, t in tables.items()}
worst = max(losses.values())


def mib(kib):
    return f"{kib / 1024:,.0f}"


load = ("sq8only", "rebuild", "load")
out = [
    "# Builds of a codes-only index without fp32 rows (#784)",
    "",
    f"**Result:** with `graph.sq8Only`, a load of 100,000 vectors of 768 dimensions now peaks at {mib(after[load]['anon_peak_kib'])} MiB "
    f"instead of {mib(before[load]['anon_peak_kib'])} MiB, and the graph built on the codes loses at most {max(worst, 0):.4f} recall@10 "
    "against the graph built on fp32, at any `ef` of two data sets, centered or not (mean of 3 seeds; the limit set for the change was 0.005).",
    "",
    "## Peak memory",
    "",
    "Anonymous memory of the process (`examples/build_mem.rs`, sampled every 2 ms), 768 dimensions (wiki-cohere), cosine, 3 build threads, one run each, on a shared laptop. MiB.",
    "",
    "| build | centered | before | after |",
    "|---|---|---:|---:|",
]
for title, mode, event in RUNS:
    for codes, label in CODES:
        k = (codes, mode, event)
        out.append(f"| {title} | {label} | {mib(before[k]['anon_peak_kib'])} | {mib(after[k]['anon_peak_kib'])} |")
out += [
    "",
    "The peak includes what the index held before the step. Before is commit `45e8848c` with the example of this change.",
    "",
    "Recall@10 of the same runs, at the default effort of the index (one seed, so differences of this size are the spread of parallel builds):",
    "",
    "| build | centered | before | after |",
    "|---|---|---:|---:|",
]
for title, mode, event in RUNS:
    for codes, label in CODES:
        k = (codes, mode, event)
        out.append(f"| {title} | {label} | {before[k]['recall_auto']:.4f} | {after[k]['recall_auto']:.4f} |")
out += [
    "",
    "## Recall at equal effort",
    "",
    "The graph runs of [#779](../779-sq8-mean/README.md) (`measure779`): 100,000 rows, 1000 queries, cosine, `M` 16, `efConstruction` 200, one segment, codes-only search. "
    "The fp32 columns are what a tier built before this change, the codes columns what it builds now. Mean of 3 seeds.",
]
for s in SETS:
    out += [
        "",
        f"**{s}** (largest loss {max(losses[s], 0):.4f})",
        "",
        "| ef | off, built on fp32 | off, built on codes | on, built on fp32 | on, built on codes |",
        "|---|---:|---:|---:|---:|",
    ]
    for ef in sorted({k[1] for k in tables[s]}):
        cells = [f"{tables[s][(c, ef)][b]:.4f}" for c in ("false", "true") for b in ("fp32", "codes")]
        out.append(f"| {ef} | " + " | ".join(cells) + " |")
out += [
    "",
    "Limits: two sets, both cosine, 100,000 rows, untimed. The graph runs build from fp32 rows that the test holds; a build without them makes the same graph from the same codes "
    "(`codes_only_builds_give_the_graph_of_an_sq8sym_build_that_holds_the_fp32_rows`). A centered rebuild codes from a 16-bit copy of each row, which the graph runs do not take and the memory runs do.",
    "",
    "Files: `measure.sh`, `raw/`, `tables.py` (writes this file).",
]
(HERE / "README.md").write_text("\n".join(out) + "\n")
print("largest loss", losses)
