"""The pick rule of humemai/tiervec#752, the same for every library, and the check of settings.tsv.

    uv run --no-project python -I pick.py check settings.tsv
    uv run --no-project python -I pick.py settings <settings with the tiervec versions> <results> <picked.tsv> <tiervec-aging.tsv> <tiervec-1m.tsv> <versions.tsv> <how many versions enter> [<repeats.tsv> [<aging.tsv>]]
    uv run --no-project python -I pick.py between <picked.tsv> <results> <chosen.tsv>
    uv run --no-project python -I pick.py room <result folder> <params>

The rule: among the settings that meet every limit, the lowest geometric mean of back-to-back search p50 and CPU per 1,000 operations; of equals,
the one listed first. (The rule of the first round took the lowest CPU alone. It gave FAISS a weak graph that needed three times the search time at
1,000,000 rows.) A library none of whose settings meets every limit still enters: among its runs that got to the end without a deleted row or a
failed maintenance, those whose lowest recall is within 0.005 of the highest, by the same geometric mean; without such a run, its first setting.
The kit's pick reads the runs of each name of second.tsv, the second settings pass (<name>-write, made with the final program), and their repeats. A name that ends in
-t1 is a setting run with 1 thread; a picked one is written to threads.txt beside picked.tsv, and its main runs take 1 thread too. The result lines
must have result_version 3. The program also takes repeats (repeats.tsv: setting, core type, folder; <name>-write-<p|e>-r<2..5>), which close settings get (README); a library with repeats is decided between the repeated ones. A pick compares the runs of one core type only, the usual one, and takes for each setting the median of
its valid runs (those that got to the end without a deleted row or a failed maintenance): median back-to-back search p50 and median CPU. A setting
meets every limit when more than half of its runs do, one that did not get to the end counted as not. The two best settings of each library are
printed for each core type that has runs, with a note when they differ between the two; the other core type never changes the pick.
Cleanup in the write test (a library cleaned up when more than half of its write runs report a full cleanup; a library that reports no count,
and tiervec, are not concerned; rivals come from the settings the pick chooses among; a RaBitQ row that doubled in an aging run is out too): the write test is too short for a setting that tolerates more deleted data to clean up at all. Two settings of a library
that are the same but for that figure (TOLERANCE) are not decided by the write test alone when one of them is the winner and one of the two did no
cleanup in its write run: the choice between them is made on the geometric mean of the write test and of an aging run of each on development rows
(<setting>-aging-<p|e>-r<1..3>, aging.tsv: setting, core type, folder; in-stream search p50 and CPU), with the limits applied in both. A winner
that did no cleanup and has no such twin is compared the same way with the best setting of its library that did clean up. Without aging runs of
both, pick refuses and names the labels.
A picked setting whose build effort is below 200 is also written as `<library>b200`, the same setting at 200 (Qdrant without ef_construct: indexing_effort high): it runs round 1 of the 1m write test,
and `between` chooses one of the two for the rest of 1m by the same rule.
RaBitQ: a row whose settings run reports capacity_doublings above 0 (its adapter's reserve was outgrown, and the graph copied under the lock) is never
taken. It runs again as <row>-room with a larger reserve_factor (`room` prints those params, or nothing when the run had none), and that row
stands in its place.
tiervec's candidates are the versions of versions.tsv (columns 4 and 5 of a line of <settings>: version and commit; column 4 of versions.tsv: its
design). Up to <how many> of them enter the main rounds, the same at 100k and at 1m, chosen on development rows from the settings step, the version
tests' aging runs (tiervec-aging.tsv), and the 1,000,000-row write test (tiervec-1m.tsv). A version qualifies when its settings run meets every limit,
it is in the aging runs not more than 0.005 lower in recall and not more than 10% slower in in-stream search p50 than `base`, and at 1m its lowest
recall is at least 0.95 and no update is slower than 1 s. A version of another design than `segments` must also beat the best `segments` version in at
least one main measure of the drop rule, by more than its noise margin (10% for one run at 100k, 5% for the medians at 1m; recall: 0.005). Qualified
versions are ordered by the pick rule over both sizes (the geometric mean of the 100k and the 1m figure of it). The lead, named `tiervec`, is the
first; when none qualifies, `base`. Then the best of each further design, in that order; then second versions, at most two of a design. The others are
named tiervec-<version>. Fewer than <how many> enter when fewer qualify.
"""

