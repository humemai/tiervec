"""The tables of one or more result folders of this kit:
    uv run --no-project python -I summarize.py [--smoke] DIR [DIR ...]

A time is in milliseconds; a cell `a / b` is the median and the 90th percentile over the processes. With --smoke the program also checks
that every expected row is there with numbers, and exits 1 when one is not."""
import json
import math
import pathlib
import statistics
import sys

ARMS = ["dkm", "tv-segments", "tv-onegraph-t5000", "vec1"]
NAMES = {"dkm": "DiskANN3 (recheck)", "tv-segments": "tiervec segments (codes only)",
         "tv-onegraph-t5000": "tiervec one graph (codes only)", "vec1": "vec1 flat"}


def pct(values, p):
    v = sorted(values)
    return v[max(0, math.ceil(len(v) * p) - 1)]


def num(x, d=1):
    return "none" if x is None else f"{x:.{d}f}"


def two(values, d=1):
    return f"{num(statistics.median(values), d)} / {num(pct(values, 0.9), d)}" if values else "none"


def table(head, rows):
    print("| " + " | ".join(head) + " |")
    print("|" + "---|" * len(head))
    for r in rows:
        print("| " + " | ".join(str(c) for c in r) + " |")
    print()


def read(dirs, name):
    out = []
    for d in dirs:
        f = d / f"{name}.jsonl"
        if f.exists():
            out += [json.loads(x) for x in f.read_text().splitlines()]
    return out


def state_key(s):
    if s in ("fresh", "pct"):
        return (0, ["fresh", "pct"].index(s))
    return (1, int(s.split("-")[1]))


def state_name(s):
    return {"fresh": "fresh", "pct": "1% changed"}.get(s) or f"{int(s.split('-')[1]):,} new rows"


def by_key(rows, *keys):
    out = {}
    for r in rows:
        out.setdefault(tuple(r[k] for k in keys), []).append(r)
    return out


args = sys.argv[1:]
smoke = bool(args) and args[0] == "--smoke"
if smoke:
    args = args[1:]
dirs = [pathlib.Path(a) for a in args]
problems = []

load = read(dirs, "load")
print("## Load and effort\n")
table(["rows", "arm", "effort", "recall@10", "load s", "build s", "peak MiB of the load", "files MB"],
      [[f"{r['n']:,}", NAMES[r["arm"]], r["effort"] or "none", num(r["recall"], 3), num(r["load_s"]), num(r["build_s"]),
        r["peak_mib"], r["disk_mb"]] for r in load])

checks = read(dirs, "check")
print("## Answers against exact search (100 queries, up to 200 changed and 200 deleted rows probed)\n")
table(["rows", "state", "arm", "recall@10", "changed rows probed", "of those not found", "deleted rows returned"],
      [[f"{r['n']:,}", state_name(r["state"]), NAMES[r["arm"]], num(r["recall"], 3), r["new_probed"], r["new_missing"],
        r["deleted_returned"]] for r in sorted(checks, key=lambda r: (r["n"], state_key(r["state"]), ARMS.index(r["arm"])))])

every = read(dirs, "probe")
probes = [p for p in every if p["t"] == "probe"]
own = [p for p in every if p["t"] == "own"]
for q, title in (("1", "## Question 1: open to first result, a new process per row\n"),
                 ("3", "## Question 3: write 4 rows, search once, leave; nobody merges\n")):
    print(title)
    print("ms as median / p90. `open to first result` is inside the process (database, index, writes, first search); `process` is from "
          "start to end, as the parent sees it. `cold`: the files of the database out of the page cache.\n")
    rows = []
    groups = by_key([p for p in probes if p["q"] == q], "n", "state", "arm", "cache")
    for (n, state, arm, cache), v in sorted(groups.items(), key=lambda g: (g[0][0], state_key(g[0][1]), ARMS.index(g[0][2]), g[0][3])):
        col = lambda k: [p[k] for p in v]  # noqa: E731
        row = [f"{n:,}", state_name(state), NAMES[arm], cache, len(v), two(col("total_ms")), two(col("db_ms")), two(col("open_ms"))]
        if q == "3":
            row.append(two(col("write_ms")))
        row += [two(col("first_ms")), two(col("second_ms")), two(col("wall_ms")), num(statistics.median(col("peak_mib")), 0)]
        if q == "1":
            row.append(max(p.get("resident_pages", 0) for p in v) if cache == "cold" else "")
            row.append(num(statistics.median(col("read_bytes")) / 1e6, 0))
        else:
            row += [f"{sum(col('snapshot_written'))}, {'yes' if any(col('new_snapshot_since_start')) else 'no'}" if arm == "dkm"
                    else "none"]
        rows.append(row)
        if cache == "cold" and any(p.get("resident_pages", 0) for p in v):
            problems.append(f"{arm} {state}: pages stayed cached before a cold process")
    head = ["rows", "state", "arm", "cache", "processes", "open to first result", "open database", "open index"]
    if q == "3":
        head.append("4 writes")
    head += ["first search", "second search", "process", "peak MiB"]
    head += ["most pages cached before", "MB read"] if q == "1" else ["snapshots: written by these processes, any since the start"]
    table(head, rows)

print("The rows that those processes wrote, checked afterwards by one more process:\n")
table(["rows", "state", "arm", "written rows probed", "not found", "deleted rows returned"],
      [[f"{r['n']:,}", state_name(r["state"]), NAMES[r["arm"]], r["probed"], r["missing"], r["deleted_returned"]]
       for r in sorted(own, key=lambda r: (r["n"], state_key(r["state"]), ARMS.index(r["arm"])))])

