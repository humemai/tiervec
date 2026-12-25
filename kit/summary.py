"""Writes the result tables: uv run --no-project python -I summary.py <results folder> [<results folder> ...] [--settings settings.tsv] [--into README.md]

One table for each size and test. A cell is the median of the counted runs of a library, with the lowest and highest. Every library is shown: one that missed
a limit, crashed, or ran out of memory is shown with what happened. With --into, the text between <!-- table:<size>-<test> --> and <!-- /table --> of that file
is replaced. Several folders
are read as one (a line that changed gets a new kit folder); a label with a counted run in two of them is an error. Below the tables: which runs are still due (3 runs each, up to 5 when the runs differ by more than 5%).
"""

import json
import re
import sys
from pathlib import Path
from statistics import mean, median

TESTS = [("100k", "write"), ("100k", "aging"), ("1m", "write"), ("1m", "aging")]
RUNS, MORE_RUNS, SPREAD = 3, 5, 0.05
PHASES = ("load", "save", "stream", "end")  # not the effort sweep, which is the driver's own


def ms(kind, q):
    return lambda r: r[kind][f"sched_{q}_us"] / 1000 if r[kind]["n"] else None


def idle(q):
    """Searches back to back: the median over the checkpoints."""
    return lambda r: median(c[f"idle_{q}_us"] for c in r["checkpoints"]) / 1000


def peak(*phases):
    """MiB of the library's own memory at its peak in these phases."""
    return lambda r: max(r["mem"][f"library_peak_{p}"]["total_kib"] for p in phases) / 1024


def slowest(r):
    return max(r[k]["sched_max_us"] for k in ("search", "add", "update", "delete") if r[k]["n"]) / 1000


# (title, figure of one run, digits, whether the repeat rule watches it)
COLUMNS = [
    ("recall@10, mean", lambda r: mean(c["recall"] for c in r["checkpoints"]), 4, False),
    ("recall@10, lowest", lambda r: min(c["recall"] for c in r["checkpoints"]), 4, False),
    ("recall@10, last", lambda r: r["checkpoints"][-1]["recall"], 4, False),
    ("search p50 (ms)", idle("p50"), 3, True),
    ("search p99 (ms)", idle("p99"), 3, True),
    ("search p99 in the stream, waits included (ms)", ms("search", "p99"), 1, False),
    ("add p50 (ms)", ms("add", "p50"), 3, True),
    ("update p50 (ms)", ms("update", "p50"), 3, True),
    ("slowest operation (ms)", slowest, 1, False),
    ("CPU s per 1,000 operations", lambda r: r["cpu_s_per_1000_ops"], 3, True),
    ("load time (s)", lambda r: r["load_s"], 1, True),
    ("peak memory in use (MiB)", peak(*PHASES), 0, True),
    ("peak of the first load (MiB)", peak("load"), 0, False),
    ("peak during the stream, any rebuild included (MiB)", peak("stream", "end"), 0, False),
    ("disk (MB)", lambda r: r["size_end"] / 1e6 if r["size_end"] else None, 1, False),
    ("new rows not found", lambda r: r["probe_not_found"], 0, False),
    ("deleted rows returned", lambda r: r["violations_deleted_returned"], 0, False),
]


def missed(r):
    out = []
    if r["recall_min"] < 0.95:
        out.append("recall below 0.95")
    if r["search"]["n"] and r["search"]["sched_p99_us"] > 100_000:
        out.append("search p99 above 100 ms")
    if slowest(r) > 1000:
        out.append("an operation above 1 s")
    if r["aborted_at_op"] or r["ops_done"] < r["ops"]:
        out.append("stream not finished")
    if r["violations_deleted_returned"]:
        out.append("deleted row returned")
    if r["target_met"] is False:
        out.append("recall target not reached")
    return out


def read(runs, lib, size, test):
    """(result lines, what happened to the runs that have none, run numbers that are counted, the lines they ran with)."""
    rows, events, done, ran_with = [], [], [], set()
    for i in range(1, MORE_RUNS + 1):
        d = runs.get(f"{lib}-{size}-{test}-r{i}")
        if d is None:
            continue
        done.append(i)
        ran_with.add((d / "LINE").read_text() if (d / "LINE").is_file() else "")
        what = (d / "RAN").read_text().strip()
        lines = (d / "result.jsonl").read_text().splitlines() if (d / "result.jsonl").is_file() else []
        if lines:
            rows.append(json.loads(lines[-1]))
        if what != "result":
            events.append(what)
    return rows, events, done, ran_with


def cell(values, digits):
    v = [x for x in values if x is not None]
    if not v:
        return "none"
    f = f"{{:,.{digits}f}}".format
    lo, mid, hi = f(min(v)), f(median(v)), f(max(v))
    return mid if lo == hi else f"{mid} ({lo} to {hi})"