import json
import sys
from math import sqrt
from pathlib import Path
from statistics import median

BUILD_EFFORTS = ("ef_construction", "ef_construct", "L_build", "graph.efConstruction")
MIN_EFFORT = 200
RECALL_MARGIN = 0.005
RESULT_VERSION = 3


AGING_RECALL, AGING_SEARCH = 0.005, 1.10
LARGE_RECALL, LARGE_SLOWEST_MS = 0.95, 1000.0  # the driver's own limits that tiervec-1m.tsv can show
VERSIONS_OF_A_DESIGN = 2
BASE_DESIGN = "segments"
# the memory of the rules: the largest sum of anonymous memory and the library's own mapped file pages (anon_kib: only to say what it would change)
MEMORY = "total_kib"
NOISE_ONE_RUN, NOISE_MEDIANS = 1.10, 1.05  # the drop rule's margins
EQUAL_MS, EQUAL_DIFF_MS = 0.1, 0.02


def one_thread_row(name):
    """Whether a row runs with 1 thread: <setting>-t1, or its -room row."""
    return name.removesuffix("-room").endswith("-t1")


def settings(path):
    """[(name, library, params text, version or None)], refusing two settings of a library with the same params (and, for a tiervec version, commit)."""
    out, seen = [], {}
    for line in Path(path).read_text().splitlines():
        if not line or line.startswith("#"):
            continue
        name, library, params, *version = line.split("\t")
        key = (library, json.dumps(json.loads(params), sort_keys=True), tuple(version[1:]), one_thread_row(name))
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
    """runs: (version, settings result or None) in the order of versions.tsv. aging: lowest recall, in-stream search p50 ms. large (1,000,000 rows): lowest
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


def measures(r):
    """The main measures of the drop rule in a settings run, where less is better, as (name, figure, is a time in ms). Recall is apart."""

    def paced(kind):
        return r[kind]["sched_p50_us"] / 1000 if r[kind]["n"] else None

    return [
        ("back-to-back search p50", median(c["idle_p50_us"] for c in r["checkpoints"]) / 1000, True),
        ("add p50", paced("add"), True),
        ("update p50", paced("update"), True),
        ("CPU", r["cpu_s_per_1000_ops"], False),
        ("own memory", max(r["mem"][f"library_peak_{p}"][MEMORY] for p in ("load", "save", "stream", "end")) / 1024, False),
        ("disk", r["size_end"] / 1e6 if r["size_end"] else None, False),  # 0: the index cannot be saved
        ("build time", r["load_s"], False),
    ]


def better_somewhere(run, large, ref_run, ref_large):
    """The first main measure in which a version beats another by more than the noise margin, at 100k (settings runs) or 1m (tiervec-1m.tsv), or None."""
    if min(c["recall"] for c in run["checkpoints"]) > min(c["recall"] for c in ref_run["checkpoints"]) + RECALL_MARGIN + 1e-9:
        return "recall at 100k"
    for (name, a, is_ms), (_, b, _) in zip(measures(run), measures(ref_run)):
        if a is None or b is None or (is_ms and max(a, b) < EQUAL_MS and abs(a - b) < EQUAL_DIFF_MS):
            continue
        if a * NOISE_ONE_RUN < b:
            return f"{name} at 100k"
    if large and ref_large:
        if large[0] > ref_large[0] + RECALL_MARGIN + 1e-9:
            return "recall at 1m"
        for name, i, is_ms in (("back-to-back search p50", 1, True), ("CPU", 2, False), ("own memory", 4, False)):
            a, b = large[i], ref_large[i]
            if not (is_ms and max(a, b) < EQUAL_MS and abs(a - b) < EQUAL_DIFF_MS) and a * NOISE_MEDIANS < b:
                return f"{name} at 1m"
    return None


def by_design(ranked, design, runs, large):
    """The second condition of a design other than `segments`: better than the best `segments` version (the first of the order whose settings run got to
    the end) in a main measure. Without such a version there is nothing to compare with."""
    runs = dict(runs)
    ref = next((v for v, _, _ in ranked if design[v] == BASE_DESIGN and runs[v] and clean(runs[v])), None)
    out = []
    for v, ok, failed in ranked:
        why = ""
        if ok and ref and design[v] != BASE_DESIGN:
            where = better_somewhere(runs[v], large[v], runs[ref], large[ref])
            ok, why = bool(where), f"new design, better than {ref} in {where}" if where else f"new design, better than {ref} in no main measure"
        out.append((v, ok, failed or why))
    return sorted(out, key=lambda x: not x[1])  # qualified versions first, each group in the order it had


def entered(ranked, design, n):
    """The versions that enter, the lead first: the first that qualifies (else base), the best of each further design, then second versions."""
    good = [v for v, ok, _ in ranked if ok]
    if not good:
        return ["base"]
    out = [good[0]]
    for limit in range(1, VERSIONS_OF_A_DESIGN + 1):
        for v in good:
            if len(out) < n and v not in out and sum(design[x] == design[v] for x in out) < limit:
                out.append(v)
    return [out[0], *[v for v in good if v in out[1:]]]


def anonymous_note(ranked, design, runs, large, n):
    """A line when the anonymous memory alone, in the settings runs, would let other versions enter (the 1m table holds one memory figure), else ""."""
    global MEMORY
    now = entered(by_design(ranked, design, runs, large), design, n)
    MEMORY = "anon_kib"
    try:
        other = entered(by_design(ranked, design, runs, large), design, n)
    finally:
        MEMORY = "total_kib"
    if set(now) == set(other):  # only when a version would go in or out, not for another order
        return ""
    return (
        f"Pick of the versions: {', '.join(sorted(set(now) ^ set(other)))} decided in the database test under equal memory (with the anonymous memory "
        f"alone the versions that enter would be {', '.join(other)}, not {', '.join(now)})."
    )


def doublings(r):
    """The most capacity_doublings that the adapter reported at any point of a run (RaBitQ; 0 for an adapter that has no such count)."""
    stats = [r.get("adapter_stats_load"), r.get("adapter_stats_end"), *(c.get("adapter_stats") for c in r["checkpoints"])]
    return max((s.get("capacity_doublings", 0) for s in stats if s), default=0)


def room_params(params):
    p = json.loads(params)
    dead = p.get("rebuild_dead_frac", 0.1)
    reserve = 1.75 if dead <= 0.1 else 2 if dead <= 0.2 else 2.75
    if "reserve_factor" in p:  # a row that already reserves as much and still doubled gets more
        reserve = max(reserve, p["reserve_factor"] + 0.5)
    return json.dumps({**p, "reserve_factor": reserve}, separators=(",", ":"))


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


def merged(runs):
    """The runs of one setting on one core type as one: the median of every figure the rules read, over the runs that got to the end (and, for those,
    over the runs whose cleanup finished, when there is one). Meets every limit: more than half of all its runs do."""
    ended = [r for r in runs if r and clean(r)]
    if len(runs) == 1 or not ended:
        return (ended or runs or [None])[0]
    used = [r for r in ended if not unfinished(r)] or ended

    def mid(get):
        values = [x for x in map(get, used) if x is not None]
        return median(values) if values else None

    out = json.loads(json.dumps(used[0]))
    out["meets_limits"] = 2 * sum(bool(r["meets_limits"]) for r in ended) > len(runs)
    out["cpu_s_per_1000_ops"] = mid(lambda r: r["cpu_s_per_1000_ops"])
    idle = mid(lambda r: median(c["idle_p50_us"] for c in r["checkpoints"]))
    for i, c in enumerate(out["checkpoints"]):
        c["idle_p50_us"] = idle
        c["recall"] = mid(lambda r: r["checkpoints"][i]["recall"])
    for kind in ("add", "update"):
        if out[kind]["n"]:
            out[kind]["sched_p50_us"] = mid(lambda r: r[kind]["sched_p50_us"])
    for phase in ("load", "save", "stream", "end"):
        for key in ("total_kib", "anon_kib"):
            out["mem"][f"library_peak_{phase}"][key] = mid(lambda r: r["mem"][f"library_peak_{phase}"][key])
    out["size_end"] = mid(lambda r: r["size_end"])
    out["load_s"] = mid(lambda r: r["load_s"])
    return out


def best_two(by_name):
    """The two best settings of a library on one core type, by the pick rule's order: those that meet every limit first, finished cleanup first, cost."""
    ended = [(n, r) for n, r in by_name if r and clean(r)]
    order = sorted(ended, key=lambda x: (not x[1]["meets_limits"], unfinished(x[1]), cost(x[1])))
    return order[:2]


