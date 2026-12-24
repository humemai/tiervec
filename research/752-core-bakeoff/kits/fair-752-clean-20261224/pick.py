"""The pick rule of humemai/tiervec#752, the same for every library, and the check of settings.tsv.

    uv run --no-project python -I pick.py check settings.tsv
    uv run --no-project python -I pick.py settings settings.tsv <results> <picked.tsv>
    uv run --no-project python -I pick.py between <picked.tsv> <results> <chosen.tsv>

The rule: among the settings that meet every limit, the lowest geometric mean of back-to-back search p50 and CPU per 1,000 operations; of equals,
the one listed first. (The rule of the first round took the lowest CPU alone. It gave FAISS a weak graph that needed three times the search time at
1,000,000 rows.) A library none of whose settings meets every limit still enters: among its runs that got to the end without a deleted row or a
failed maintenance, those whose lowest recall is within 0.005 of the highest, by the same geometric mean; without such a run, its first setting.
A picked setting whose build effort is below 200 is also written as `<library>b200`, the same setting at 200 (Qdrant without ef_construct: indexing_effort high): it runs round 1 of the 1m write test,
and `between` chooses one of the two for the rest of 1m by the same rule.
"""

import json
import sys
from math import sqrt
from pathlib import Path
from statistics import median

BUILD_EFFORTS = ("ef_construction", "ef_construct", "L_build", "graph.efConstruction")
MIN_EFFORT = 200
RECALL_MARGIN = 0.005


def settings(path):
    """[(name, library, params text)], refusing two settings of a library with the same params."""
    out, seen = [], {}
    for line in Path(path).read_text().splitlines():
        if not line or line.startswith("#"):
            continue
        name, library, params = line.split("\t")
        key = (library, json.dumps(json.loads(params), sort_keys=True))
        if key in seen:
            sys.exit(f"settings.tsv: {name} and {seen[key]} give the same params")
        seen[key] = name
        out.append((name, library, params))
    return out


def clean(r):
    return r["aborted_at_op"] == 0 and r["ops_done"] >= r["ops"] and r["violations_deleted_returned"] == 0 and r["maintain"]["error"] is None


def cost(r):
    return sqrt(median(c["idle_p50_us"] for c in r["checkpoints"]) * r["cpu_s_per_1000_ops"])


def unfinished(r):
    """The driver stopped waiting for the maintenance owed at the end: the CPU figure is a lower bound."""
    return not r["maintain"]["drain"]["complete"]


def pick(runs):
    """runs: (name, result or None) in the order of the file. Returns (name, why)."""
    ended = [(n, r) for n, r in runs if r and clean(r)]
    good, word = [(n, r) for n, r in ended if r["meets_limits"]], "meets every limit"
    if not good:
        if not ended:
            return runs[0][0], "NO RUN GOT TO THE END CLEANLY, so the first enters"
        top = max(min(c["recall"] for c in r["checkpoints"]) for _, r in ended)
        good = [(n, r) for n, r in ended if min(c["recall"] for c in r["checkpoints"]) >= top - RECALL_MARGIN]
        word = "NONE MEETS EVERY LIMIT, the cheapest near the highest recall"
    name, r = min(good, key=lambda x: (unfinished(x[1]), cost(x[1])))  # a CPU lower bound never wins; min keeps the first of equals
    if unfinished(r):
        word += ", CLEANUP NOT FINISHED in every such run (CPU is a lower bound)"
    return name, f"{word}: geometric mean {cost(r):.3f}"


def read(folder):
    if not (folder / "RAN").is_file():
        sys.exit(f"pick: {folder.name} has no counted run")
    path = folder / "result.jsonl"
    lines = [x for x in path.read_text().split("\n") if x.strip()] if path.is_file() else []
    return json.loads(lines[-1]) if lines and (folder / "RAN").read_text().strip() == "result" else None


def at_200(library, params):
    """The same params with every build effort below 200 raised to 200, or None when there is none. Qdrant's default build stands for 100: without an
    ef_construct and below indexing_effort high, its 200 form is indexing_effort high."""
    p = json.loads(params)
    low = [k for k in BUILD_EFFORTS if k in p and p[k] < MIN_EFFORT]
    up = dict.fromkeys(low, MIN_EFFORT)
    if library == "qdrant" and "ef_construct" not in p and p.get("indexing_effort") not in ("high", "xhigh"):
        up = {"indexing_effort": "high"}
    return json.dumps({**p, **up}, separators=(",", ":")) if up else None


def main(argv):
    what = argv[0]
    if what == "check":
        settings(argv[1])
    elif what == "settings":
        rows, results, out = settings(argv[1]), Path(argv[2]), []
        for library in dict.fromkeys(lib for _, lib, _ in rows):
            mine = {n: p for n, lib, p in rows if lib == library}
            name, why = pick([(n, read(results / f"{n}-write")) for n in mine])
            print(f"{library}: {name} ({why})")
            out.append(f"{library}\t{library}\t{mine[name]}\n")
            if higher := at_200(library, mine[name]):
                print(f"{library}: its build effort is below {MIN_EFFORT}, {library}b200 enters round 1 of the 1m write test")
                out.append(f"{library}b200\t{library}\t{higher}\n")
        Path(argv[3]).write_text("".join(out))
    elif what == "between":
        results, out = Path(argv[2]), []
        for line in Path(argv[1]).read_text().splitlines():
            name, library, _ = line.split("\t")
            if name == f"{library}b200":
                name, why = pick([(n, read(results / f"{n}-1m-write-p-r1")) for n in (library, f"{library}b200")])
                print(f"{library}: {name} for the rest of 1m ({why})")
                out.append(f"{library}\t{name}\n")
        Path(argv[3]).write_text("".join(out))
    else:
        sys.exit(f"pick.py: unknown step {what}")


if __name__ == "__main__":
    main(sys.argv[1:])
