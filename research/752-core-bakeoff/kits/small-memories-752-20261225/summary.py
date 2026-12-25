"""Tables of the runs of this kit (humemai/tiervec#331, #752).

    uv run --no-project python -I -B summary.py results/                  one table per test and core type, medians over the runs, and what failed
    uv run --no-project python -I -B summary.py --smoke result.jsonl N... checks that every name N scored rows in every step it can do
"""

import json
import re
import statistics
import sys
from collections import defaultdict
from pathlib import Path

LABEL = re.compile(r"^(.+)-(one1k|one10k|n100|n1000)-([pe])-r([1-3])$")


def at(v, path):
    """The value at "a.b.c", or None."""
    for k in path.split("."):
        if not isinstance(v, dict) or k not in v:
            return None
        v = v[k]
    return v


# column, path in the result, scale, digits
ONE = [
    ("create empty ms", "create_empty.p50_ms", 1, 3),
    ("add from empty p50 ms", "from_empty.add.p50_ms", 1, 3),
    ("add from empty p99 ms", "from_empty.add.p99_ms", 1, 3),
    ("add after 10% build p50 ms", "seeded.add.p50_ms", 1, 3),
    ("add after 10% build p99 ms", "seeded.add.p99_ms", 1, 3),
    ("build ms", "built.build_ms", 1, 1),
    ("search p50 ms (built)", "built.search.search.p50_ms", 1, 3),
    ("search p99 ms (built)", "built.search.search.p99_ms", 1, 3),
    ("recall (built)", "built.search.recall", 1, 3),
    ("search p50 ms (grown from empty)", "from_empty.search.search.p50_ms", 1, 3),
    ("recall (grown from empty)", "from_empty.search.recall", 1, 3),
    ("search p50 ms (grown after 10%)", "seeded.search.search.p50_ms", 1, 3),
    ("recall (grown after 10%)", "seeded.search.recall", 1, 3),
    ("rows in a graph (where the library says)", "built.stats.indexed_vectors", 1, 0),
    ("save ms", "built.save_ms", 1, 1),
    ("disk KiB", "built.disk_bytes", 1 / 1024, 0),
    ("open p50 ms (cold)", "reopen.open.p50_ms", 1, 3),
    ("first search p50 ms", "reopen.first_search.p50_ms", 1, 3),
    ("recall after open", "reopen.recall_after_open", 1, 3),
]
MANY = [
    ("opened", "open.opened", 1, 0),
    ("own KiB per index, open", "open.after_open.own_kib_per_index", 1, 0),
    ("own KiB per index, searched", "open.after_search.own_kib_per_index", 1, 0),
    ("own KiB per index, trimmed", "open.after_search.own_trimmed_kib_per_index", 1, 0),
    ("own KiB per index, after adds", "open.after_adds.own_kib_per_index", 1, 0),
    ("of it in mapped files of the index, KiB in all", "open.after_adds.mapped_own_kib", 1, 0),
    ("threads added", "open.after_adds.threads_over_driver", 1, 0),
    ("open files added", "open.after_adds.open_files_over_driver", 1, 0),
    ("disk KiB per index", "prepare.disk_bytes_per_index", 1 / 1024, 0),
    ("build all s", "prepare.total_s", 1, 1),
    ("open all s", "open.open_all_s", 1, 2),
    ("search p50 ms, first pass", "open.search_first_pass.p50_ms", 1, 3),
    ("search p50 ms", "open.search.p50_ms", 1, 3),
    ("search p99 ms", "open.search.p99_ms", 1, 3),
    ("recall", "open.recall", 1, 3),
    ("add p50 ms", "open.adds.add.p50_ms", 1, 3),
    ("add p99 ms", "open.adds.add.p99_ms", 1, 3),
    ("maintain after adds ms", "open.adds.maintain_ms", 1, 0),
]


def missed(r, path):
    """Whether the search behind a search time ended the effort grid below the recall target."""
    if path == "reopen.first_search.p50_ms":
        return at(r, "built.search.target_met") is not True  # also after a refused search
    if path.startswith(("open.after_search", "open.after_adds")):  # after refused searches, not a searched footprint
        return at(r, "open.searching") is not None
    if path.startswith("open.search"):
        return at(r, "open.target_met") is False
    for tail in (".search.p50_ms", ".search.p99_ms"):
        if path.endswith(tail):
            return at(r, path.removesuffix(tail) + ".target_met") is False
    return False


def rows_of(path):
    return [json.loads(x) for x in path.read_text().splitlines() if x.strip()]