def repeated(runs_of):
    """The settings of a library that the write runs decide between: those with repeats, when it has any. The others were more than 15% behind after one run
    each (README, Close settings), and one run under another load is not comparable with a median of three."""
    return [n for n, runs in runs_of.items() if len(runs) > 1] or list(runs_of)


def core_table(library, names, found, usual, aged):
    """Prints the best two of a library on each core type, and says when their order differs over the settings that have runs on both.
    found: (setting, core) -> its runs."""
    cores = sorted({c for n, c in found if n in names}, key=lambda c: c != usual)
    for core in cores:
        two = best_two([(n, merged(found[n, core])) for n in repeated({n: found[n, core] for n in names if (n, core) in found})])
        word = {"p": "performance", "e": "efficiency"}[core] + " cores" + (" (the pick's)" if core == usual else "")
        said = []
        for n, r in two:
            # as the pick: the usual core type's write runs and the aging runs
            out_of_the_pick = any(r2 and doublings(r2) for r2 in [*found.get((n, usual), []), *aged.get(n, [])])
            marks = ("" if r["meets_limits"] else " (not every limit)") + (" (capacity doubled: not taken)" if out_of_the_pick else "")
            said.append(f"{n} {cost(r):.3f}{marks} (runs {len(found[n, core])})")
        print(f"{library}: best on {word}: " + ", ".join(said))
    common = [n for n in names if all((n, c) in found and (r := merged(found[n, c])) and clean(r) for c in cores)]
    if len(cores) == 2 and len(common) >= 2:
        first, second = ([n for n, _ in best_two([(n, merged(found[n, c])) for n in common])] for c in cores)
        if first != second:
            print(f"{library}: THE ORDER DIFFERS between the core types, over the {len(common)} settings run on both: {first} and {second}")


