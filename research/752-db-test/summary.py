#!/usr/bin/env python3
"""Table of `dbtest run` result lines. Refuses to mix harness versions or groups (size, stream, settings)."""

import json
import pathlib
import statistics
import sys

GROUP = ("version", "n", "ops", "seed", "mix", "rate", "sync", "metric", "save_every", "sqlite", "data")


# the recall limit of a run; with reused vectors it is lowered by what the harder end of the data costs every engine (README, "Limits")
RECALL_LIMIT = 0.95
# not engines of the comparison: the baseline has no search, and vec1 compares every vector (it loses nothing to a harder set)
NOT_COMPARED = ("none", "vec1")


def data_share(runs):
    """What the data itself costs an engine: the median over its runs of load recall minus the recall of a rebuild on the end rows, at
    least 0; None when no run of it rebuilt."""
    shares = [max(0.0, r["checkpoints"][0]["recall"] - r["rebuild_under_load"]["recall_after"]) for r in runs if r.get("rebuild_under_load")]
    return statistics.median(shares) if shares else None


def recall_limit(rows):
    """One limit for all engines: 0.95 minus the smallest data share among those that have one; 0.95 when none has."""
    by_engine = {}
    for r in rows:
        if r["mode"] not in NOT_COMPARED:
            by_engine.setdefault(r["engine"], []).append(r)
    shares = [s for s in map(data_share, by_engine.values()) if s is not None]
    return RECALL_LIMIT if not shares else round(RECALL_LIMIT - min(shares), 6)  # a recall at the limit passes, whatever the floats do


def meets(r, limit):
    """The limits of a run (bakeoff-stream `meets_limits`), with `limit` for the recall of the checkpoints after the first reused vector came
    back; 0.95 holds at the load and at every checkpoint before that."""
    s = r["stream"]
    slowest = max(s[k].get("sched_max_us", 0) for k in ("search", "add", "update", "delete"))
    recall = all(c["recall"] >= (limit if c.get("reused") else RECALL_LIMIT) for c in r["checkpoints"])
    return not s["aborted"] and recall and s["search"].get("sched_p99_us", 0) <= 100_000 and slowest <= 1_000_000


def recall_rows(r, limit):
    """The recall of a run with reused vectors: at the load, after the stream, after a rebuild on the same rows, and both verdicts."""
    none = r["mode"] == "none"
    rebuilt = (r.get("rebuild_under_load") or {}).get("recall_after")
    aged = r["checkpoints"][-1]["recall"]
    return {
        "load recall": "n/a" if none else f"{r['checkpoints'][0]['recall']:.4f}",
        "recall after the rebuild": "n/a" if none or rebuilt is None else f"{rebuilt:.4f}",
        "aged minus rebuilt": "n/a" if none or rebuilt is None else f"{aged - rebuilt:.4f}",
        "recall limit, adjusted": f"{limit:.4f}",
        "meets limits, adjusted recall limit": "n/a" if none else ("yes" if meets(r, limit) else "NO"),
    }


def rss(rest):
    return rest["rss_mb"]


