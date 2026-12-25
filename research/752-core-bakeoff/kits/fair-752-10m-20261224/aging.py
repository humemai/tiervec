"""The claims and the table of the 10M aging test (humemai/tiervec#752), with the measures and the rules of the clean kit.

    uv run --no-project python -I aging.py claim <name> <library> <clean kit results> <n>
    uv run --no-project python -I aging.py table <results> <names.tsv: name, line>
"""

import json
import sys
from math import ceil
from pathlib import Path
from statistics import mean, median

PHASES = ("load", "save_and_tune", "stream")
TIE, WORSE_SEARCH, WORSE_MEMORY, CLOSE = 0.005, 1.10, 1.10, 1.10
# the driver's own memory beside the library at 10M rows: the stream's maps, the records of 9.7M operations, queries, and answers
DRIVER_GB = 3
BORROWS = {"rabitq"}  # keeps pointers to the caller's vectors: they stay resident and count


def own_gib(r):
    return max(r["mem"][f"library_peak_{p}"]["anon_kib"] + r["mem"][f"library_peak_{p}"]["file_kib"] for p in PHASES) / 2**20


def claim(name, library, results, n):
    """memory_gb and expect_gb from the largest own peak of the 1m aging runs, scaled by the rows. Twice for the limit: at the end a fresh index is
    built beside the aged one."""
    peaks = []
    for d in Path(results).glob(f"{name}-1m-aging-[pe]-r[1-5]"):
        if (d / "RAN").is_file() and (d / "RAN").read_text().strip() == "result":
            peaks.append(own_gib(json.loads((d / "result.jsonl").read_text())))
    if not peaks:
        return
    scaled = max(peaks) * n / 1_000_000 * 1.2
    fixed = DRIVER_GB + (n * 3072 / 2**30 if library in BORROWS else 0)
    print(ceil(2 * scaled + fixed), ceil(scaled + fixed))


def in_stream(r):
    """Search p50 from the schedule inside the paced stream, ms: the median of the last six tenths of the operations."""
    return median(t["sched_p50_us"] for t in r["search_by_tenth"][4:]) / 1000


def still_worse(r):
    """What is still worse at the end of a run (the clean kit's safety rule), or None for a run that did not get to the end."""
    tenths = [c for c in r["checkpoints"] if c.get("label") == "tenth"]
    if r["aborted_at_op"] or r["ops_done"] < r["ops"] or len(tenths) != 10:
        return None
    search = [r["search_by_tenth"][i]["sched_p50_us"] for i in (4, 9)]
    recall = [mean(c["recall"] for c in part) for part in (tenths[3:6], tenths[7:10])]
    base = r["mem"]["driver_before_open"]["rss_anon_kib"]
    memory = [tenths[i]["mem"]["rss_anon_kib"] - base for i in (4, 9)]
    worse = [("search", search[1] > search[0] * WORSE_SEARCH), ("recall", recall[1] < recall[0] - TIE - 1e-9), ("memory", memory[1] > memory[0] * WORSE_MEMORY)]
    return [name for name, is_worse in worse if is_worse]


FIGURES = (
    ("meets every limit", lambda r: "yes" if r["meets_limits"] else "no", None),
    ("lowest recall@10", lambda r: min(c["recall"] for c in r["checkpoints"]), "{:.4f}"),
    ("search p50 in the stream, ms", in_stream, "{:.3f}"),
    ("back-to-back search p50, ms", lambda r: median(c["idle_p50_us"] for c in r["checkpoints"]) / 1000, "{:.3f}"),
    ("add p50, ms", lambda r: r["add"]["sched_p50_us"] / 1000, "{:.3f}"),
    ("update p50, ms", lambda r: r["update"]["sched_p50_us"] / 1000, "{:.3f}"),
    ("CPU s per 1,000 operations", lambda r: r["cpu_s_per_1000_ops"], "{:.3f}"),
    ("own memory, GiB (anonymous)", lambda r: max(r["mem"][f"library_peak_{p}"]["anon_kib"] for p in PHASES) / 2**20, "{:.2f}"),
    ("disk, GB", lambda r: r["size_end"] / 1e9, "{:.2f}"),
    ("build time, s", lambda r: r["load_s"], "{:.0f}"),
    ("aged minus fresh recall", lambda r: r.get("aging", {}).get("aged_minus_fresh"), "{:+.4f}"),
    ("new rows from", lambda r: r["aging"]["new_rows_source"], None),
    ("deleted rows that came back", lambda r: r["aging"]["rows_returned"], "{:.0f}"),
    ("shortest delete to return, operations", lambda r: r["aging"]["shortest_delete_to_return_ops"], "{:.0f}"),
    ("rows deleted over n", lambda r: r["aging"]["renewals"], "{:.3f}"),
)
MAIN = ("search p50 in the stream, ms", "CPU s per 1,000 operations", "own memory, GiB (anonymous)")


def table(results, names):
    runs, notes = {}, []
    for line in Path(names).read_text().splitlines():
        name, wanted = line.split("\t")
        runs[name] = []
        for d in sorted(Path(results).glob(f"{name}-aging-r[1-3]")):
            state = (d / "RAN").read_text().strip() if (d / "RAN").is_file() else "no result: run it again"
            if state != "result":
                notes.append(f"{d.name}: {state}")
            elif (d / "LINE").read_text().strip() != wanted:
                notes.append(f"{d.name}: made with other pins or settings, left out")
            else:
                runs[name].append((d.name, json.loads((d / "result.jsonl").read_text())))
    print("## Aging at 10,000,000 vectors\n\nMedians over the runs of a name that got to the end of the stream.\n")
    print("| | " + " | ".join(runs) + " |\n|---|" + "---|" * len(runs))
    print("| runs | " + " | ".join(str(len(x)) for x in runs.values()) + " |")
    medians = {}
    for title, get, form in FIGURES:
        cells = []
        for name, mine in runs.items():
            values = [v for _, r in mine if still_worse(r) is not None and (v := get(r)) is not None]
            if not values:
                cells.append("not measured")
            elif form is None:
                cells.append(", ".join(sorted(set(map(str, values)))))
            else:
                medians.setdefault(title, {})[name] = median(values)
                cells.append(form.format(median(values)))
        print(f"| {title} | " + " | ".join(cells) + " |")
    print("\n## Repeat?\n\nA name runs again only when a run drifts or did not get to the end, or a main figure is within 10% of another name's.\n")
    for name, mine in runs.items():
        why = [] if mine else ["no counted run"]
        for label, r in mine:
            worse = still_worse(r)
            if worse is None:
                why.append(f"{label} did not get to the end")
            elif worse:
                why.append(f"{label} is still worse at the end in {', '.join(worse)}")
        for title in MAIN:
            values = medians.get(title, {})
            close = [o for o, v in values.items() if o != name and name in values and max(v, values[name]) < CLOSE * min(v, values[name])]
            if close:
                why.append(f"{title}: close to {', '.join(close)}")
        if not why:
            print(f"- {name}: one run is enough")
        elif len(mine) < 3:
            print(f"- {name}: **repeat** ({'; '.join(why)})")
        else:
            print(f"- {name}: has its 3 runs ({'; '.join(why)})")
    for n in notes:
        print(f"- {n}")


if __name__ == "__main__":
    if sys.argv[1] == "claim":
        claim(sys.argv[2], sys.argv[3], sys.argv[4], int(sys.argv[5]))
    elif sys.argv[1] == "table":
        table(sys.argv[2], sys.argv[3])
    else:
        sys.exit(f"aging.py: unknown step {sys.argv[1]}")