def merged(lines):
    """One run's lines as one result: a one-index run has its result at the top, the many-index run one for each phase."""
    if len(lines) == 1 and lines[0]["phase"] == "one":
        return lines[0]["result"]
    return {x["phase"]: x["result"] for x in lines}


def errors(v, at_=""):
    if isinstance(v, dict):
        if "error" in v:
            yield at_, v["error"]
        for k, x in v.items():
            yield from errors(x, f"{at_}.{k}".strip("."))
        for k in ("failed", "stopped"):
            if v.get(k):
                yield f"{at_}.{k}".strip("."), v[k]


def smoke(path, names):
    by = defaultdict(dict)
    for x in rows_of(Path(path)):
        by[x["label"]][x["phase"]] = x["result"]
    bad = []
    for n in names:
        one = by[f"{n}-one"].get("one")
        many = by[f"{n}-many"]
        checks = {
            "built search": (at(one, "built.search.scored") or 0) > 0
            and (at(one, "built.search.recall") or 0) > 0.5,
            "seeded or from-empty adds": (at(one, "seeded.add.n") or at(one, "from_empty.add.n") or 0) > 0,
            "reopen": (at(one, "reopen.first_search.n") or 0) > 0,
            "many search": (at(many, "open.scored") or 0) > 0 and (at(many, "open.recall") or 0) > 0.5,
            "many adds": (at(many, "open.adds.add.n") or 0) > 0 and at(many, "open.adds.added_found") > 0,
        }
        bad += [f"{n}: {k}" for k, ok in checks.items() if not ok]
        refused = sorted({f"{w}: {e}" for w, e in [*errors(one), *errors(many)]})
        print(
            f"{n}: recall one {at(one, 'built.search.recall')}, many {at(many, 'open.recall')}, "
            f"KiB/index {at(many, 'open.after_search.own_kib_per_index')}, refused or failed: {refused or 'nothing'}"
        )
    if bad:
        sys.exit("NOT SCORED: " + "; ".join(bad))
    print("smoke: every name scored rows")


def table(results):
    runs = defaultdict(list)  # (test, core, name) -> merged results
    failed, notes = [], set()
    pins = {}  # name -> (commit, params) of its first run
    for d in sorted(Path(results).iterdir()):
        m = LABEL.match(d.name)
        if not m or not (d / "RAN").is_file():
            continue
        name, test, core, _ = m.groups()
        if (d / "RAN").read_text().strip() != "result":
            failed.append(d.name)
            continue
        lines = rows_of(d / "result.jsonl")
        words = (d / "env.txt").read_text().split()
        driver = words[words.index("sha") + 1]
        pin = (lines[0]["commit"], json.dumps(lines[0]["params"], sort_keys=True))
        if pins.setdefault("driver", driver) != driver:
            sys.exit(f"{d.name}: another driver commit than an earlier run")
        if pins.setdefault(name, pin) != pin:
            sys.exit(f"{d.name}: the commit or the params of {name} differ from an earlier run: a changed line needs a new name")
        r = merged(lines)
        runs[(test, core, name)].append(r)
        notes |= {(name, test, w, str(e)) for w, e in errors(r)}
    print("# Many small indexes: medians over the runs\n")
    print("A dash: the library does not do that step (see the list below), or the figure was not measured.")
    print("A star: that search did not reach the recall target (or, for memory, was refused): the figure does not compare with the others.\n")
    for test, core in sorted({(t, c) for t, c, _ in runs}):
        cols = ONE if test.startswith("one") else MANY
        names = sorted(n for t, c, n in runs if (t, c) == (test, core))
        print(f"## {test}, {'performance' if core == 'p' else 'efficiency'} cores\n")
        print("| measure | " + " | ".join(f"{n} ({len(runs[(test, core, n)])})" for n in names) + " |")
        print("|---" * (len(names) + 1) + "|")
        for title, path, scale, digits in cols:
            cells = []
            for n in names:
                v = [at(r, path) for r in runs[(test, core, n)]]
                v = [x for x in v if isinstance(x, (int, float))]
                star = "*" if any(missed(r, path) for r in runs[(test, core, n)]) else ""
                cells.append(f"{statistics.median(v) * scale:.{digits}f}{star}" if v else "-")
            print(f"| {title} | " + " | ".join(cells) + " |")
        print()
    if notes:
        print("## What a library refused or did not finish\n")
        for name, test, where, e in sorted(notes):
            print(f"- {name}, {test}, `{where}`: {e}")
    if failed:
        print("\nRuns whose program failed: " + ", ".join(failed))


if __name__ == "__main__":
    if sys.argv[1] == "--smoke":
        smoke(sys.argv[2], sys.argv[3:])
    else:
        table(sys.argv[1])
