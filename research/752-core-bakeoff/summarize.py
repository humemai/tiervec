"""Prints the result lines of `bakeoff run` as one markdown table: uv run --no-project python -I summarize.py results.jsonl [...]

Every figure comes from the file; nothing is typed. Latency is from the scheduled start of each operation (a late operation counts its wait).
"""
import json
import sys


def ms(us):
    return f"{us / 1000:.1f}"


def row(r):
    s = r["search"]
    slow = max(r[k]["sched_max_us"] for k in ("search", "add", "update", "delete") if r[k]["n"])
    m = r["mem"]
    return [
        r["arm"],
        r["metric"],
        r["mix"],
        str(r["n"]),
        f"{r['ops_done']}/{r['ops']}",
        f"{r['setting']:g}",
        f"{min(c['recall'] for c in r['checkpoints']):.3f}",
        f"{ms(s['sched_p50_us'])} / {ms(s['sched_p99_us'])}",
        ms(slow),
        f"{r['load_s']:.1f}",
        f"{m['peak_load']['total_kib'] / 1024:.0f}",
        f"{m['peak_stream']['anon_kib'] / 1024:.0f} + {m['peak_stream']['file_kib'] / 1024:.0f}",
        f"{r['size_end'] / 1e6:.0f}",
        f"{r['violations_deleted_returned']} / {r['probe_not_found']} of {r['probe_checked']}",
        "yes" if r["meets_limits"] else "no",
    ]


HEAD = [
    "adapter", "metric", "mix", "n", "ops done", "effort", "lowest recall@10", "search p50 / p99 ms", "slowest op ms",
    "load s", "peak MB load", "peak MB stream anon + file", "size on disk MB", "deleted returned / probes missed", "meets limits",
]


def main(paths):
    rows = []
    for p in paths:
        with open(p) as f:
            rows += [row(json.loads(line)) for line in f if line.strip()]
    print("| " + " | ".join(HEAD) + " |")
    print("|" + "---|" * len(HEAD))
    for r in rows:
        print("| " + " | ".join(r) + " |")


if __name__ == "__main__":
    if len(sys.argv) < 2:
        sys.exit(__doc__)
    main(sys.argv[1:])