def row(r, base):
    s, ph, b = r["stream"], r["stream"]["phase"], r["build"]["phase"]
    rb = (r.get("rebuild_under_load") or {}).get("phase") or {}
    reopen = (r.get("open_after_close") or {}).get("phase") or {}
    own = r["driver"]["rss_mb"]  # the benchmark's own memory before the engine opens
    out = {
        "rest MB": rss(r["rest"]) - own,
        "build peak MB": b["rss_peak_mb"] - own,
        "writes peak MB": ph["rss_peak_mb"] - own,
        "writes peak: SQLite MB": ph["sqlite_peak_mb"],
        "writes peak: engine and the rest MB": ph["rss_peak_mb"] - own - ph["sqlite_peak_mb"],
        "rest: SQLite MB": r["rest"]["sqlite_mb"],
        "rest: engine and the rest MB": rss(r["rest"]) - own - r["rest"]["sqlite_mb"],
        "live folder peak MB": ph["live_peak_bytes"] / 1e6,
        "rebuild peak MB": rb["rss_peak_mb"] - own if rb else "n/a",
        "reopen peak MB, whole process": reopen.get("rss_peak_mb"),
        "cgroup peak MB": ph["cgroup_peak_mb"],
        "CPU user+sys s": ph["cpu_user_s"] + ph["cpu_system_s"] - ph["cpu_checks_s"] - ph["cpu_sampler_s"],
        "disk MB": r["size"]["disk_total_bytes"] / 1e6,
        "written MB": ph["write_bytes"] / 1e6,
    }
    if base is not None:
        for k, v in base.items():
            if out.get(k) is not None and v is not None:
                out[k] = f"{out[k]:.0f} (+{out[k] - v:.0f})"
    for k, name in (("add", "add"), ("update", "upd"), ("delete", "del"), ("search", "search")):
        x = s[k]
        out[f"{name} p50/p99/max ms"] = "/".join(f"{x[f'sched_{q}_us'] / 1000:.1f}" for q in ("p50", "p99", "max"))
    none = r["mode"] == "none"
    # what an add waited before its work: from the time it was due to its end, less the work (the p50 of each). Waking up, and also any backlog of
    # earlier operations
    add = s["add"]
    out["add start delay us"] = add["sched_p50_us"] - add["work_p50_us"] if "work_p50_us" in add else "n/a"
    out["search beside a writer"] = r.get("search_beside_writer", "n/a")
    out["update in place"] = r.get("update_in_place", "n/a")
    out["recall min"] = "n/a" if none else f"{r['recall_min']:.3f}"
    vis = r.get("visibility") or {}
    out["visibility misses"] = "n/a" if none else sum(sum(v.values()) for k, v in vis.items() if isinstance(v, dict))
    checks = r.get("checks") or {}
    opens = [o for o in [r.get("open_after_close"), *(r.get("kill") or [])] if o]
    lost = sum(o["committed_rows_wrong"] + o["rows_not_committed"] if "rows_not_committed" in o else o["committed_rows_wrong"] for o in opens)
    out["stopped early"] = f"YES at {s['ops_done']}" if s["aborted"] else "no"
    out["meets limits"] = "n/a" if none else ("yes" if r["meets_limits"] else "NO")
    out["rollback, mixed txn"] = "n/a" if none else ("ok" if checks and all(checks.values()) else "FAILED")
    out["opens: rows wrong or deleted returned"] = "n/a" if none else lost + sum(o["deleted_returned"] for o in opens)
    # what an index that can list its ids holds against the table (qdrant-own); n/a for one that cannot
    checked = [o["index_check"] for o in opens if o.get("index_check")]
    wrong = ("ids_missing", "ids_extra", "ids_repeated", "result_ids_repeated", "vectors_stale")
    out["opens: index errors"] = sum(c[k] for c in checked for k in wrong) if checked else "n/a"
    out["opens: rows not found by their own vector"] = "n/a" if none else f"{sum(o['self_not_found'] for o in opens)} of {sum(o['self_asked'] for o in opens)}"
    out["opens: lowest recall"] = "n/a" if none or not opens else f"{min(o['recall'] for o in opens):.3f}"
    out["stream: deleted returned, new rows not found"] = "n/a" if none else f"{s['deleted_returned']}, {s['probe_not_found']} of {s['probes']}"
    return {k: (f"{v:.0f}" if isinstance(v, float) else v) for k, v in out.items()}


def merge(runs):
    """One column for the runs of one engine: the value they share, else the median of their leading numbers with the spread."""
    out = {}
    for k in runs[0]:
        v = [str(r[k]) for r in runs]
        # a failure in any run shows as such: the worst count, not the median
        if k in ("recall min", "opens: lowest recall") and v[0] != "n/a":
            out[k] = min(v, key=float)
            continue
        if k in ("visibility misses", "opens: rows wrong or deleted returned", "opens: index errors") and v[0] != "n/a":
            out[k] = str(max(int(x) for x in v))
            continue
        if all(" of " in x for x in v):  # counts: the sums, also when every run says the same
            out[k] = f"{sum(int(x.split(' of ')[0].split()[-1]) for x in v)} of {sum(int(x.split()[-1]) for x in v)}" if "," not in v[0] else "; ".join(dict.fromkeys(v))
            continue
        if len(set(v)) == 1:
            out[k] = v[0]
            continue
        try:
            n = sorted(float(x.split()[0].split("/")[0]) for x in v)
        except ValueError:
            out[k] = "; ".join(v)
            continue
        out[k] = f"{n[len(n) // 2]:g} ({n[0]:g} to {n[-1]:g})"
        if all("(+" in x for x in v):  # what the index adds: its own median
            added = sorted(float(x.split("(+")[1].rstrip(")")) for x in v)
            out[k] += f" +{added[len(added) // 2]:g}"
        if "/" in v[0]:  # p50/p99/max: each part on its own
            parts = [sorted(float(x.split("/")[i]) for x in v) for i in range(len(v[0].split("/")))]
            out[k] = "/".join(f"{p[len(p) // 2]:g}" for p in parts)
    return out


