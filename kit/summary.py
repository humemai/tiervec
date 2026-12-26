"""Writes the result tables: uv run --no-project python -I summary.py <results folder> [<results folder> ...] [--settings settings.tsv] [--into FILE]...

One table for each size and test, twice: a short one with medians, and a full one where a cell is the median of the counted runs with the lowest and highest.
Every library is shown: one that missed a limit, crashed, or ran out of memory is shown with what happened. Libraries that met every limit come first, then by
the search p99 with waits; a reference line is last. With --into, the text between <!-- table:<size>-<test> --> (short) or <!-- full:<size>-<test> -->
(full) and <!-- /table --> of that file is replaced. Several folders are read as one; a label with a counted run in two of them is an error. Below the tables:
which runs are still due (3 runs each, 5 when a limit is missed in some of them and met in others).
"""

import json
import math
import re
import sys
from collections import Counter
from pathlib import Path
from statistics import mean, median

TESTS = [("100k", "write"), ("100k", "aging"), ("1m", "write"), ("1m", "aging")]
RUNS, MORE_RUNS = 3, 5
PHASES = ("load", "save", "stream", "end")  # not the effort sweep, which is the driver's own


def ms(kind, q):
    return lambda r: r[kind][f"sched_{q}_us"] / 1000 if r[kind]["n"] else None


def call(kind, q):
    """The call alone, without the wait behind the operation before it."""
    return lambda r: r[kind][f"{q}_us"] / 1000 if r[kind]["n"] else None


def idle(q):
    """Searches back to back: the median over the checkpoints."""
    return lambda r: median(c[f"idle_{q}_us"] for c in r["checkpoints"]) / 1000


def borrowed(stats):
    """Bytes of the vectors that a library leaves with the test program and still needs."""
    return (stats or {}).get("borrowed_bytes") or 0


def peak(*phases):
    """MiB of the library's own memory at its peak in these phases, with the vectors it leaves with the test program and still needs ("borrowed_bytes")."""

    def mib(r):
        load = borrowed(r.get("adapter_stats_load"))
        stream = max(
            load, borrowed(r.get("adapter_stats_end")), *(borrowed(c.get("adapter_stats")) for c in r["checkpoints"])
        )
        held = {p: load if p in ("load", "save") else stream for p in phases}
        return max(r["mem"][f"library_peak_{p}"]["total_kib"] / 1024 + held[p] / 1048576 for p in phases)

    return mib


def at_end(r):
    """MiB at the end of the stream after malloc_trim: what the library holds, without freed memory that the C allocator had kept."""
    held = borrowed(r.get("adapter_stats_end"))
    end = r["mem"].get("library_end_trimmed")
    return end["total_kib"] / 1024 + held / 1048576 if end else None


def slowest(r):
    return max((r[k]["sched_max_us"] for k in ("search", "add", "update", "delete") if r[k]["n"]), default=0) / 1000


STREAM_P99 = ms("search", "p99")
FROM_DISK = 0.001  # a tenth of what decides a p99

# (title, figure of one run, digits, title in the short table or None)
COLUMNS = [
    ("recall@10, mean", lambda r: mean(c["recall"] for c in r["checkpoints"]), 4, None),
    ("recall@10, lowest", lambda r: min(c["recall"] for c in r["checkpoints"]), 4, "lowest recall@10"),
    ("recall@10, last", lambda r: r["checkpoints"][-1]["recall"], 4, None),
    ("search p50 back to back (ms)", idle("p50"), 3, None),
    ("search p99 back to back (ms)", idle("p99"), 3, None),
    ("search p50 in the stream (ms)", call("search", "p50"), 3, "search p50 (ms)"),
    ("search p99 in the stream (ms)", call("search", "p99"), 3, "search p99 (ms)"),
    ("search p99 in the stream, waits included (ms)", STREAM_P99, 1, "search p99 with waits (ms)"),
    ("slowest operation (ms)", slowest, 1, "slowest operation (ms)"),
    ("load time (s)", lambda r: r["load_s"], 1, "load time (s)"),
    ("peak memory in use (MiB)", peak(*PHASES), 0, "peak memory (MiB)"),
    ("peak of the first load (MiB)", peak("load"), 0, None),
    ("peak during the stream, any rebuild included (MiB)", peak("stream", "end"), 0, None),
    ("memory at the end, freed memory returned (MiB)", at_end, 0, None),
    ("add p50 (ms)", ms("add", "p50"), 3, "add p50 (ms)"),
    ("update p50 (ms)", ms("update", "p50"), 3, "update p50 (ms)"),
    ("CPU s per 1,000 operations", lambda r: r["cpu_s_per_1000_ops"], 3, "CPU s per 1,000 operations"),
    ("disk (MB)", lambda r: r["size_end"] / 1e6 if r["size_end"] else None, 1, "disk (MB)"),
    ("new rows not found", lambda r: r["probe_not_found"], 0, None),
    ("deleted rows returned", lambda r: r["violations_deleted_returned"], 0, None),
]


def missed(r):
    out = []
    if r["recall_min"] < 0.95:
        out.append("recall below 0.95")
    if r["search"]["n"] and r["search"]["sched_p99_us"] > 100_000:
        out.append("search p99 with waits above 100 ms")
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
    """(result lines, what each counted run missed, run numbers that are counted, the lines they ran with)."""
    rows, verdicts, done, ran_with = [], [], [], set()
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
        verdicts.append(frozenset((missed(rows[-1]) if lines else []) + ([what] if what != "result" else [])))
    return rows, verdicts, done, ran_with