# how much deleted data a setting lets gather before it cleans up; reserve_factor goes with it
TOLERANCE = ("rebuild_dead_frac", "remove_batch", "deadFraction", "graph.deadFraction")


def tolerance(params):
    p = json.loads(params)
    return tuple(p.get(k) for k in TOLERANCE)


def but_for_tolerance(params):
    return json.dumps({k: v for k, v in json.loads(params).items() if k not in (*TOLERANCE, "reserve_factor")}, sort_keys=True)


def aging_cost(runs):
    """(meets every limit, cleanup unfinished, cost) of a setting's aging runs: the geometric mean of the median in-stream search p50 (us, the median
    of the last six tenths) and the median CPU."""
    ended = [r for r in runs if r and clean(r)]
    if not ended:
        return False, False, None
    used = [r for r in ended if not unfinished(r)] or ended
    p50 = median(median(t["sched_p50_us"] for t in r["search_by_tenth"][4:]) for r in used)
    cpu = median(r["cpu_s_per_1000_ops"] for r in used)
    return 2 * sum(bool(r["meets_limits"]) for r in ended) > len(runs), unfinished(used[0]), sqrt(p50 * cpu)


def with_aging(library, won, why, settings_of, writes, write_runs, aged, usual):
    """The winner of a library after the rule on cleanup in the write test (module text). settings_of: name -> params; writes: name -> its write
    runs' merged result; write_runs: name -> those runs; aged: name -> its aging results; usual: the library's core type."""

    def cleaned(n):
        """Whether more than half of a setting's write runs cleaned up; None for a library that reports no cleanups."""
        counts = [r["maintain"].get("full_cleanups") for r in write_runs[n] if r and clean(r)]
        counts = [c for c in counts if c is not None]
        return 2 * sum(c > 0 for c in counts) > len(counts) if counts else None

    ended = [n for n in settings_of if writes[n] and clean(writes[n])]
    if won not in ended:
        return won, why
    # the settings that pick() chooses among: those that meet every limit, or without one those near the highest recall
    lowest = {n: min(c["recall"] for c in writes[n]["checkpoints"]) for n in ended}
    good_ones = [n for n in ended if writes[n]["meets_limits"]] or [n for n in ended if lowest[n] >= max(lowest.values()) - RECALL_MARGIN]
    mine = settings_of[won]
    twins = [n for n in good_ones if n != won and but_for_tolerance(settings_of[n]) == but_for_tolerance(mine) and tolerance(settings_of[n]) != tolerance(mine)]
    rivals = [n for n in twins if cleaned(won) is False or cleaned(n) is False]
    if not twins and cleaned(won) is False:
        # the best that cleaned up: among those the pick chooses among, else among all that got to the end
        others = [(n, writes[n]) for n in good_ones if cleaned(n)] or [(n, writes[n]) for n in ended if cleaned(n)]
        if not others:
            print(f"{library}: {won} did no cleanup in its write run, and no setting beside it did: nothing to compare with")
            return won, why
        rivals = [pick(others)[0]]
    if not rivals:
        return won, why
    both = [won, *rivals]
    missing = [f"{n}-aging-{usual}-r1" for n in both if not aged.get(n)]
    if missing:
        sys.exit(f"pick: {library}: {' and '.join(both)}: the write test alone does not decide, since not all cleaned up in it: run OUT=truth-dev-aging, then OUT={', OUT='.join(missing)}")
    scored = []
    for place, n in enumerate(both):
        meets, lower_bound, cost_aging = aging_cost(aged[n])
        total = sqrt(cost(writes[n]) * cost_aging) if cost_aging else float("inf")
        good = writes[n]["meets_limits"] and meets
        # a run that did not get to the end never wins, then the limits in both, then a finished cleanup
        scored.append(((cost_aging is None, not good, unfinished(writes[n]) or lower_bound, total, place), n))
        said = {True: "yes", False: "no", None: "not reported"}[cleaned(n)]
        print(f"{library}: {n}: cleanup in its write run: {said}; write {cost(writes[n]):.3f}, aging {cost_aging or float('nan'):.3f}, both {total:.3f}" + ("" if good else " (not every limit in both)"))
    (_, bad, _, total, _), name = min(scored)
    return name, f"write and aging test, between {' and '.join(both)}: geometric mean {total:.3f}" + (", NONE MEETS EVERY LIMIT IN BOTH" if bad else "")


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


