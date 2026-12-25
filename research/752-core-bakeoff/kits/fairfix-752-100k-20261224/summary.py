"""Each repaired arm beside its old arm: uv run --no-project python -I summary.py <kit folder>.

One table for each library, host, and core type: a cell is the median of the counted runs of an arm and their range; the last column is the new
median against the old one, on the same host and core type only. A run counts when its RAN says `result`, it was made with the arm's present line of
arms.tsv, and the driver did not stop it early.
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
    kit = Path(sys.argv[1])
    lines, libs = {}, {}
    for line in (kit / "arms.tsv").read_text().splitlines():
        if line and not line.startswith("#"):
            name, lib = line.split("\t")[:2]
            lines[name] = line
            libs.setdefault(lib, []).append(name)
    label = re.compile(r"([a-z]+-[a-z]+)-(write|aging)-([pe])-r[1-3]")
    groups, notes = {}, []  # (mix, host, core) -> arm -> result lines
    for d in sorted((kit / "results").glob("*")):
        found = label.fullmatch(d.name)
        if not found or found[1] not in lines:
            continue
        name, mix, core = found.groups()
        host = (d / "HOST").read_text().strip() if (d / "HOST").exists() else "unknown host"
        state = (d / "RAN").read_text().strip() if (d / "RAN").exists() else "not finished"
        if state != "result":
            notes.append(f"{host} {d.name}: {state}")
        elif (d / "ARM").read_text() != lines[name]:
            notes.append(f"{host} {d.name}: made with another line of arms.tsv, left out")
        else:
            r = json.loads((d / "result.jsonl").read_text())
            if r["aborted_at_op"] or r["ops_done"] < r["ops"]:
                notes.append(f"{host} {d.name}: stopped early at {r['ops_done']} of {r['ops']} operations")
                continue
            load = [float(x.split("\t")[1]) for x in (d / "load.tsv").read_text().splitlines()]
            r["_other"] = max(load, default=None)
            groups.setdefault((mix, host, core), {}).setdefault(name, []).append(r)
    rows = [*ROWS, ("cores used by other programs, largest minute", lambda r: r["_other"], 2)]
    cores = {"p": "performance cores", "e": "efficiency cores"}
    for (mix, host, core), runs in sorted(groups.items()):
        for lib, names in libs.items():
            old, new = names
            if old not in runs and new not in runs:
                continue
            pair = [runs.get(old, []), runs.get(new, [])]
            print(f"## {lib}, {mix} stream, seed 2, {host}, {cores[core]}\n")
            print(f"| | {old} | {new} | {new} against {old} |\n|---|---|---|---|")
            print(f"| counted runs | {len(pair[0])} | {len(pair[1])} | |")
            print("| runs that met the limits | " + " | ".join(str(sum(bool(r["meets_limits"]) for r in p)) for p in pair) + " | |")
            print("| runs that missed the tuning target | " + " | ".join(str(sum(r["target_met"] is False for r in p)) for p in pair) + " | |")
            for title, get, digits in rows:
                values = [cell_values(p, get) for p in pair]
                cells = [f"{median(v):.{digits}f} ({min(v):.{digits}f} to {max(v):.{digits}f})" if v else "not measured" for v in values]
                c = change(values[1], values[0])
                print(f"| {title} | " + " | ".join(cells) + f" | {'' if c is None else f'{c:+.1f}%'} |")
            print()
    if notes:
        print("Not counted: " + "; ".join(notes) + ".")


main()
