"""Prints the result lines of `bakeoff run` as markdown tables: uv run --no-project python -I summarize.py results.jsonl [...]

One table for the streams `write` and `read`, and a second one for the `aging` workload (recall at the start, at the end, right after the burst
and a minute later, the lowest, the slope, the burst, and memory and size at the start and at the end). Lines of `bakeoff beside` have a
table of their own, and lines of `bakeoff filtered` another, with one row for each size of user.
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


def f3(x):
    return "-" if x is None else f"{x:.3f}"


def aging_row(r):
    a = r["aging"]
    g = a["growth"]
    b = a["burst"]
    low = a["recall_lowest_at"]
    fc = a.get("fresh_control")
    return [
        r["arm"],
        str(r["n"]),
        f"{a['renewals']:.2f}",
        f3(fc["aged_recall"]) if fc else "-",
        f3(fc["fresh_recall"]) if fc else "-",
        f"{fc['aged_minus_fresh']:+.4f}" if fc else "-",
        f"{fc['aged_mean_search_us'] / 1000:.2f} / {fc['fresh_mean_search_us'] / 1000:.2f}" if fc else "-",
        f3(a["recall_start"]),
        f3(a["recall_end"]),
        f"{f3(a['recall_lowest'])} ({low['label']} {low['ckpt']})" if low else "-",
        f3(a["recall_after_burst"]),
        f3(a["recall_settled"]),
        f"{a['recall_slope_per_renewal']:+.4f}",
        f"{b['total_s']:.1f} / {ms(b['p99_us'])} / {ms(b['max_us'])}",
        f"{g['rss_anon_kib_start'] / 1024:.0f}, {g['rss_anon_kib_last_checkpoint'] / 1024:.0f}, {g['rss_anon_kib_after_maintenance_stopped'] / 1024:.0f}",
        f"{g['size_after_load'] / 1e6:.0f} to {g['size_end'] / 1e6:.0f}",
        f"{g['peak_stream_total_kib'] / 1024:.0f}",
        "yes" if r["meets_limits"] else "no",
    ]


AGING_HEAD = [
    "adapter", "n", "renewals", "aged recall at the end", "fresh recall", "aged minus fresh (the verdict)", "mean search ms aged / fresh", "recall start", "recall end", "lowest recall (where)", "after the burst", "a minute later",
    "slope per renewal (secondary: mixes age with the difficulty of the data)", "burst: total s / p99 ms / max ms", "anon MB: start, last checkpoint, after maintenance stopped", "size MB start to end", "peak MB stream", "meets limits",
]


def beside_row(r):
    def pair(x):
        return f"{ms(x['sched_p50_us'])} / {ms(x['sched_p99_us'])} / {ms(x['sched_max_us'])}"

    return [
        r["arm"],
        r["metric"],
        r["mix"],
        str(r["n"]),
        f"{r['setting']:g}",
        f3(r["recall_min"] if r["recall_min"] < 2 else None),
        "driver lock" if r["lock"] != "none" else "none",
        pair(r["search_quiet"]),
        pair(r["search_beside"]),
        ms(r["write_alone"]["all"]["sched_p99_us"]),
        ms(r["write_beside"]["all"]["sched_p99_us"]),
        f"{r['overlap']['search']:.2f} / {r['overlap']['write']:.2f}",
        f"{r['violations_deleted_returned']} / {r['probe_not_found']} of {r['probe_checked']}",
        str(r["aborted_at_op"] or "-"),
        "yes" if r["meets_limits"] else "no",
    ]


BESIDE_HEAD = [
    "adapter", "metric", "mix", "n", "effort", "lowest recall@10", "lock", "search p50 / p99 / max ms, writes stopped",
    "search p50 / p99 / max ms, beside writes", "write p99 ms alone", "write p99 ms beside searches", "overlap searches / writes",
    "deleted returned / probes missed", "stopped at op", "meets limits",
]


def filtered_rows(r):
    # a size meets the limits only in a run without a row that must not come back and without a failed bk_maintain
    bad = [r["violations_other_user_returned"], r["violations_deleted_returned"], r["violations_repeated"]]
    clean = not any(bad) and not r["maintain"]["error"]
    return [
        [
            r["arm"],
            r["metric"],
            str(r["n"]),
            r["layout"],
            r["filter"],
            f"{s['percent']:g}%",
            f"{s['setting']:g}" + ("" if s["target_met"] else " (target missed)"),
            f3(s["recall_min"]),
            f"{ms(s['search']['sched_p50_us'])} / {ms(s['search']['sched_p99_us'])}",
            f"{s['returned_fewer_than_ten']} of {s['searches_of_users_with_ten_rows']}",
            " / ".join(str(n) for n in bad),
            str(r["aborted_at_op"] or "-"),
            "yes" if clean and s["meets_limits"] else "no",
        ]
        for s in r["sizes"]
    ]


FILTERED_HEAD = [
    "adapter", "metric", "n", "layout", "filter", "rows of the user", "effort", "lowest recall@10", "search p50 / p99 ms",
    "fewer than ten", "other user's / deleted / repeated rows returned (whole run)", "stopped at op", "meets limits",
]


def table(head, rows):
    print("| " + " | ".join(head) + " |")
    print("|" + "---|" * len(head))
    for r in rows:
        print("| " + " | ".join(r) + " |")


def main(paths):
    lines = []
    for p in paths:
        with open(p) as f:
            lines += [json.loads(line) for line in f if line.strip()]
    beside = [r for r in lines if r.get("kind") == "beside"]
    filtered = [r for r in lines if r.get("kind") == "filtered"]
    lines = [r for r in lines if r.get("kind") not in ("beside", "filtered")]
    std = [r for r in lines if r["mix"] != "aging"]
    aging = [r for r in lines if r["mix"] == "aging"]
    if std:
        table(HEAD, [row(r) for r in std])
    if std and aging:
        print()
    if aging:
        # the first table's columns also hold for these lines (the slowest operation there leaves the burst out): both tables are printed
        table(HEAD, [row(r) for r in aging])
        print()
        table(AGING_HEAD, [aging_row(r) for r in aging])
    if beside:
        if lines:
            print()
        table(BESIDE_HEAD, [beside_row(r) for r in beside])
    if filtered:
        if lines or beside:
            print()
        table(FILTERED_HEAD, [row for r in filtered for row in filtered_rows(r)])


if __name__ == "__main__":
    if len(sys.argv) < 2:
        sys.exit(__doc__)
    main(sys.argv[1:])
