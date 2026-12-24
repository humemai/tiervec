"""The pick rule of humemai/tiervec#752, the same for every library, and the check of settings.tsv.

    uv run --no-project python -I pick.py check settings.tsv
    uv run --no-project python -I pick.py settings <settings with the tiervec versions> <results> <picked.tsv> <tiervec-aging.tsv> <tiervec-1m.tsv>
    uv run --no-project python -I pick.py between <picked.tsv> <results> <chosen.tsv>
    uv run --no-project python -I pick.py room <result folder> <params>

The rule: among the settings that meet every limit, the lowest geometric mean of back-to-back search p50 and CPU per 1,000 operations; of equals,
the one listed first. (The rule of the first round took the lowest CPU alone. It gave FAISS a weak graph that needed three times the search time at
1,000,000 rows.) A library none of whose settings meets every limit still enters: among its runs that got to the end without a deleted row or a
failed maintenance, those whose lowest recall is within 0.005 of the highest, by the same geometric mean; without such a run, its first setting.
A picked setting whose build effort is below 200 is also written as `<library>b200`, the same setting at 200 (Qdrant without ef_construct: indexing_effort high): it runs round 1 of the 1m write test,
and `between` chooses one of the two for the rest of 1m by the same rule.
RaBitQ: a row whose settings run reports capacity_doublings above 0 (its adapter's reserve was outgrown, and the graph copied under the lock) is never
taken. It runs again as <row>-room with a larger reserve_factor (`room` prints those params, or nothing when the run had none), and that row
stands in its place.
tiervec's candidates are the versions of versions.tsv (columns 4 and 5 of a line: version and commit). The best THREE enter the main rounds, the
same three at 100k and at 1m, chosen on development rows from the settings step, the version tests' aging runs (tiervec-aging.tsv), and the
1,000,000-row write test (tiervec-1m.tsv). One of them is the lead, named `tiervec`; the other two are named tiervec-<version>. A version qualifies
when its settings run meets every limit, it is in the aging runs not more than 0.005 lower in recall and not more than 10% slower in back-to-back
search than `base`, and at 1m its lowest recall is at least 0.95 and no update is slower than 1 s. Qualified versions come first, each group by the
pick rule over both sizes (the geometric mean of the 100k and the 1m figure of it). The lead is the first; when none qualifies, `base`.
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
LARGE_RECALL, LARGE_SLOWEST_MS = 0.95, 1000.0  # the driver's own limits that tiervec-1m.tsv can show
VERSIONS_ENTERED = 3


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


def version_table(path, versions, figures):
    """A table of a version test: version<TAB>figures. A line for every version, with `-` in every column for one that was not run; base was run."""
    text = Path(path).read_text() if Path(path).is_file() else ""
    out = {}
    for line in text.splitlines():
        if not line or line.startswith("#"):
            continue
        version, *cells = line.split("\t")
        if len(cells) != figures or version in out:
            sys.exit(f"{Path(path).name}: {version}: one line with {figures} figures for each version")
        out[version] = None if cells == ["-"] * figures else tuple(map(float, cells))
    if missing := [v for v in versions if v not in out]:
        sys.exit(f"{Path(path).name} has no line for {', '.join(missing)} (`-` in every column when it was not run)")
    if out.get("base") is None:
        sys.exit(f"{Path(path).name} has no figures for base")
    return out


def rank_versions(runs, aging, large):
    """runs: (version, settings result or None) in the order of versions.tsv. aging: lowest recall, back-to-back p50 ms. large (1,000,000 rows): lowest
    recall, back-to-back p50 ms, CPU s per 1,000 operations, slowest update ms, peak memory MiB. Returns [(version, qualifies, what failed)], best first."""
    out = []
    for place, (v, r) in enumerate(runs):
        ended = bool(r) and clean(r)
        failed = [] if ended and r["meets_limits"] and not unfinished(r) else ["limits at 100k"]
        a, b = aging[v], large[v]
        if a is None or a[0] < aging["base"][0] - AGING_RECALL - 1e-9 or a[1] > aging["base"][1] * AGING_SEARCH + 1e-9:
            failed.append("aging against base")
        if b is None or b[0] < LARGE_RECALL or b[3] > LARGE_SLOWEST_MS:
            failed.append("1m")
        small = cost(r) if ended else 0.0
        score = small if b is None else sqrt(small * sqrt(b[1] * 1000 * b[2]))  # p50 in microseconds, as cost() has it
        out.append(((bool(failed), not ended, b is None, score, place), v, not failed, ", ".join(failed)))
    return [(v, ok, failed) for _, v, ok, failed in sorted(out)]


def three(ranked):
    """The versions that enter, the lead first."""
    lead = ranked[0][0] if ranked[0][1] else "base"
    return [lead, *[v for v, _, _ in ranked if v != lead]][:VERSIONS_ENTERED]


def doublings(r):
    """The most capacity_doublings that the adapter reported at any point of a run (RaBitQ; 0 for an adapter that has no such count)."""
    stats = [r.get("adapter_stats_load"), r.get("adapter_stats_end"), *(c.get("adapter_stats") for c in r["checkpoints"])]
    return max((s.get("capacity_doublings", 0) for s in stats if s), default=0)


def room_params(params):
    p = json.loads(params)
    return json.dumps({**p, "reserve_factor": 1.75 if p.get("rebuild_dead_frac", 0.1) <= 0.1 else 2}, separators=(",", ":"))


def without_doublings(runs):
    """RaBitQ's runs without the rows that doubled; each of those needs its -room row in the list."""
    names, kept = {n for n, _ in runs}, []
    for n, r in runs:
        d = doublings(r) if r else 0
        print(f"rabitq: {n}: capacity_doublings {d if r else 'unknown (no result)'}" + (": not taken" if d else ""))
        if not d:
            kept.append((n, r))
        elif not n.endswith("-room") and f"{n}-room" not in names:
            sys.exit(f"pick: {n} doubled its capacity: run OUT={n}-room-write first")
    if not kept:
        sys.exit("pick: every RaBitQ row doubled its capacity: none can be taken")
    return kept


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
    elif what == "room":
        r = read(Path(argv[1]))
        if r and doublings(r):
            print(room_params(argv[2]))
    elif what == "settings":
        rows, results, out = settings(argv[1]), Path(argv[2]), []

        def enter(name, library, params, version):
            tail = f"\t{version}" if version else ""
            out.append(f"{name}\t{library}\t{params}{tail}\n")
            if higher := at_200(library, params):
                print(f"{name}: its build effort is below {MIN_EFFORT}, {name}b200 enters round 1 of the 1m write test")
                out.append(f"{name}b200\t{library}\t{higher}{tail}\n")

        for library in dict.fromkeys(lib for _, lib, _, _ in rows):
            mine = {n: (p, v) for n, lib, p, v in rows if lib == library}
            runs = [(n, read(results / f"{n}-write")) for n in mine]
            if library == "rabitq":
                runs = without_doublings(runs)
            if library != "tiervec":
                name, why = pick(runs)
                print(f"{library}: {name} ({why})")
                enter(library, library, *mine[name])
                continue
            versions = [v for _, v in mine.values()]
            params = {v: p for p, v in mine.values()}
            ranked = rank_versions([(mine[n][1], r) for n, r in runs], version_table(argv[4], versions, 2), version_table(argv[5], versions, 5))
            for place, (v, ok, failed) in enumerate(ranked, 1):
                print(f"tiervec version {place}: {v} ({'qualifies' if ok else 'does not qualify: ' + failed})")
            for i, v in enumerate(three(ranked)):
                name = "tiervec" if i == 0 else f"tiervec-{v}"
                print(f"{name}: version {v}" + (", the lead" if i == 0 else ""))
                enter(name, library, params[v], v)
        Path(argv[3]).write_text("".join(out))
    elif what == "between":
        results, out = Path(argv[2]), []
        for line in Path(argv[1]).read_text().splitlines():
            name = line.split("\t")[0]
            if name.endswith("b200"):
                base = name[:-4]
                chosen, why = pick([(n, read(results / f"{n}-1m-write-p-r1")) for n in (base, name)])
                print(f"{base}: {chosen} for the rest of 1m ({why})")
                out.append(f"{base}\t{chosen}\n")
        Path(argv[3]).write_text("".join(out))
    else:
        sys.exit(f"pick.py: unknown step {what}")


if __name__ == "__main__":
    main(sys.argv[1:])