def count_idle_polls_alike(r):
    """The CPU figure of a result line, counted the same way for every library. The driver asks the adapter for maintenance about 1,000 times a second.
    Of the CPU of the calls that find no work, the part inside the adapter is the library's and stays in; the part of the driver's own loop goes out.
    The driver's figure took both out for five libraries and left both in for Qdrant. Both parts are in the result line. When a call was still running
    as the wait after the stream ended, the driver's poll figure holds the CPU of that call too, which is real work: the figure then stays as it is."""
    cpu, maintain = r["cpu"], r.get("maintain") or {}
    inside = maintain.get("idle_poll_cpu_s")
    if inside is None or not r["ops_done"] or (maintain.get("drain") or {}).get("wait_before_ended") is False:
        return r
    polls = cpu.get("idle_polls_s") or 0.0
    taken = polls if cpu.get("idle_polls_taken_out") else 0.0
    r["cpu_s_per_1000_ops"] += (taken - max(0.0, polls - inside)) * 1000 / r["ops_done"]
    return r


def read(folder):
    if not (folder / "RAN").is_file():
        sys.exit(f"pick: {folder.name} has no counted run")
    path = folder / "result.jsonl"
    lines = [x for x in path.read_text().split("\n") if x.strip()] if path.is_file() else []
    if not lines or (folder / "RAN").read_text().strip() != "result":
        return None
    r = count_idle_polls_alike(json.loads(lines[-1]))
    if r.get("result_version") != RESULT_VERSION:
        sys.exit(f"pick: {folder.name}: result_version {r.get('result_version')}, the kit reads {RESULT_VERSION} only: build the pinned driver and run it again")
    return r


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

        one_thread = []  # the picked names that run with 1 thread

        def enter(name, library, params, version, setting):
            single = one_thread_row(setting)
            one_thread.extend([name] if single else [])
            tail = f"\t{version}" if version else ""
            out.append(f"{name}\t{library}\t{params}{tail}\n")
            if higher := at_200(library, params):
                print(f"{name}: its build effort is below {MIN_EFFORT}, {name}b200 enters round 1 of the 1m write test")
                out.append(f"{name}b200\t{library}\t{higher}{tail}\n")
                one_thread.extend([f"{name}b200"] if single else [])

        repeats = [x.split("\t") for x in Path(argv[8]).read_text().splitlines() if x] if len(argv) > 8 else []
        ages = [x.split("\t") for x in Path(argv[9]).read_text().splitlines() if x] if len(argv) > 9 else []
        for library in dict.fromkeys(lib for _, lib, _, _ in rows):
            mine = {n: (p, v) for n, lib, p, v in rows if lib == library}
            found, usual = {}, None
            for n in mine:
                first = read(results / f"{n}-write")
                said = (results / f"{n}-write" / "LINE").read_text().split()
                usual = said[said.index("core") + 1] if "core" in said else "p"
                found[n, usual] = [first]
            for n, core, folder in repeats:
                if n in mine:
                    found.setdefault((n, core), []).append(read(results / folder))
            aged = {}
            for n, core, folder in ages:
                if n in mine and core == usual:
                    aged.setdefault(n, []).append(read(results / folder))
            core_table(library, list(mine), found, usual, aged)
            runs = [(n, merged(found[n, usual])) for n in mine]
            if library == "rabitq":
                # a doubling in any run of a row on the pick's core type, the aging runs included, rules the row out
                worst = [(n, max((r for r in [*found[n, usual], *aged.get(n, [])] if r), key=doublings, default=None)) for n in mine]
                kept = {n for n, _ in without_doublings(worst)}
                runs = [(n, r) for n, r in runs if n in kept]
            if library != "tiervec":
                first = {n: found[n, usual] for n, _ in runs}
                close = repeated(first)
                name, why = pick([(n, r) for n, r in runs if n in close])
                name, why = with_aging(library, name, why, {n: mine[n][0] for n, _ in runs}, dict(runs), first, aged, usual)
                print(f"{library}: {name} ({why})")
                enter(library, library, *mine[name], name)
                continue
            versions = [v for _, v in mine.values()]
            if "base" not in versions:
                sys.exit("pick: the second pass must hold tiervec's version base")
            params = {v: p for p, v in mine.values()}
            by_version = [(mine[n][1], r) for n, r in runs]
            design = {x.split("\t")[0]: x.split("\t")[3] for x in Path(argv[6]).read_text().splitlines() if x and not x.startswith("#")}
            large = version_table(argv[5], versions, 5)
            first_order = rank_versions(by_version, version_table(argv[4], versions, 2), large)
            ranked = by_design(first_order, design, by_version, large)
            note = anonymous_note(first_order, design, by_version, large, int(argv[7]))
            Path(argv[3]).with_name("anon.txt").write_text(f"{note}\n" if note else "")
            if note:
                print(note)
            for place, (v, ok, why) in enumerate(ranked, 1):
                print(f"tiervec version {place}: {v}, design {design[v]} ({'qualifies' if ok else 'does not qualify'}{': ' + why if why else ''})")
            for i, v in enumerate(entered(ranked, design, int(argv[7]))):
                name = "tiervec" if i == 0 else f"tiervec-{v}"
                print(f"{name}: version {v}, design {design[v]}" + (", the lead" if i == 0 else ""))
                enter(name, library, params[v], v, next(n for n, (_, x) in mine.items() if x == v))
        Path(argv[3]).write_text("".join(out))
        Path(argv[3]).with_name("threads.txt").write_text("".join(f"{n}\n" for n in one_thread))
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