def not_counted(r):
    """Why a result line may not be counted, beyond heat: an operation that a read from disk made late, or a pair without its partner."""
    why = []
    for part in ("first_build_under_writes", "stream", "rebuild_under_load"):
        late = ((r.get(part) or {}).get("reads") or {}).get("made_late", 0)
        if late:
            why.append(f"{late} operations of {part} started late because of a read from disk")
    # not asked of a run that gave up itself (it has failed the limits as it is), nor of the baseline without an index (it is paired with
    # vec1, whose exact search gives up at large sizes, and its figures are of memory and bytes)
    if "pair" in r and r.get("mode") != "none" and not (r.get("stream") or {}).get("aborted"):
        pair = r["pair"]
        if not pair["partner_whole_stream"]:
            why.append(f"its partner {pair['partner']} did not run beside its whole stream")
        # the two streams are the same length, so a partner that finishes early leaves only a short end
        # (not asked of vec1 beside the baseline, whose searches and checkpoints cost nothing)
        elif not pair["partner"].startswith("none-") and pair["alone_s"] > max(60.0, 0.05 * pair["stream_wall_s"]):
            why.append(f"its partner {pair['partner']} ended {pair['alone_s']:.0f} s before its stream of {pair['stream_wall_s']:.0f} s")
    return why


def waited(result, samples):
    """The seconds that a run of a pair only waited for its partner, and the milliseconds of heat throttling inside those waits (from the
    samples taken inside them alone, so never more than there was): neither is part of the run's measured time."""
    ticks = [tuple(map(int, x.split())) for x in open(samples) if len(x.split()) == 2]
    seconds, ms = 0.0, 0
    for line in open(result):
        for a, b in (json.loads(line).get("pair") or {}).get("waits", []) if line.strip() else []:
            seconds += b - a
            inside = [v for t, v in ticks if a <= t and t + 1 <= b]
            ms += inside[-1] - inside[0] if inside else 0
    return seconds, ms


def disk_reads(line):
    """(bytes that the stream had the disk read, the pool's rows aside, or None if the line has none; major faults by operation type)"""
    s = line.get("stream") or {}
    read = None if "read_bytes" not in s else max(s["read_bytes"] - s.get("pool_read_bytes", 0), 0)
    return read, s.get("majflt") or {}


def far_above(mine, others):
    """A run that read much more from the disk than the other runs of its engine: more than twice their median, and 1 GB more."""
    others = [x for x in others if x is not None]
    if mine is None or not others:
        return False
    middle = statistics.median(others)
    return mine > 2 * middle and mine > middle + 1e9


def wave(path):
    """Which kit folder of one table a result is of: the file WAVE beside it, else the first."""
    f = pathlib.Path(path).parent / "WAVE"
    return f.read_text().strip() if f.exists() else "1"


def lines_of(paths):
    """The result lines. With runs of more than one wave the engine's name carries the wave: a column of its own for each."""
    several = len({wave(p) for p in paths}) > 1
    rows, settings = [], {}
    for p in paths:
        for x in open(p):
            if x.strip():
                r = json.loads(x)
                # an engine of both waves must be the same one (its adapter is built in each folder, so the file's hash may differ)
                mine = [r.get(k) for k in ("params", "threads", "tiervec")]
                if settings.setdefault(r["engine"], mine) != mine:
                    sys.exit(f"refused: the runs of {r['engine']} differ in params, threads, or tiervec commit")
                if several:
                    r["engine"] = f"{r['engine']}, wave {wave(p)}"
                rows.append(r)
    return rows


