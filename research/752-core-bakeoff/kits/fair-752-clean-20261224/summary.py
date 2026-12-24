"""Every candidate side by side: uv run --no-project python -I summary.py <kit> <names.tsv> <driver sha> <adapter sha>.

One table for each size, test (write, aging), host, and core type: none of these is ever mixed. Also reads peers/<host>/, the results folder of another
host. A cell is the median of the counted runs of a name, with
the lowest and highest. The repeat rule (README.txt) is printed per name under each table.
"""

import json
import re
import sys
from pathlib import Path
from statistics import mean, median

# --- every field of a result line that the table reads: a driver that renames one is followed here and nowhere else ---
def paced(kind, q):
    """Latency from the scheduled start of each operation of the stream."""
    return lambda r: r[kind][f"sched_{q}_us"] / 1000 if r[kind]["n"] else None


def idle(q):
    """Back-to-back searches: the median over the checkpoints of each one's figure. The main search time."""
    return lambda r: median(c[f"idle_{q}_us"] for c in r["checkpoints"]) / 1000


def peak(key):
    return lambda r: max(r["mem"][p][key] for p in ("peak_load", "peak_stream")) / 1024


def control(key):
    return lambda r: ((r.get("aging") or {}).get("fresh_control") or {}).get(key)


def recalls(r):
    return [c["recall"] for c in r["checkpoints"]]


def slowest(r):
    return max(r[k]["sched_max_us"] for k in ("search", "add", "update", "delete") if r[k]["n"]) / 1000


def slower_than_fresh(r):
    ratio = control("aged_over_fresh_search_time")(r)
    return None if ratio is None else (ratio - 1) * 100


def stopped_early(r):
    return bool(r["aborted_at_op"]) or r["ops_done"] < r["ops"]


def met_limits(r):
    return bool(r["meets_limits"])


def missed_target(r):
    return r["target_met"] is False


EFFORT = ("effort", lambda r: r["setting"])
LOAD_S = ("load and build (s)", lambda r: r["load_s"])
CPU = ("CPU s per 1,000 operations", lambda r: r["cpu_s_per_1000_ops"])
# 0: the adapter cannot save, so nothing was measured
DISK = ("disk at the end (MB)", lambda r: r["size_end"] / 1e6 if r["size_end"] else None)
NOT_FOUND = ("new rows not found", lambda r: r["probe_not_found"])
ASKED = ("of new rows asked", lambda r: r["probe_checked"])
AFTER_BURST = ("recall@10 after the burst", lambda r: (r.get("aging") or {}).get("recall_after_burst"))

SPREAD = 0.05
SMALL_MS, SMALL_DIFF_MS = 0.1, 0.01
TIE = 0.005
STOP_FACTOR = 1.5


# title, figure of a run, digits, kind: "" plain, "ms" a time that the repeat rule watches, "rule" another figure that it watches
ROWS = [
    ("recall@10 mean", lambda r: mean(recalls(r)), 4, "recall"),
    ("recall@10 min", lambda r: min(recalls(r)), 4, "recall"),
    (*EFFORT, 0, ""),
    ("search p50, back to back (ms)", idle("p50"), 3, "ms"),
    ("search p99, back to back (ms)", idle("p99"), 3, "ms"),
    ("add p50 (ms)", paced("add", "p50"), 3, "ms"),
    ("add p99 (ms)", paced("add", "p99"), 3, ""),
    ("update p50 (ms)", paced("update", "p50"), 3, "ms"),
    ("update p99 (ms)", paced("update", "p99"), 3, ""),
    ("delete p50 (ms)", paced("delete", "p50"), 3, ""),
    ("delete p99 (ms)", paced("delete", "p99"), 3, ""),
    ("slowest operation (ms), median and worst", slowest, 1, "worst"),
    (*LOAD_S, 1, "rule"),
    (*CPU, 3, "rule"),
    ("peak own memory (MiB)", peak("anon_kib"), 0, "rule"),
    ("peak file memory (MiB)", peak("file_kib"), 0, ""),
    (*DISK, 1, ""),
    (*NOT_FOUND, 0, ""),
    (*ASKED, 0, ""),
]
AGING_ROWS = [
    ("aged minus fresh recall@10", control("aged_minus_fresh"), 4, "recall"),
    ("search time, aged against fresh (%)", slower_than_fresh, 1, ""),
    (*AFTER_BURST, 4, "recall"),
]
# shown apart: the searches inside the paced stream. They never ask for more runs.
PACED_ROWS = [
    ("search p50 in the paced stream (ms)", paced("search", "p50"), 3, ""),
    ("search p99 in the paced stream (ms)", paced("search", "p99"), 3, ""),
]


