"""Every arm beside `base`: uv run --no-project python -I summary.py <kit folder> <"" or "-seed2">.

Reads the runs of this kit (results/) and of other hosts (peers/<host>/, a copy of their results folder). One table for each stream, host, and core
type: a cell is the median of the counted runs of an arm, their range, and the median beside that of `base` (and of the arm named in the 4th column of
arms.tsv) on the same host and core type, never another. At the end, for each stream and arm, the change against base in percent on each host and core
type beside each other: a gain has to show on both hosts. A run counts when its RAN says `result`, it was made with the arm's present line of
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
]


def cell_values(rs, get):
    return [v for r in rs if (v := get(r)) is not None]


def change(values, ref):
    if not values or not ref or not median(ref):
        return None
    return (median(values) / median(ref) - 1) * 100


def main():
    kit, seed2 = Path(sys.argv[1]), sys.argv[2]
    arms = []
    for line in (kit / "arms.tsv").read_text().splitlines():
        if line and not line.startswith("#"):
            f = line.split("\t")
            arms.append((f[0], "\t".join(f[:3]), f[3] if len(f) > 3 else ""))
    against = {name: other for name, _, other in arms}
    lines = {name: line for name, line, _ in arms}
    label = re.compile(r"([a-z0-9]+)" + seed2 + r"-(write|aging)-([pe])-r[1-5]")
    groups, notes = {}, []  # (mix, host, core) -> arm -> result lines
    for d in sorted((kit / "results").glob("*")) + sorted((kit / "peers").glob("*/*")):
        m = label.fullmatch(d.name)
        if not m or m[1] not in lines:
            continue
        name, mix, core = m.groups()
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
        print(f"## {mix} stream, seed {'2' if seed2 else '1'}, {host}, {cores[core]}\n")
        names = [a[0] for a in arms if a[0] in runs]
        print("| | " + " | ".join(names) + " |\n|---|" + "---|" * len(names))
        print("| counted runs | " + " | ".join(str(len(runs[n])) for n in names) + " |")
        print("| runs that met the limits | " + " | ".join(str(sum(bool(r["meets_limits"]) for r in runs[n])) for n in names) + " |")
        print("| runs that missed the tuning target | " + " | ".join(str(sum(r["target_met"] is False for r in runs[n])) for n in names) + " |")
        for title, get, digits in rows:
            values = {n: cell_values(runs[n], get) for n in names}
            cells = []
            for n in names:
                v = values[n]
                if not v:
                    cells.append("not measured")
                    continue
                cell = f"{median(v):.{digits}f} ({min(v):.{digits}f} to {max(v):.{digits}f})"
                for other in dict.fromkeys(("base", against[n])):
                    if other and other != n and (c := change(v, values.get(other))) is not None:
                        cell += f", {c:+.1f}% vs {other}"
                cells.append(cell)
            print(f"| {title} | " + " | ".join(cells) + " |")
        print()
    for mix in ("write", "aging"):
        places = sorted((host, core) for m, host, core in groups if m == mix and "base" in groups[m, host, core])
        for name, _, _ in arms:
            here = [p for p in places if name != "base" and name in groups[mix, *p]]
            if not here:
                continue
            print(f"## {name}: change against base, {mix} stream, seed {'2' if seed2 else '1'}\n")
            print("| | " + " | ".join(f"{host} {core} ({len(groups[mix, host, core][name])} runs, base {len(groups[mix, host, core]['base'])})" for host, core in here) + " |")
            print("|---|" + "---|" * len(here))
            for title, get, _ in ROWS:
                cells = []
                for p in here:
                    c = change(cell_values(groups[mix, *p][name], get), cell_values(groups[mix, *p]["base"], get))
                    cells.append("not measured" if c is None else f"{c:+.1f}%")
                print(f"| {title} | " + " | ".join(cells) + " |")
            print()
    if notes:
        print("Not counted: " + "; ".join(notes) + ".")


main()
