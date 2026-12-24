"""The pick rule of humemai/tiervec#752, the same for every library, and the check of settings.tsv.

    uv run --no-project python -I pick.py check settings.tsv
    uv run --no-project python -I pick.py settings <settings with the tiervec versions> <results> <picked.tsv> <tiervec-aging.tsv>
    uv run --no-project python -I pick.py between <picked.tsv> <results> <chosen.tsv>

The rule: among the settings that meet every limit, the lowest geometric mean of back-to-back search p50 and CPU per 1,000 operations; of equals,
the one listed first. (The rule of the first round took the lowest CPU alone. It gave FAISS a weak graph that needed three times the search time at
1,000,000 rows.) A library none of whose settings meets every limit still enters: among its runs that got to the end without a deleted row or a
failed maintenance, those whose lowest recall is within 0.005 of the highest, by the same geometric mean; without such a run, its first setting.
A picked setting whose build effort is below 200 is also written as `<library>b200`, the same setting at 200 (Qdrant without ef_construct: indexing_effort high): it runs round 1 of the 1m write test,
and `between` chooses one of the two for the rest of 1m by the same rule.
tiervec's candidates are the versions of versions.tsv (columns 4 and 5 of a line: version and commit), and its pick has a second condition, from the
version tests' aging runs (tiervec-aging.tsv): against `base`, not more than 0.005 lower in recall and not more than 10% slower in back-to-back search;
otherwise the next one by the pick rule. When none passes, `base`.
"""

import json
import sys
from math import sqrt
from pathlib import Path
from statistics import median

BUILD_EFFORTS = ("ef_construction", "ef_construct", "L_build", "graph.efConstruction")
MIN_EFFORT = 200
RECALL_MARGIN = 0.005


AGING_RECALL, AGING_SEARCH = 0.005, 1.10


def settings(path):
    """[(name, library, params text, version or None)], refusing two settings of a library with the same params (and, for a tiervec version, commit)."""
    out, seen = [], {}
    for line in Path(path).read_text().splitlines():
        if not line or line.startswith("#"):
            continue
        name, library, params, *version = line.split("\t")
        key = (library, json.dumps(json.loads(params), sort_keys=True), tuple(version[1:]))
        if key in seen:
            sys.exit(f"settings.tsv: {name} and {seen[key]} give the same params")
        seen[key] = name
        out.append((name, library, params, version[0] if version else None))
    return out


def clean(r):
    return r["aborted_at_op"] == 0 and r["ops_done"] >= r["ops"] and r["violations_deleted_returned"] == 0 and r["maintain"]["error"] is None


def cost(r):
    return sqrt(median(c["idle_p50_us"] for c in r["checkpoints"]) * r["cpu_s_per_1000_ops"])


def unfinished(r):
    """The driver stopped waiting for the maintenance owed at the end: the CPU figure is a lower bound."""
    return not r["maintain"]["drain"]["complete"]


def aging_table(path):
    """tiervec-aging.tsv: version<TAB>lowest recall@10<TAB>back-to-back search p50 in ms, of the version tests' aging runs."""
    rows = [x.split("\t") for x in Path(path).read_text().splitlines() if x and not x.startswith("#")]
    return {v: (float(recall), float(ms)) for v, recall, ms in rows}


def by_aging(ranked, table):
    """ranked: version names, the best by the pick rule first. Returns (version, why) by the second condition."""
    for v in ranked:
        for need in ("base", v):
            if need not in table:
                sys.exit(f"tiervec-aging.tsv has no row for {need}: fill in the version tests' aging figures")
        recall, ms = table[v]
        if recall >= table["base"][0] - AGING_RECALL - 1e-9 and ms <= table["base"][1] * AGING_SEARCH + 1e-9:
            return v, f"aging against base: recall {recall} vs {table['base'][0]}, search {ms} vs {table['base'][1]} ms"
        print(f"tiervec: {v} is worse than base in the aging version tests (recall {recall}, search {ms} ms): the next one")
    return "base", "no version passes the aging condition: base"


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
        for library in dict.fromkeys(lib for _, lib, _, _ in rows):
            mine = {n: (p, v) for n, lib, p, v in rows if lib == library}
            runs = [(n, read(results / f"{n}-write")) for n in mine]
            if library == "tiervec":
                ranked, rest = [], runs
                while rest:  # the order of the pick rule: the pick, then the pick among the others, and so on
                    best, _ = pick(rest)
                    ranked.append(best)
                    rest = [x for x in rest if x[0] != best]
                version, why = by_aging([mine[n][1] for n in ranked], aging_table(argv[4]))
                name = next(n for n in mine if mine[n][1] == version)
            else:
                name, why = pick(runs)
            params, version = mine[name]
            print(f"{library}: {name} ({why})")
            out.append(f"{library}\t{library}\t{params}" + (f"\t{version}" if version else "") + "\n")
            if higher := at_200(library, params):
                print(f"{library}: its build effort is below {MIN_EFFORT}, {library}b200 enters round 1 of the 1m write test")
                out.append(f"{library}b200\t{library}\t{higher}" + (f"\t{version}" if version else "") + "\n")
        Path(argv[3]).write_text("".join(out))
    elif what == "between":
        results, out = Path(argv[2]), []
        for line in Path(argv[1]).read_text().splitlines():
            name, library = line.split("\t")[:2]
            if name == f"{library}b200":
                name, why = pick([(n, read(results / f"{n}-1m-write-p-r1")) for n in (library, f"{library}b200")])
                print(f"{library}: {name} for the rest of 1m ({why})")
                out.append(f"{library}\t{name}\n")
        Path(argv[3]).write_text("".join(out))
    else:
        sys.exit(f"pick.py: unknown step {what}")


if __name__ == "__main__":
    main(sys.argv[1:])