def counted(paths):
    """The counted runs of a kit (a file result.jsonl): all on one host, under one set of limits, and none throttled by heat for more than 1%
    of its time. Called before anything is printed; the lines of its table."""
    runs = [pathlib.Path(p) for p in paths if pathlib.Path(p).name == "result.jsonl"]
    if not runs:
        return []
    hosts = {(p.parent / "HOST").read_text().strip() for p in runs}
    if len(hosts) != 1:
        sys.exit(f"refused: the counted runs are of several hosts: {sorted(hosts)}")
    limits = {(p.parent / "limits.txt").read_text().strip() for p in runs}
    if len(limits) != 1:
        sys.exit(f"refused: the counted runs had different CPU or memory limits: {sorted(limits)}")
    lines = [f"limits of every run: {limits.pop()}", "", "| counted run | measured s | load at start, end | package throttled by heat, s | not counted for heat | failed attempts | partner (seconds alone) | read from disk in the stream, GB | major faults: search, add, update, delete |", "|---|---|---|---|---|---|---|---|---|"]
    of = {p: json.loads(p.read_text()) for p in runs}
    for p in runs:
        figures = dict(f.split("=") for f in (p.parent / "throttle.txt").read_text().split())
        ms, s = int(figures["package_throttle_ms"]), float(figures["measured_s"])
        if ms / 1000 > 0.01 * s:
            sys.exit(f"refused: {p} was throttled for more than 1% of its time")
        throttled, failed = len(list(p.parent.glob("result.throttled-*.jsonl"))), len(list(p.parent.glob("FAILED-*")))
        line = of[p]
        if why := not_counted(line):
            sys.exit(f"refused: {p}: {'; '.join(why)}")
        pair = line.get("pair")
        partner = f"{pair['partner']} ({pair['alone_s']:.0f})" if pair else "none"
        read, faults = disk_reads(line)
        others = [disk_reads(x)[0] for q, x in of.items() if q != p and x.get("engine") == line.get("engine")]
        # a mark only: nothing is dropped for it
        mark = " (FAR ABOVE the other runs)" if far_above(read, others) else ""
        of_wave = f" (wave {wave(p)})" if len({wave(q) for q in runs}) > 1 else ""
        lines.append(f"| {p.parent.name}{of_wave} | {s:.0f} | {figures['load_start']}, {figures['load_end']} | {ms / 1000:.3f} | {throttled} | {failed} | {partner} | {'n/a' if read is None else f'{read / 1e9:.2f}'}{mark} | {', '.join(str(faults.get(k, 'n/a')) for k in ('search', 'add', 'update', 'delete'))} |")
    return lines


def main(paths):
    heat = counted(paths)
    rows = lines_of(paths)
    groups = {tuple(json.dumps(r.get(k)) for k in GROUP) for r in rows}
    if len(groups) != 1:
        sys.exit("refused: lines of different versions or groups: " + "; ".join(str(dict(zip(GROUP, g))) for g in groups))
    print(dict(zip(GROUP, next(iter(groups)))))
    # one adapter build and one set of params for all runs of an engine
    for e in {r["engine"] for r in rows}:
        if len({(r["params"], r.get("adapter_hash"), r["threads"], json.dumps(r.get("tiervec"))) for r in rows if r["engine"] == e}) != 1:
            sys.exit(f"refused: the runs of {e} differ in params, adapter build, or tiervec commit")
    for e, commit, params in sorted({(r["engine"], r["tiervec"]["commit"], r["params"]) for r in rows if r["engine"].startswith("tiervec") and "tiervec" in r}):
        print(f"{e}: tiervec {commit}, {params}")
    # what an index adds is counted against the median of all baseline runs
    baselines = [r for r in rows if r["mode"] == "none"]
    base = None
    if baselines:

        def figures(r):
            own, ph = r["driver"]["rss_mb"], r["stream"]["phase"]
            return {
                "rest MB": rss(r["rest"]) - own,
                "build peak MB": r["build"]["phase"]["rss_peak_mb"] - own,
                "writes peak MB": ph["rss_peak_mb"] - own,
                "CPU user+sys s": ph["cpu_user_s"] + ph["cpu_system_s"] - ph["cpu_checks_s"] - ph["cpu_sampler_s"],
                "disk MB": r["size"]["disk_total_bytes"] / 1e6,
                "written MB": ph["write_bytes"] / 1e6,
            }

        each = [figures(r) for r in baselines]
        base = {k: sorted(f[k] for f in each)[len(each) // 2] for k in each[0]}
    # a stream with reused vectors (the 10M size) has both verdicts
    limit = recall_limit(rows) if (rows[0].get("data") or {}).get("reuse_after") else None
    runs = {}
    for r in rows:
        out = row(r, None if r["mode"] == "none" else base)
        if limit is not None:
            out.update(recall_rows(r, limit))
        runs.setdefault(r["engine"], []).append(out)
    table = [merge(v) for v in runs.values()]
    print("\n| measure | " + " | ".join(f"{e} (n={len(v)})" for e, v in runs.items()) + " |")
    print("|---" * (len(runs) + 1) + "|")
    for k in table[0]:
        print(f"| {k} | " + " | ".join(str(t[k]) for t in table) + " |")
    print("\n" + "\n".join(heat)) if heat else None


if __name__ == "__main__":
    if sys.argv[1:2] == ["waited"]:  # <result> <throttle.tsv>: the seconds that a run of a pair only waited, and the heat throttling in them
        seconds, ms = waited(sys.argv[2], sys.argv[3])
        print(f"{seconds:.1f} {ms}")
        sys.exit()
    if sys.argv[1:2] == ["why"]:  # the kit asks before it counts a run
        reasons = [w for x in open(sys.argv[2]) if x.strip() for w in not_counted(json.loads(x))]
        print("; ".join(reasons))
        sys.exit(5 if reasons else 0)
    main(sys.argv[1:])
