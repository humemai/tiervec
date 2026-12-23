"""One markdown table from run folders (result.jsonl and open.json) of this kit and of the DiskANN3 kit (../kit):
    uv run --no-project python -I summarize.py [--smoke OPS] DIR [DIR ...]

`call` is the time of the call; `due` is from the moment the operation was due (the limits of #723 are on `due`: recall@10 at least 0.95
at every checkpoint, search p99 at most 100 ms, slowest operation at most 1 s, no deleted row returned, every probed new row found, the
whole stream done). `group` says what a sealed row is scored on: only compare rows of one group. `peak MiB` is VmHWM of the whole process, the load included. With --smoke the runs are also checked, and the program
exits 1 when a check fails."""
import json
import pathlib
import sys

args = sys.argv[1:]
smoke_ops = None
if args and args[0] == "--smoke":
    smoke_ops, args = int(args[1]), args[2:]

HEAD = [
    "index", "group", "run", "rows", "ops", "lowest recall@10", "meets limits", "effort", "search p50/p99 ms call", "search p50/p99 ms due",
    "add p50/p99 ms call", "update p50/p99 ms call", "delete p50/p99 ms call", "slowest op ms due", "load s", "peak MiB load",
    "peak MiB", "end anon MiB", "CPU s per 1,000 ops", "open s", "peak MiB open", "log rows replayed (DiskANN3) or tail rows (tiervec) at open", "database MB",
    "index in the database MB", "snapshot file MB", "total MB", "SQLite cache MiB",
]


def ms(x):
    return f"{x / 1000:.2f}"


rows, problems, seen = [], [], []
for d in map(pathlib.Path, args):
    f = d / "result.jsonl"
    if not f.exists() or not f.read_text().strip():
        continue
    opens = [json.loads(x) for x in (d / "open.json").read_text().splitlines()]
    results = [json.loads(x) for x in f.read_text().splitlines()]
    if len(opens) != len(results):
        problems.append(f"{d.name}: {len(results)} results, {len(opens)} open times")
        continue
    for r, o in zip(results, opens):
        tv = r["kind"].startswith("tv-")
        bg = r["bg"]
        recall = min((c["recall"] for c in r["checkpoints"]), default=0.0)
        slow = max(r[k]["sched_max_us"] for k in ("search", "add", "update", "delete"))
        ok = (
            r["ops_done"] == r["ops"] and recall >= 0.95 and r["search"]["sched_p99_us"] <= 100_000 and slow <= 1_000_000
            and r["violations_deleted_returned"] == 0 and r["probe_not_found"] == 0 and bg["errors"] == 0
        )
        db = o["db_bytes"] / 1e6
        side = 0.0 if tv else o["snapshot_bytes"] / 1e6
        rows.append([
            f"tiervec {r['kind'][3:]}" if tv else "DiskANN3",
            "codes only" if tv and bg["sq8_only"] else "codes + recheck from the host table", d.name, str(r["n"]), str(r["ops"]), f"{recall:.3f}", "yes" if ok else "no",
            f"{r['setting']:g}",
            f"{ms(r['search']['p50_us'])}/{ms(r['search']['p99_us'])}",
            f"{ms(r['search']['sched_p50_us'])}/{ms(r['search']['sched_p99_us'])}",
            *(f"{ms(r[k]['p50_us'])}/{ms(r[k]['p99_us'])}" for k in ("add", "update", "delete")),
            f"{slow / 1000:.0f}", f"{r['load_s']:.0f}", f"{r['vmhwm_load_kib'] / 1024:.0f}", f"{r['vmhwm_end_kib'] / 1024:.0f}",
            f"{r['rss_anon_end_kib'] / 1024:.0f}", f"{r['cpu_s_per_1000_ops']:.2f}", f"{o['open_ms'] / 1000:.2f}",
            f"{o['vmhwm_kib'] / 1024:.0f}", str(o["replayed_rows"]), f"{db:.0f}", f"{o['snapshot_bytes'] / 1e6:.0f}" if tv else "0",
            f"{side:.0f}", f"{db + side:.0f}", str(r["cache_mib"]),
        ])
        seen.append(r["kind"])
        if smoke_ops is not None:
            checks = {
                "every operation done": r["ops_done"] == smoke_ops and r["aborted_at_op"] == 0,
                "no deleted row returned": r["violations_deleted_returned"] == 0,
                "new rows found": r["probe_checked"] > 0 and r["probe_not_found"] == 0,
                "rows scored": len(r["checkpoints"]) == 10 and recall > 0,
                "no maintenance error": bg["errors"] == 0,
                "a seal and a merge": bg["seals"] > 0 and bg["merges"] > 0,
            }
            problems += [f"{r['kind']}: failed: {k}" for k, v in checks.items() if not v]

if smoke_ops is not None and sorted(seen) != [
    "tv-onegraph-t5000", "tv-onegraph-t5000-recheck", "tv-segments", "tv-segments-recheck",
]:
    problems.append(f"the smoke has the runs {seen}, not the four settings")
print("| " + " | ".join(HEAD) + " |")
print("|" + "---|" * len(HEAD))
for row in rows:
    print("| " + " | ".join(row) + " |")
for p in problems:
    print(p)
sys.exit(1 if problems else 0)
