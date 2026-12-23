"""One markdown table from run folders (result.jsonl and open.json): uv run --no-project python -I summarize.py DIR [DIR ...]

Latency is from the scheduled start of each operation. Limits of #723: recall@10 at least 0.95 at every checkpoint, search p99 at most
100 ms, slowest operation at most 1 s, no deleted row returned, every probed new row found, the whole stream done."""
import json
import pathlib
import sys

HEAD = [
    "run", "lowest recall@10", "search p99 ms", "slowest op ms", "meets limits", "effort", "load s", "peak MiB load", "peak MiB", "end MiB",
    "kB written per changed row", "snapshots", "longest snapshot ms", "slowest search in a snapshot ms", "open s", "log rows replayed",
    "database MB", "snapshot MB", "add p50/p99/max ms", "update p50/p99/max ms", "delete p50/p99/max ms",
    "list length by tenth of the searches, mean/max",
]
print("| " + " | ".join(HEAD) + " |")
print("|" + "---|" * len(HEAD))
for d in map(pathlib.Path, sys.argv[1:]):
    f = d / "result.jsonl"
    if not f.exists() or not f.read_text().strip():
        continue
    r = json.loads(f.read_text().splitlines()[-1])
    o = json.loads((d / "open.json").read_text().splitlines()[-1])
    bg = r["bg"]
    recall = min(c["recall"] for c in r["checkpoints"]) if r["checkpoints"] else 0.0
    p99 = r["search"]["sched_p99_us"] / 1000
    slow = max(r[k]["sched_max_us"] for k in ("search", "add", "update", "delete")) / 1000
    ok = (
        r["ops_done"] == r["ops"] and recall >= 0.95 and p99 <= 100 and slow <= 1000
        and r["violations_deleted_returned"] == 0 and r["probe_not_found"] == 0
    )
    row = [
        d.name, f"{recall:.3f}", f"{p99:.1f}", f"{slow:.0f}", "yes" if ok else "no", f"{r['setting']:g}", f"{r['load_s']:.0f}",
        f"{r['vmhwm_load_kib'] / 1024:.0f}", f"{r['vmhwm_end_kib'] / 1024:.0f}", f"{r['rss_anon_end_kib'] / 1024:.0f}",
        f"{r['bytes_written_per_changed_row'] / 1000:.1f}", str(bg["snapshots"]), f"{bg['snapshot_ms_max']:.0f}",
        f"{bg['search_max_us_during_snapshot'] / 1000:.1f}", f"{o['open_ms'] / 1000:.1f}", str(o["replayed_rows"]),
        f"{o['db_bytes'] / 1e6:.0f}", f"{o['snapshot_bytes'] / 1e6:.0f}",
    ]
    row += [
        f"{r[k]['sched_p50_us'] / 1000:.1f}/{r[k]['sched_p99_us'] / 1000:.1f}/{r[k]['sched_max_us'] / 1000:.0f}"
        for k in ("add", "update", "delete")
    ]
    row.append(" ".join(f"{a:.1f}/{b}" for a, b in bg["list_by_tenth"]))
    print("| " + " | ".join(row) + " |")
