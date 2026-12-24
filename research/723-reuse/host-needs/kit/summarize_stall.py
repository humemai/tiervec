"""The tables of one result folder of stall_run_ab.sh:  uv run --no-project python -I summarize_stall.py DIR

Fails when the folder has no stream line, or no lock line of a host write."""

import json
import pathlib
import sys

d = pathlib.Path(sys.argv[1])
lines = [json.loads(x) for x in (d / "writes.jsonl").read_text().splitlines()]


def of(t):
    return [x for x in lines if x["t"] == t]


def table(head, rows):
    print("| " + " | ".join(head) + " |")
    print("|" + "---|" * len(head))
    for r in rows:
        print("| " + " | ".join(str(c) for c in r) + " |")
    print()


streams, locks = of("stream"), of("lock")
if len(streams) != 1 or not any(x["kind"] == "host write" for x in locks):
    sys.exit("no stream line or no lock of a host write")
s = streams[0]
large = of("large_merge")
# those that finished, cleanup included, while the host still wrote
within = [x for x in large if x["at_s"] + x["seconds"] <= s["end_at_s"]]
NEEDED = 4
waits = of("slow_wait")
waited = [x for x in waits if x["wait_ms"] > 50]

print(
    f"{s['n']:,} rows, {s['ops']:,} operations at {s['rate']:.0f} per second. "
    f"{s['seals']} seals, {s['merges']} merges ({len(large)} replaced the largest segment), {s['errors']} errors, "
    f"recall@10 at the end {s['recall_end']:.3f}.\n"
)
w, c = s["lock_wait"], s["write_call"]
print(
    f"Host writes: wait for the lock p99 {w['p99_ms']:.1f} ms, max {w['max_ms']:.0f} ms; call p99 {c['p99_ms']:.1f} ms, "
    f"max {c['max_ms']:.0f} ms. Waits over 50 ms: {len(waited)}; over 1 s: {sum(x['wait_ms'] > 1000 for x in waited)}. "
    f"Largest -wal file seen: {s['wal_max_mb']} MB.\n"
)

print("## The write lock by kind of transaction (ms)\n")
table(
    ["kind", "count", "p50", "p99", "max", "total", "sync max", "write max", "read max", "MB written", "MB read"],
    [
        [
            x["kind"],
            x["count"],
            f"{x['p50_ms']:.1f}",
            f"{x['p99_ms']:.1f}",
            f"{x['max_ms']:.0f}",
            f"{x['total_ms']:.0f}",
            f"{x['sync_max_ms']:.0f}",
            f"{x['write_max_ms']:.0f}",
            f"{x['read_max_ms']:.0f}",
            x["write_mb"],
            x["read_mb"],
        ]
        for x in locks
    ],
)

print("## Merges that replaced the largest segment, in the order they ran\n")
print(f"{len(large)} merges replaced the largest segment, {len(within)} of them finished, cleanup included, before the stream ended.\n")
if len(within) < NEEDED:
    late = len(large) - len(within)
    print(
        f"**THIS RUN DOES NOT COUNT: fewer than {NEEDED} such merges finished inside the stream ({len(within)})."
        + (f" The cleanup of {late} did not finish before the stream ended." if late else "")
        + "**\n"
    )


def free(x, side):
    v = x[side]
    return f"{v['free_pages']:,} of {v['pages']:,}"


def slow(h):
    return "none" if h is None else f"{h['kind']} {h['ms']:.0f} ms (sync {h['sync_ms']:.0f})"


table(
    ["nr", "in the stream", "start s", "seconds", "rows", "cleanup s", "cleanup txns", "cleanup held ms", "cleanup MB written",
     "free pages before", "free pages after", "WAL MB before", "WAL MB max", "WAL MB after",
     "slowest transaction", "slowest checkpoint"],
    [
        [
            i, "yes" if x in within else "NO", f"{x['at_s']:.0f}", f"{x['seconds']:.0f}", x["rows"], f"{x['cleanup_s']:.1f}", x["cleanup_holds"],
            f"{x['cleanup_held_ms']:.0f}", f"{x['cleanup_write_mb']:.0f}", free(x, "before"), free(x, "after"),
            x["before"]["wal_mb"], x["wal_max_mb"], x["after"]["wal_mb"], slow(x["window"]["slowest"]),
            slow(x["window"]["slowest_checkpoint"]),
        ]
        for i, x in enumerate(large, 1)
    ],
)

print("## Rows of the index's tables before and after each of those merges\n")
table(
    ["nr", "table", "before", "after"],
    [[i, t, x["before"]["rows"].get(t, 0), x["after"]["rows"].get(t, 0)] for i, x in enumerate(large, 1) for t in sorted(x["after"]["rows"])],
)

print("## Transactions during each of those merges, by kind\n")
table(
    ["nr", "kind", "count", "total ms", "max ms", "MB written"],
    [
        [i, k["kind"], k["count"], f"{k['total_ms']:.0f}", f"{k['max_ms']:.0f}", f"{k['write_mb']:.0f}"]
        for i, x in enumerate(large, 1)
        for k in x["window"]["by_kind"]
    ],
)


def holders(x):
    return "; ".join(f"{k['kind']}: {k['holds']} for {k['ms']:.0f} ms (sync {k['sync_ms']:.0f})" for k in x["by_kind"])


def longest(x):
    h = x["longest"]
    if h is None:
        return "none"
    return f"{h['kind']} {h['ms']:.0f} ms (sync {h['sync_ms']:.0f}, write {h['write_ms']:.0f}, truncate {h['truncate_ms']:.0f})"


print("## The 40 longest host waits over 50 ms\n")
table(
    ["at s", "wait ms", "holds", "held ms", "longest free gap ms", "longest hold", "by kind"],
    [
        [
            f"{x['at_s']:.0f}",
            f"{x['wait_ms']:.0f}",
            x["holds"],
            f"{x['held_ms']:.0f}",
            f"{x['longest_free_gap_ms']:.1f}",
            longest(x),
            holders(x),
        ]
        for x in sorted(waited, key=lambda x: -x["wait_ms"])[:40]
    ],
)

print("## Host calls over 50 ms that did not wait that long for the lock\n")
own = [x for x in waits if x["wait_ms"] <= 50]
print(
    f"{len(own)}, the longest {max((x['call_ms'] for x in own), default=0):.0f} ms. The 15 longest, with the checkpoints that ran meanwhile:\n"
)
table(
    ["at s", "call ms", "-wal MB", "checkpoints over 20 ms"],
    [
        [
            f"{x['at_s']:.0f}",
            f"{x['call_ms']:.0f}",
            x["wal_mb"],
            "; ".join(
                f"{h['kind']} {h['ms']:.0f} ms (sync {h['sync_ms']:.0f}, {h['write_mb']:.0f} MB)"
                for h in x["checkpoints"]
            )
            or "none",
        ]
        for x in sorted(own, key=lambda x: -x["call_ms"])[:15]
    ],
)
