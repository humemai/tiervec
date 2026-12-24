"""One markdown table from the run folders of the filtered-search kit (results.jsonl, one line per case, group, method and effort):
    uv run --no-project python -I summarize.py [--smoke] DIR [DIR ...]
With several runs of an engine a cell is the median and, in brackets, the least and the largest. With --smoke the lines are also checked:
every engine answered every group, the exact SQL baseline has a recall of 1, and no search returned a row too few in it."""
import json
import pathlib
import statistics
import sys

ENGINES = ["exact", "tiervec", "dkm", "vec1-flat", "vec1-ivf"]
NAMES = {
    ("exact", "sql"): "no index, exact in SQL",
    ("tiervec", "filter"): "tiervec, filter in the search",
    ("dkm", "filter"): "DiskANN3, filter in the search",
    ("vec1-flat", "metadata"): "vec1 flat, its metadata filter",
    ("vec1-flat", "all-rows"): "vec1 flat, all rows in order",
    ("vec1-ivf", "metadata"): "vec1 IVF, its metadata filter",
    ("vec1-ivf", "all-rows"): "vec1 IVF, all rows in order",
}
COLUMNS = [  # title, key, scale, decimals
    ("recall@10", "recall", 1, 3),
    ("queries short of rows", "short", 1, 0),
    ("search p50 ms", "p50_us", 0.001, 2),
    ("search p99 ms", "p99_us", 0.001, 2),
    ("of p50, row set ms", "set_p50_us", 0.001, 2),
    ("CPU ms per query", "cpu_ms", 1, 2),
    ("peak MiB", "peak_kib", 1 / 1024, 0),
]


def cell(values, decimals):
    mid = f"{statistics.median(values):.{decimals}f}"
    return mid if len(values) == 1 else f"{mid} [{min(values):.{decimals}f}, {max(values):.{decimals}f}]"


args = sys.argv[1:]
smoke = bool(args) and args[0] == "--smoke"
if smoke:
    args = args[1:]
rows = {}
for d in map(pathlib.Path, args):
    for line in (d / "results.jsonl").read_text().splitlines():
        r = json.loads(line)
        key = (r["case"], r["group"], ENGINES.index(r["engine"]), r["method"], r["at"], r["engine"])
        rows.setdefault(key, []).append(r)


def order(key):
    case, group, engine, method, at, _ = key
    form, _, share = case.partition("-")
    return (form != "none", form, -int(share or 100), group, engine, method, at != "unfiltered")


print("Search time includes reading the row set where the engine takes a set. 'all rows in order' is what HumemDB does above 100,000")
print("selected rows. Effort: nprobe (vec1 IVF), ef (tiervec) or the search list (DiskANN3); 'raised' is the effort that reaches a recall of 0.97 in that case.\n")
print("| case | queries | engine and method | effort | " + " | ".join(c[0] for c in COLUMNS) + " |")
print("|---|---|---|---|" + "---|" * len(COLUMNS))
for key in sorted(rows, key=order):
    case, group, _, method, at, engine = key
    runs = rows[key]
    effort = "none" if runs[0]["effort"] == 0 else f"{runs[0]['effort']}" + (" (raised)" if at == "raised" else "")
    name = NAMES[(engine, method)]
    if case == "none" and engine.startswith("vec1"):
        name = f"{engine}, no filter"
    values = " | ".join(cell([r[k] * s for r in runs], d) for _, k, s, d in COLUMNS)
    print(f"| {case} | {group} | {name} | {effort} | {values} |")
if not all(r["peak_of_case"] for runs in rows.values() for r in runs):
    print("\nThe peak could not be reset between cases here: it is the peak of the run so far.")
if smoke:
    problems = []
    groups = {(k[0], k[1]) for k in rows}
    for e in ENGINES:
        have = {(k[0], k[1]) for k in rows if k[5] == e}
        if have != groups or len(groups) != 13:
            problems.append(f"{e}: {len(have)} of {len(groups)} groups (13 expected)")
    problems += [
        f"exact: {k[0]} {k[1]}: recall {r['recall']}, short {r['short']}"
        for k, runs in rows.items()
        if k[5] == "exact"
        for r in runs
        if r["recall"] < 0.999 or r["short"]
    ]
    for p in problems:
        print(p)
    sys.exit(1 if problems else 0)