def over(values, kind):
    """The spread max/min - 1 when the repeat rule fires on these values, else None."""
    lo, hi = min(values), max(values)
    if kind == "ms" and median(values) < SMALL_MS and hi - lo < SMALL_DIFF_MS:
        return None
    if lo <= 0:
        return None if hi <= 0 else float("inf")
    spread = hi / lo - 1
    return spread if spread > SPREAD else None


def run_env(env):
    """(resources, times held back, seconds held back, mean cores of other programs) of one run."""
    def delta(key):
        v = [int(x) for x in re.findall(rf"{key} (\d+)", env)]
        return v[-1] - v[-2] if len(v) >= 2 else None

    res = re.findall(r"^resources: (.*)$", env, re.M)
    others = re.findall(r"other cores during the run: mean ([0-9.]+)", env)
    usec = delta("throttled_usec")
    return (res[-1] if res else "not recorded", delta("nr_throttled"), None if usec is None else usec / 1e6, float(others[-1]) if others else None)


def neighbourhood(cells, names):
    """Whether the runs of a table had the same resources, and what each one ran into."""
    runs = {label: v for n in names if n in cells for label, v in cells[n]["env"].items()}
    kinds = sorted({v[0] for v in runs.values()})
    if len(kinds) == 1 and "not recorded" not in kinds:
        print(f"Equal resources: **yes**, all {len(runs)} runs had {kinds[0]}.\n")
    else:
        print("Equal resources: **NO**: " + " / ".join(kinds) + "\n")
    print("| run | times held back by the 2-core limit | seconds held back | other programs, mean cores |\n|---|---|---|---|")
    for label, (_, times, secs, others) in runs.items():
        shown = ["not measured" if x is None else f"{x:.{d}f}" for x, d in ((times, 0), (secs, 1), (others, 2))]
        print(f"| {label} | " + " | ".join(shown) + " |")
    print()


def read(kit, names):
    """(size, test, host, core) -> name -> the runs of it. names: (name, size) -> the line a run of it records."""
    groups, notes = {}, []
    for d in sorted((kit / "results").glob("*-r[1-5]")) + sorted((kit / "peers").glob("*/*-r[1-5]")):
        parts = d.name.rsplit("-", 4)
        if len(parts) != 5 or (parts[0], parts[1]) not in names or parts[2] not in ("write", "aging"):
            continue
        name, size, test, core, _ = parts
        if not (d / "RAN").exists():
            notes.append(f"{d.name}: not counted (still running, or stopped from outside): run it again")
            continue
        if (d / "LINE").read_text().strip() != names[name, size]:
            notes.append(f"{d.name}: made with other pins or another setting, left out")
            continue
        host = (d / "HOST").read_text().strip()
        cell = groups.setdefault((size, test, host, core), {}).setdefault(name, {"runs": [], "stopped": 0, "failed": [], "env": {}})
        state = (d / "RAN").read_text().strip()
        cell["env"][d.name] = run_env((d / "env.txt").read_text())
        if state != "result":
            cell["failed"].append(f"{d.name}: {state}")
            continue
        r = json.loads((d / "result.jsonl").read_text())
        if stopped_early(r):
            cell["stopped"] += 1
            notes.append(f"{d.name} on {host}: stopped early at {r['ops_done']} of {r['ops']} operations")
        else:
            cell["runs"].append(r)
    return groups, notes


def may_stop(cells, names):
    """The stop rule after round 1 (README.txt): printed, never applied by itself."""
    print("After round 1 (stop rule):\n")
    found = False
    measures = [idle("p50"), CPU[1], peak("anon_kib")]
    first = {n: cells[n]["runs"][0] for n in names if n in cells and cells[n]["runs"]}
    for n in names:
        if n not in cells:
            continue
        if n not in first:
            found = True
            print(f"- {n}: may stop, no run of it got to the end")
            continue
        mine = [get(first[n]) for get in measures]
        for other, r in first.items():
            theirs = [get(r) for get in measures]
            if other != n and min(recalls(r)) > min(recalls(first[n])) - TIE and all(m >= STOP_FACTOR * t for m, t in zip(mine, theirs)):
                found = True
                print(f"- {n}: may stop, {other} has at least its lowest recall and is {STOP_FACTOR} times better in search p50, CPU, and memory")
                break
    if not found:
        print("- none")
    print()


