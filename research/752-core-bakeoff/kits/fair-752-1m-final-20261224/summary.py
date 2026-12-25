"""Every name of the last comparison side by side: uv run --no-project python -I summary.py <kit> <names.tsv> <NAMED> <driver sha> <adapter sha>.

A cell is the median of the counted runs of a name and their range. `*` marks a figure where a run differs by more than 5% from the median.
A run that the driver stopped early is counted in its own row and is not part of the medians.
"""

import json
import re
import sys
from pathlib import Path
from statistics import mean, median


def lat(kind, q):
    return lambda r: r[kind][f"sched_{q}_us"] / 1000 if r[kind]["n"] else None


def peak(key):
    return lambda r: max(r["mem"][p][key] for p in ("peak_load", "peak_stream")) / 1024


ROWS = [
    ("recall@10 min", lambda r: min(c["recall"] for c in r["checkpoints"]), 4),
    ("recall@10 mean", lambda r: mean(c["recall"] for c in r["checkpoints"]), 4),
    *[(f"{k} {q} (ms)", lat(k, q), 3) for k in ("search", "add", "update", "delete") for q in ("p50", "p99")],
    ("slowest operation (ms)", lambda r: max(r[k]["sched_max_us"] for k in ("search", "add", "update", "delete") if r[k]["n"]) / 1000, 1),
    ("load and build (s)", lambda r: r["load_s"], 0),
    ("stream (s)", lambda r: r["stream_s"], 0),
    ("CPU s per 1,000 operations", lambda r: r["cpu_s_per_1000_ops"], 3),
    ("effort", lambda r: r["setting"], 0),
    ("peak anon memory (MiB)", peak("anon_kib"), 0),
    ("peak file memory (MiB)", peak("file_kib"), 0),
    ("disk at the end (MB)", lambda r: r["size_end"] / 1e6, 0),
    ("of it full vectors (MB)", lambda r: None if r.get("size_end_full_vector_bytes") is None else r["size_end_full_vector_bytes"] / 1e6, 0),
    ("held back by the quota (s)", lambda r: r["_held"], 1),
    ("other cores, largest minute", lambda r: r["_other"], 1),
]


def held(env):
    values = [int(m) for m in re.findall(r"throttled_usec (\d+)", env)]
    return (values[-1] - values[-2]) / 1e6 if len(values) >= 2 else None


def main():
    kit, names, named = Path(sys.argv[1]), Path(sys.argv[2]), sys.argv[3]
    table, notes = {}, []
    for entry in names.read_text().splitlines():
        name, kind, line = entry.split("\t", 2)
        runs, stopped, failed, deleted = [], 0, 0, 0
        for number in range(1, 6):
            d = kit / "results" / f"{name}-r{number}"
            state = (d / "RAN").read_text().strip() if (d / "RAN").exists() else None
            if state is None:
                if number <= 3:
                    notes.append(f"{name}-r{number}: missing (not run, still running, or stopped)")
                continue
            if (d / "LINE").read_text() != line:
                notes.append(f"{name}-r{number}: made with another line, left out")
                continue
            if state != "result":
                notes.append(f"{name}-r{number}: FAILED, {state}")
                failed += 1
                deleted += state == "a deleted row came back"
                continue
            r = json.loads((d / "result.jsonl").read_text())
            r["_held"] = held((d / "env.txt").read_text())
            load = [float(x.split("\t")[1]) for x in (d / "load.tsv").read_text().splitlines()]
            r["_other"] = max(load, default=None)
            if r["aborted_at_op"] or r["ops_done"] < r["ops"]:
                stopped += 1
                notes.append(f"{name}-r{number}: stopped early at {r['ops_done']} of {r['ops']} operations")
                continue
            runs.append(r)
        table[name] = (runs, stopped, failed, deleted)
    print(f"Named version: **{named}**. Driver and tiervec adapter: `{sys.argv[4]}`. Adapters of the other libraries: `{sys.argv[5]}`.\n")
    head = [f"{n} (named)" if n == named else n for n in table]
    print("| | " + " | ".join(head) + " |\n|---|" + "---|" * len(head))
    columns = list(table.values())
    print("| counted runs | " + " | ".join(str(len(runs)) for runs, *_ in columns) + " |")
    print("| stopped early | " + " | ".join(str(stopped) for _, stopped, _, _ in columns) + " |")
    print("| failed runs | " + " | ".join(str(failed) for _, _, failed, _ in columns) + " |")
    print("| runs that returned a deleted row (failed) | " + " | ".join(str(deleted) for *_, deleted in columns) + " |")
    print("| runs that met the limits | " + " | ".join(f"{sum(bool(r['meets_limits']) for r in runs)} of {len(runs) + s + f}" for runs, s, f, _ in columns) + " |")
    print("| runs that missed the tuning target | " + " | ".join(str(sum(r["target_met"] is False for r in runs)) for runs, *_ in columns) + " |")
    for title, get, digits in ROWS:
        cells = []
        for runs, *_ in columns:
            v = [x for r in runs if (x := get(r)) is not None]
            if not v:
                cells.append("not measured")
                continue
            m = median(v)
            spread = "" if len(v) < 2 else f" ({min(v):.{digits}f} to {max(v):.{digits}f})"
            mark = " *" if any(abs(x - m) > 0.05 * abs(m) for x in v) else ""
            cells.append(f"{m:.{digits}f}{spread}{mark}")
        print(f"| {title} | " + " | ".join(cells) + " |")
    if notes:
        print("\n" + "\n".join(f"- {n}" for n in notes))


main()
