"""Prints the result lines of `bakeoff run` as markdown tables: uv run --no-project python -I summarize.py results.jsonl [...]

One table for the streams `write` and `read`, and a second one for the `aging` workload (recall at the start, at the end, right after the burst
and a minute later, the lowest, the slope, the burst, and memory and size at the start and at the end). Lines of `bakeoff beside` have a
table of their own, and lines of `bakeoff filtered` another, with one row for each size of user.
Every figure comes from the file; nothing is typed. Latency is from the scheduled start of each operation (a late operation counts its wait).
A field that an older line does not have is shown as "not measured". The effort says when it is the top of its grid, and when the tuning did not
reach its target: the latencies of such a row are those of the least effort within 0.002 of the best recall of the tuning, and at least 0.95 when the best is
(before the fair round: of the best recall itself), not of the target recall.
Lines of the driver's version 2 get one more table: the library's own CPU and memory, which the first table's totals do not separate.
"""

import json
import sys


def ms(us):
    return f"{us / 1000:.1f}"


NOT_MEASURED = "not measured"


def effort(r):
    """The chosen effort, with what a reader has to know about it: it is the top of its grid, or the tuning target was not reached."""
    at_top = r.get("effort_at_grid_top")
    if at_top is None:  # an older line: the grid is the adapter's
        grid = (r.get("adapter") or {}).get("effort_grid")
        at_top = bool(grid) and r["setting"] >= grid[-1]
    marks = [m for m, on in (("top of the grid", at_top), ("tuning target missed", r.get("target_met") is False)) if on]
    return f"{r['setting']:g}" + (f" ({', '.join(marks)})" if marks else "")


def written(r):
    """MB the process wrote to disk in the load, the save and tuning, and the stream; in brackets what was cancelled before it got there."""
    io = r.get("disk_io")
    if not io:
        return NOT_MEASURED

    def one(w):
        if not w:
            return NOT_MEASURED
        c = w["cancelled_write_bytes"]
        return f"{w['write_bytes'] / 1e6:.0f}" + (f" ({c / 1e6:.0f} cancelled)" if c >= 5e5 else "")

    return " / ".join(one(io.get(k)) for k in ("load", "save_and_tune", "stream"))


def full_vectors(r):
    """MB of the size on disk at the end that are full-precision vectors, where the adapter can tell."""
    b = r.get("size_end_full_vector_bytes")
    return NOT_MEASURED if b is None else f"{b / 1e6:.0f}"


def size_end(r):
    if not r["size_end"] and (r.get("adapter") or {}).get("persist") is False:
        return "cannot save"
    return f"{r['size_end'] / 1e6:.0f}"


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
        effort(r),
        f"{min(c['recall'] for c in r['checkpoints']):.3f}",
        f"{ms(s['sched_p50_us'])} / {ms(s['sched_p99_us'])}",
        ms(slow),
        f"{r['load_s']:.1f}",
        f"{m['peak_load']['total_kib'] / 1024:.0f}",
        f"{m['peak_stream']['anon_kib'] / 1024:.0f} + {m['peak_stream']['file_kib'] / 1024:.0f}",
        size_end(r),
        full_vectors(r),
        written(r),
        f"{r['violations_deleted_returned']} / {r['probe_not_found']} of {r['probe_checked']}",
        "yes" if r["meets_limits"] else "no",
    ]


HEAD = [
    "adapter",
    "metric",
    "mix",
    "n",
    "ops done",
    "effort",
    "lowest recall@10",
    "search p50 / p99 ms",
    "slowest op ms",
    "load s",
    "peak MB load",
    "peak MB stream anon + file",
    "size on disk MB",
    "of it full vectors MB",
    "written MB: load / save and tune / stream",
    "deleted returned / probes missed",
    "meets limits",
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
    "adapter",
    "n",
    "renewals",
    "aged recall at the end",
    "fresh recall",
    "aged minus fresh (the verdict)",
    "mean search ms aged / fresh",
    "recall start",
    "recall end",
    "lowest recall (where)",
    "after the burst",
    "a minute later",
    "slope per renewal (secondary: mixes age with the difficulty of the data)",
    "burst: total s / p99 ms / max ms",
    "anon MB: start, last checkpoint, after maintenance stopped",
    "size MB start to end",
    "peak MB stream",
    "meets limits",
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
        "yes" if r["meets_limits"] and not r["violations_deleted_returned"] else "no",
    ]


BESIDE_HEAD = [
    "adapter",
    "metric",
    "mix",
    "n",
    "effort",
    "lowest recall@10",
    "lock",
    "search p50 / p99 / max ms, writes stopped",
    "search p50 / p99 / max ms, beside writes",
    "write p99 ms alone",
    "write p99 ms beside searches",
    "overlap searches / writes",
    "deleted returned / probes missed",
    "stopped at op",
    "meets limits",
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
    "adapter",
    "metric",
    "n",
    "layout",
    "filter",
    "rows of the user",
    "effort",
    "lowest recall@10",
    "search p50 / p99 ms",
    "fewer than ten",
    "other user's / deleted / repeated rows returned (whole run)",
    "stopped at op",
    "meets limits",
]


def v2_row(r):
    """What a line of the driver's version 2 measures that the first table does not show, or shows as the whole process's."""
    m = r["mem"]

    def peak(key):
        return f"{max(m[f'library_peak_{p}'][key] for p in ('load', 'save_and_tune', 'stream')) / 1024:.0f}"

    cleanups, drain = r["maintain"]["full_cleanups"], r["maintain"]["drain"]
    return [
        r["arm"],
        str(r["n"]),
        f"{r['cpu_s_per_1000_ops']:.3f}",
        peak("anon_kib"),
        peak("file_kib"),
        f"{r['vectors_caller_must_keep_bytes_end'] / 2**20:.0f}",
        f"{r['probe_not_found']} of {r['probe_checked']} / {r['late_probe_not_found']} of {r['late_probe_checked']}",
        NOT_MEASURED if cleanups is None else str(cleanups),
        f"{drain['wall_s']:.1f} / {drain['cpu_s']:.1f}" + ("" if drain["complete"] else " (not finished)"),
    ]


V2_HEAD = [
    "adapter",
    "n",
    "CPU s per 1,000 ops: the library's, with the drain",
    "own peak MiB",
    "own mapped files MiB",
    "vectors the caller keeps MiB",
    "new rows missed: at once / later",
    "full cleanups",
    "final drain s / CPU s",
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
    if v2 := [r for r in lines if r.get("result_version") == 2]:
        print()
        table(V2_HEAD, [v2_row(r) for r in v2])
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
