"""Every measure of the repaired libraries side by side: uv run --no-project python -I summary.py <kit folder> <driver commit> <adapter commit>.

A cell is the median of the counted runs of a library and their range. A run counts when its RAN says `result` and the driver did not stop it early.
"""

import json
import re
import sys
from pathlib import Path
from statistics import median


def mib(kib):
    return kib / 1024


def slowest(r):
    return max(r[k]["sched_max_us"] for k in ("search", "add", "update", "delete") if r[k]["n"]) / 1000


def lat(kind, q):
    return lambda r: r[kind][f"sched_{q}_us"] / 1000 if r[kind]["n"] else None


ROWS = [
    ("recall@10, lowest checkpoint", lambda r: min(c["recall"] for c in r["checkpoints"]), 4),
    ("recall@10, last checkpoint", lambda r: r["checkpoints"][-1]["recall"], 4),
    ("effort chosen", lambda r: r["setting"], 0),
    *[(f"{k} {q} (ms)", lat(k, q), 3) for k in ("search", "add", "update", "delete") for q in ("p50", "p99")],
    ("slowest operation (ms)", slowest, 1),
    ("build time (s)", lambda r: r["load_s"], 1),
    ("CPU s per 1,000 operations", lambda r: r["cpu_s_per_1000_ops"], 3),
    ("peak memory in the stream, own (MiB)", lambda r: mib(r["mem"]["peak_stream"]["anon_kib"]), 0),
    ("peak memory in the stream, with file pages (MiB)", lambda r: mib(r["mem"]["peak_stream"]["total_kib"]), 0),
    ("peak memory in the load, with file pages (MiB)", lambda r: mib(r["mem"]["peak_load"]["total_kib"]), 0),
    ("disk at the end (MB)", lambda r: r["size_end"] / 1e6, 1),
    ("rebuilds by the end", lambda r: r["adapter_stats_end"].get("rebuilds"), 0),
]


def cell_values(rs, get):
    return [v for r in rs if (v := get(r)) is not None]


def change(values, ref):
    if not values or not ref or not median(ref):
        return None
    return (median(values) / median(ref) - 1) * 100


def main():
    kit, driver, adapters = Path(sys.argv[1]), sys.argv[2], sys.argv[3]
    order = [line.split("\t")[0] for line in (kit / "settings.tsv").read_text().splitlines() if line]
    label = re.compile(r"([a-z0-9]+)-r[1-3]")
    runs, notes = {}, []
    for d in sorted((kit / "results").glob("*")):
        found = label.fullmatch(d.name)
        if not found or found[1] not in order:
            continue
        state = (d / "RAN").read_text().strip() if (d / "RAN").exists() else "not finished"
        if state != "result":
            notes.append(f"{d.name}: {state}")
            continue
        r = json.loads((d / "result.jsonl").read_text())
        if r["aborted_at_op"] or r["ops_done"] < r["ops"]:
            notes.append(f"{d.name}: stopped early at {r['ops_done']} of {r['ops']} operations")
            continue
        r["_other"] = max((float(x.split("\t")[1]) for x in (d / "load.tsv").read_text().splitlines()), default=None)
        runs.setdefault(found[1], []).append(r)
    names = [n for n in order if n in runs]
    print(f"## Repaired adapters at 1,000,000 vectors, write stream\n\nAdapter commit `{adapters}`, driver commit `{driver}`.\n")
    print("| | " + " | ".join(names) + " |\n|---|" + "---|" * len(names))
    print("| counted runs | " + " | ".join(str(len(runs[n])) for n in names) + " |")
    print("| runs that met the limits | " + " | ".join(str(sum(bool(r["meets_limits"]) for r in runs[n])) for n in names) + " |")
    print("| runs that missed the tuning target | " + " | ".join(str(sum(r["target_met"] is False for r in runs[n])) for n in names) + " |")
    for title, get, digits in [*ROWS, ("cores used by other programs, largest minute", lambda r: r["_other"], 2)]:
        cells = []
        for n in names:
            v = cell_values(runs[n], get)
            cells.append(f"{median(v):.{digits}f} ({min(v):.{digits}f} to {max(v):.{digits}f})" if v else "not measured")
        print(f"| {title} | " + " | ".join(cells) + " |")
    print("\n| column | library and params |\n|---|---|")
    for line in (kit / "settings.tsv").read_text().splitlines():
        name, lib, params = line.split("\t")
        if name in runs:
            print(f"| {name} | {lib} `{params}` |")
    if notes:
        print("\nNot counted: " + "; ".join(notes) + ".")


main()