def cell(values, digits, ends=True):
    v = [x for x in values if x is not None]
    if not v:
        return "none"
    f = f"{{:,.{digits}f}}".format
    lo, mid, hi = f(min(v)), f(median(v)), f(max(v))
    return mid if lo == hi or not ends else f"{mid} ({lo} to {hi})"


def read_from_disk(folder):
    """The share of the searches that took over 2 ms and had to read a page of a mapped file from the disk. The kernel throws such pages out when the
    machine is short of memory; no run comes near its own memory limit, so it is the neighbors' doing and not the library's."""
    f = folder / "result.jsonl"
    lines = f.read_text().splitlines() if f.is_file() else []
    s = json.loads(lines[-1])["search"] if lines else {}
    return s.get("over_2ms_with_major_fault", 0) / s["n"] if s.get("n") else 0


def counted(folders):
    """{label: folder of its counted run} over several results folders. Not counted: a run with a KIT_ANY_ override (a trial outside the limits), and one
    in which more than FROM_DISK of the searches waited for the disk (it is due again)."""
    runs = {}
    for folder in folders:
        for ran in sorted(folder.glob("*/RAN")):
            d = ran.parent
            if (d / "env.txt").is_file() and "KIT_ANY_" in (d / "env.txt").read_text():
                continue
            if (share := read_from_disk(d)) > FROM_DISK:
                print(
                    f"{d.name}: {share:.2%} of its searches waited for the disk: not counted, move its folder away and run it again",
                    file=sys.stderr,
                )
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


def lines_of(head, body):
    """A Markdown table. Spaces inside a cell do not break the line, except after a comma or colon and before "(1 of 3 runs)": a narrow page keeps
    "0.95 (0.94 to 0.96)" whole."""
    body = [[re.sub(r"(?<![,:]) (?!\(\d+ (?:of|with) )", "\u00a0", c) for c in x] for x in body]
    return "\n".join("| " + " | ".join(x) + " |" for x in [head, ["---"] * len(head), *body])


def table(runs, libs, size, test, reference=()):
    """(the short table, the full table, the runs that are due)."""
    short, full, due = [], [], []
    for lib in libs:
        rows, verdicts, done, ran_with = read(runs, lib, size, test)
        counts = Counter(x for v in verdicts for x in v)
        bad = [x if n == len(done) else f"{x} ({n} of {len(done)} runs)" for x, n in sorted(counts.items())]
        if len(ran_with) > 1:  # different settings or builds: no median over them
            rows, bad = [], ["not comparable: the runs differ in settings or build"]
        count = str(len(done)) if len(rows) == len(done) else f"{len(done)} ({len(rows)} with a result)"
        name = f"{lib} (reference)" if lib in reference else lib
        misses = ", ".join(bad) or ("none" if rows else "not run")
        p99 = [x for x in map(STREAM_P99, rows) if x is not None]  # none: the stream ended before its first search
        rank = (lib in reference, not rows, bool(bad), median(p99) if p99 else math.inf, lib)
        cells = [cell(map(get, rows), digits) if rows else "no result" for _, get, digits, _ in COLUMNS]
        full.append((rank, [name, count, heat(runs, lib, size, test), misses, *cells]))
        cells = [cell(map(get, rows), digits, False) if rows else "no result" for _, get, digits, s in COLUMNS if s]
        short.append((rank, [name, count, misses, *cells]))
        want = MORE_RUNS if len(set(verdicts[:RUNS])) > 1 else RUNS
        todo = [f"{lib}-{size}-{test}-r{i}" for i in range(1, want + 1) if i not in done]
        if len(ran_with) > 1:
            due.append(
                f"{lib}-{size}-{test}: the runs differ in settings or build ("
                + ", ".join(f"r{i}" for i in done)
                + "): run the older ones again"
            )
        elif todo:
            due.append(" ".join(todo))
    head = ["library", "runs", "limits missed"]
    return (
        lines_of([*head, *[s for *_, s in COLUMNS if s]], [x for _, x in sorted(short)]),
        lines_of(
            ["library", "runs", "slowed by heat", "limits missed", *[c[0] for c in COLUMNS]],
            [x for _, x in sorted(full)],
        ),
        due,
    )


def main(argv):
    into = []
    while "--into" in argv:
        i = argv.index("--into")
        into.append(Path(argv[i + 1]))
        argv = argv[:i] + argv[i + 2 :]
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
        out[f"table:{size}-{test}"], out[f"full:{size}-{test}"], more = table(runs, libs, size, test, reference)
        due += more
    for page in into:
        text = page.read_text(encoding="utf-8")
        kinds = tuple(k for k in ("table", "full") if f"<!-- {k}:" in text) or ("table",)
        for name, body in out.items():
            if not name.startswith(kinds):
                continue
            text, n = re.subn(
                rf"(<!-- {name} -->\n).*?(<!-- /table -->)", lambda m, b=body: f"{m[1]}{b}\n{m[2]}", text, flags=re.S
            )
            if n != 1:
                sys.exit(f"{page}: needs one place for {name}, has {n}")
        page.write_text(text, encoding="utf-8")
    for name, body in out.items():
        print(f"## {name}\n\n{body}\n")
    print("## Runs still due\n\n" + ("\n".join(f"- {x}" for x in due) if due else "None."))


if __name__ == "__main__":
    main(sys.argv[1:])
