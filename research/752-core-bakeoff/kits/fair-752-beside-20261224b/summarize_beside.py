"""The table of `bakeoff beside --extra-keys 1` result lines: python summarize_beside.py result.jsonl... (times in ms, from the due time)."""

import json
import sys
from pathlib import Path

HEAD = [
    "label", "run", "search lock", "effort", "recall, lowest", "searches/s (offered)", "search p50 / p99 / max, ms", "search p99 quiet, ms",
    "write p50 / p99 / max, ms", "write started late p99 / max, ms", "lock wait search / write, s", "CPU beside, s", "deleted returned",
    "stopped behind", "limits met",
]


def ms(us):
    return f"{us / 1000:.2f}"


def three(rec):
    return " / ".join(ms(rec[f"sched_{k}_us"]) for k in ("p50", "p99", "max"))


def row(label, x):
    late, wait = x["write_behind_beside"], x["lock_wait_s"]
    return [
        label,
        x["arm"],
        x["search_lock"].split(":")[0],
        f"{x['setting']:g}",
        f"{x['recall_min']:.3f}",
        f"{x['achieved_ops_s']['search_beside']:.1f} ({x['search_rate_total']:.1f})",
        three(x["search_beside"]),
        ms(x["search_quiet"]["sched_p99_us"]),
        three(x["write_beside"]["all"]),
        f"{ms(late['p99_us'])} / {ms(late['max_us'])}",
        f"{wait['search_beside']:.2f} / {wait['write_beside']:.2f}",
        f"{x['cpu_s']['beside']:.1f}",
        str(x["violations_deleted_returned"]),
        f"at operation {x['aborted_at_op']}" if x["aborted_at_op"] else "no",
        "yes" if x["meets_limits"] else "no",
    ]


def main(files):
    print("| " + " | ".join(HEAD) + " |")
    print("|" + "---|" * len(HEAD))
    for f in files:
        for line in Path(f).read_text().splitlines():
            print("| " + " | ".join(row(Path(f).parent.name, json.loads(line))) + " |")


if __name__ == "__main__":
    main(sys.argv[1:])