def spread(rows):
    """The watched figures whose runs differ by more than SPREAD of their median."""
    out = []
    for title, get, _, watched in COLUMNS:
        v = [x for x in map(get, rows) if x is not None] if watched else []
        if len(v) > 1:
            d, m = max(v) - min(v), median(v)
            tiny = title.endswith("(ms)") and m < 0.1 and d <= 0.01
            if m and d / m > SPREAD and not tiny:
                out.append(title)
    return out


def counted(folders):
    """{label: folder of its counted run} over several results folders. A run with a KIT_ANY_ override (a trial outside the limits) is not counted."""
    runs = {}
    for folder in folders:
        for ran in sorted(folder.glob("*/RAN")):
            d = ran.parent
            if (d / "env.txt").is_file() and "KIT_ANY_" in (d / "env.txt").read_text():
                continue
            if d.name in runs:
                sys.exit(f"{d.name} has a counted run in two folders: {runs[d.name]} and {d}")
            runs[d.name] = d
    return runs


def heat(runs, lib, size, test):
    """The highest share of the measured time that the processor was slowed by heat, over the runs, when it is above 1%."""
    shares = [0.0]
    for i in range(1, MORE_RUNS + 1):
        d = runs.get(f"{lib}-{size}-{test}-r{i}")
        if d and (d / "env.txt").is_file():
            shares += [
                float(x) for x in re.findall(r"^package throttled .*\(([0-9.]+)%\)", (d / "env.txt").read_text(), re.M)
            ]
    return f"{max(shares):.1f}%" if max(shares) > 1 else "none"


def table(runs, libs, size, test, reference=()):
    head = ["library", "runs", "slowed by heat", "limits missed", *[c[0] for c in COLUMNS]]
    lines = ["| " + " | ".join(head) + " |", "|" + " --- |" * len(head)]
    due = []
    for lib in libs:
        rows, events, done, ran_with = read(runs, lib, size, test)
        bad = sorted({*events, *(m for r in rows for m in missed(r))})
        if len(ran_with) > 1:  # different settings or builds: no median over them
            rows, bad = [], ["not comparable: the runs differ in settings or build"]
        cells = [cell(map(get, rows), digits) if rows else "no result" for _, get, digits, _ in COLUMNS]
        lines.append(
            "| "
            + " | ".join(
                [
                    f"{lib} (reference)" if lib in reference else lib,
                    str(len(done)),
                    heat(runs, lib, size, test),
                    ", ".join(bad) or ("none" if rows else "not run"),
                    *cells,
                ]
            )
            + " |"
        )
        want = MORE_RUNS if spread(rows[:RUNS]) else RUNS
        todo = [f"{lib}-{size}-{test}-r{i}" for i in range(1, want + 1) if i not in done]
        if len(ran_with) > 1:
            due.append(
                f"{lib}-{size}-{test}: the runs differ in settings or build ("
                + ", ".join(f"r{i}" for i in done)
                + "): run the older ones again"
            )
        elif todo:
            due.append(" ".join(todo))
    return "\n".join(lines), due


def main(argv):
    into = None
    if "--into" in argv:
        i = argv.index("--into")
        into, argv = Path(argv[i + 1]), argv[:i] + argv[i + 2 :]
    settings = Path(__file__).parent / "settings.tsv"
    if "--settings" in argv:
        i = argv.index("--settings")
        settings, argv = Path(argv[i + 1]), argv[:i] + argv[i + 2 :]
    if not argv:
        sys.exit("no results folder")
    runs = counted(dict.fromkeys(Path(x).resolve() for x in argv))
    lines = [x.split("\t") for x in settings.read_text().splitlines() if x and not x.startswith("#")]
    libs = [x[0] for x in lines]
    reference = {x[0] for x in lines if len(x) > 3 and "reference" in x[3].split(",")}
    out, due = {}, []
    for size, test in TESTS:
        out[f"{size}-{test}"], more = table(runs, libs, size, test, reference)
        due += more
    if into:
        text = into.read_text()
        for name, body in out.items():
            text, n = re.subn(
                rf"(<!-- table:{name} -->\n).*?(<!-- /table -->)",
                lambda m, b=body: f"{m[1]}{b}\n{m[2]}",
                text,
                flags=re.S,
            )
            if n != 1:
                sys.exit(f"{into}: needs exactly one place for table {name}")
        into.write_text(text)
    for name, body in out.items():
        print(f"## {name}\n\n{body}\n")
    print("## Runs still due\n\n" + ("\n".join(f"- {x}" for x in due) if due else "None."))


if __name__ == "__main__":
    main(sys.argv[1:])