close = [p for p in probes if p["q"] == "close"]
if close:
    print("## DiskANN3: a process that waits at its close (drop), and the process after it\n")
    rows = []
    for (n, state), v in sorted(by_key(close, "n", "state").items(), key=lambda g: (g[0][0], state_key(g[0][1]))):
        warm = {p["rep"]: p for p in v if p["cache"] == "warm"}
        a, b = warm[0], warm[1]
        rows.append([f"{n:,}", state_name(state), num(a["open_ms"]), num(a["close_ms"]), "yes" if a["snapshot_written"] else "no",
                     num(b["open_ms"])])
    table(["rows", "state", "open index ms", "close ms", "snapshot written", "open index ms of the next process"], rows)

writes = read(dirs, "writes")
print("## Question 2: how long one write transaction holds the write lock, under 200 operations per second\n")
locks = [w for w in writes if w["t"] == "lock"]
table(["rows", "arm", "transaction", "count", "p50 ms", "p99 ms", "max ms"],
      [[f"{r['n']:,}", NAMES[r["arm"]], r["kind"], r["count"], num(r["p50_ms"], 2), num(r["p99_ms"], 2), num(r["max_ms"], 2)]
       for r in sorted(locks, key=lambda r: (r["n"], ARMS.index(r["arm"]), r["kind"]))])
streams = [w for w in writes if w["t"] == "stream"]
print("The stream of those runs. `lock wait`: the host's BEGIN IMMEDIATE.\n")
table(["rows", "arm", "operations", "operations per s", "lock wait p99 / max ms", "write call p50 / p99 / max ms",
       "write from due p99 / max ms", "search call p50 / p99 ms", "recall at the end", "seals", "merges", "settles", "snapshots",
       "errors"],
      [[f"{r['n']:,}", NAMES[r["arm"]], r["ops"], num(r["rate"], 0),
        f"{num(r['lock_wait']['p99_ms'], 2)} / {num(r['lock_wait']['max_ms'], 1)}",
        f"{num(r['write_call']['p50_ms'], 2)} / {num(r['write_call']['p99_ms'], 2)} / {num(r['write_call']['max_ms'], 1)}",
        f"{num(r['write_due']['p99_ms'], 1)} / {num(r['write_due']['max_ms'], 1)}",
        f"{num(r['search_call']['p50_ms'], 2)} / {num(r['search_call']['p99_ms'], 2)}", num(r["recall_end"], 3), r["seals"],
        r["merges"], r["settles"], r["snapshots"], r["errors"]]
       for r in sorted(streams, key=lambda r: (r["n"], ARMS.index(r["arm"])))])

inter = read(dirs, "interrupt")
print("## Question 4: interrupt\n")
print("`at`: the stop comes after this share of the usual time of the call. `return ms`: from the stop to the return of the call "
      "(`none`: the call had already ended).\n")
table(["rows", "arm", "call", "stop by", "at", "usual ms", "outcome", "took ms", "return ms", "index after"],
      [[f"{r['n']:,}", NAMES[r["arm"]], r["op"], r["how"], r["at"] or "", num(r["base_ms"]) if r["base_ms"] else "", r["outcome"][:90],
        num(r["took_ms"]), num(r["return_ms"]), r["after"]] for r in inter if r["t"] == "interrupt"])
table(["rows", "arm", "rows in the tail", "seal: read ms", "graph build ms", "after the build ms", "total ms"],
      [[f"{r['n']:,}", NAMES[r["arm"]], r["rows"], num(r["read_ms"]), num(r["build_ms"]), num(r["after_build_ms"]), num(r["total_ms"])]
       for r in inter if r["t"] == "seal_parts"])
table(["rows", "arm", "segments before the merge", "after", "published", "recall@10 after all of it", "integrity_check"],
      [[f"{r['n']:,}", NAMES[r["arm"]], r["segments_before"], r["segments_after"], r["published"], num(r["recall"], 3), r["integrity"]]
       for r in inter if r["t"] == "after"])
table(["rows", "arm", "open with the backlog ms", "open without a snapshot (builds) ms"],
      [[f"{r['n']:,}", NAMES[r["arm"]], num(r["open_with_backlog_ms"]), num(r["open_without_snapshot_ms"])]
       for r in inter if r["t"] == "dk_open"])
table(["rows", "arm", "child of fork: search", "child of fork: close"],
      [[f"{r['n']:,}", NAMES[r["arm"]], r["child_search"], r["child_close"]] for r in inter if r["t"] == "fork"])

if smoke:
    def need(what, got, want):
        if got < want:
            problems.append(f"{what}: {got} rows, expected {want}")

    need("load", len(load), 4)
    need("check", len(checks), 4 * 7)
    need("question 1", len(by_key([p for p in probes if p["q"] == "1"], "arm", "state", "cache")), 4 * 2 * 2)
    need("question 3", len(by_key([p for p in probes if p["q"] == "3"], "arm", "state", "cache")), 4 * 5 * 2)
    need("own writes", len(own), 4 * 5)
    need("close", len(by_key(close, "state")), 5)
    need("write streams", len(streams), 4)
    for a in ARMS:
        need(f"locks of {a}", sum(r["arm"] == a for r in locks), 1)
        need(f"interrupts of {a}", sum(r["t"] == "interrupt" and r["arm"] == a for r in inter), 5)
        need(f"fork of {a}", sum(r["t"] == "fork" and r["arm"] == a for r in inter), 1)
    for r in load + checks + locks + streams:
        bad = [k for k, v in r.items() if v is None and k != "state"]
        if bad:
            problems.append(f"{r.get('arm')}: no number for {bad}")
    for r in streams:
        if r["errors"]:
            problems.append(f"{r['arm']}: {r['errors']} errors in the stream")

for p in problems:
    print(f"CHECK FAILED: {p}")
sys.exit(1 if problems and smoke else 0)