def table(cells, names, rows, counts_too=True):
    shown = [n for n in names if n in cells]
    counts = {n: len(cells[n]["runs"]) + cells[n]["stopped"] + len(cells[n]["failed"]) for n in shown}
    print("| | " + " | ".join(shown) + " |\n|---|" + "---|" * len(shown))
    if counts_too:
        print("| runs (all count) | " + " | ".join(str(counts[n]) for n in shown) + " |")
        print("| stopped early (not in the medians) | " + " | ".join(str(cells[n]["stopped"]) for n in shown) + " |")
        print("| crashed or returned a deleted row | " + " | ".join(str(len(cells[n]["failed"])) for n in shown) + " |")
        print("| runs that met the limits | " + " | ".join(f"{sum(met_limits(r) for r in cells[n]['runs'])} of {counts[n]}" for n in shown) + " |")
        print("| runs that missed the recall target of the effort rule | " + " | ".join(str(sum(missed_target(r) for r in cells[n]["runs"])) for n in shown) + " |")
    for title, get, digits, kind in rows:
        values = {n: [x for r in cells[n]["runs"] if (x := get(r)) is not None] for n in shown}
        medians = {n: median(v) for n, v in values.items() if v}
        best = max(medians.values(), default=0)
        tied = [n for n, m in medians.items() if best - m < TIE] if kind == "recall" else []
        out = []
        for n in shown:
            v = values[n]
            if not v:
                out.append("not measured")
                continue
            if kind == "worst":
                out.append(f"{median(v):.{digits}f}, worst {max(v):.{digits}f}")
                continue
            text = f"{median(v):.{digits}f}"
            if len(v) > 1:
                text += f" ({min(v):.{digits}f} to {max(v):.{digits}f})"
            if n in tied and len(tied) > 1:
                text += " tie"
            if kind in ("ms", "rule") and counts[n] >= 5 and over(v, kind) is not None:
                text += " **varies**"
            out.append(text)
        print(f"| {title} | " + " | ".join(out) + " |")
    print()


def repeats(cells, names):
    print("Repeat rule:\n")
    for n in names:
        cell = cells.get(n, {"runs": [], "stopped": 0, "failed": []})
        count = len(cell["runs"]) + cell["stopped"] + len(cell["failed"])
        if count < 3:
            print(f"- {n}: {count} of the first 3 runs, {3 - count} to go")
            continue
        three = cell["runs"][:3]
        why = []
        for title, get, _, kind in ROWS:
            if kind not in ("ms", "rule"):
                continue
            v = [x for r in three if (x := get(r)) is not None]
            if len(v) > 1 and (spread := over(v, kind)) is not None:
                why.append(f"{title} {spread * 100:.0f}%")
        if not why:
            print(f"- {n}: 3 runs are enough")
        elif count < 5:
            print(f"- {n}: **needs r4 and r5** ({', '.join(why)})")
        else:
            print(f"- {n}: has its 5 runs (the first three spread in {', '.join(why)}); no more")
    for n in names:
        for f in cells.get(n, {}).get("failed", []):
            print(f"- {f}")
    print()


def main():
    kit = Path(sys.argv[1])
    names = {(n, size): line for n, size, line in (x.split("\t") for x in Path(sys.argv[2]).read_text().splitlines())}
    every = list(dict.fromkeys(n for n, _ in names))
    groups, notes = read(kit, names)
    print(f"Driver and tiervec adapter: `{sys.argv[3]}`. Adapters of the other libraries: `{sys.argv[4]}`.\n")
    print(f"`tie`: within {TIE} of the highest recall of the row. `varies`: still more than 5% apart after 5 runs.\n")
    cores = {"p": "performance cores", "e": "efficiency cores"}
    order = lambda g: (list(dict.fromkeys(s for _, s in names)).index(g[0][0]), g[0][1] != "write", g[0])
    for (size, test, host, core), cells in sorted(groups.items(), key=order):
        print(f"## {size}, {test} stream, {host}, {cores[core]}\n")
        table(cells, every, ROWS + (AGING_ROWS if test == "aging" else []))
        print("Searches inside the paced stream, apart:\n")
        table(cells, every, PACED_ROWS, counts_too=False)
        may_stop(cells, every)
        repeats(cells, every)
        neighbourhood(cells, every)
    overridden = sorted(d.parent.name for d in [*(kit / "results").glob("*-r[1-5]/env.txt"), *(kit / "peers").glob("*/*-r[1-5]/env.txt")] if re.search(r"^KIT overrides: \S", d.read_text(), re.M))
    if overridden:
        print(f"**Runs made with KIT_ overrides, not to be compared:** {', '.join(overridden)}\n")
    if notes:
        print("\n".join(f"- {n}" for n in notes))


main()
