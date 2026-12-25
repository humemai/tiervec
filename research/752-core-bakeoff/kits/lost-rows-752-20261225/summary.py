"""results/summary/table.md from the runs: summary.py RESULTS OUT CANDIDATES."""

import json
import pathlib
import sys


def main():
    results, out, candidates = pathlib.Path(sys.argv[1]), pathlib.Path(sys.argv[2]), sys.argv[3].split()
    head = ["candidate", "effort", "not found, after load", "not found, at end", "lost at load and still at end"]
    head += [
        "not in own top 10, load / end",
        "confirmed at 200,000 (turned up / searched), load",
        "same, end",
        "effort from",
    ]
    table = ["| " + " | ".join(head) + " |", "|---" * len(head) + "|"]
    missing, ran = [], 0
    for name in candidates:
        folder = results / f"{name}-r1"
        if not (folder / "RAN").is_file():
            missing.append(name)
            continue
        line = json.loads((folder / "result.jsonl").read_text().splitlines()[-1])
        load, end = line["after_load"], line["end"]
        if load["live_rows"] <= 0 or end["live_rows"] <= 0:
            sys.exit(f"{name}: no rows were searched")
        # a drain that did not finish leaves maintenance owed: the end counts are not those of a drained index
        mark = "" if line["drain_complete"] else " (drain not complete)"
        cells = [
            name + mark,
            f"{line['effort']:g}",
            str(load["not_found_exhaustively"]),
            str(end["not_found_exhaustively"]),
        ]
        cells += [
            str(line["lost_at_load_and_still_lost_at_end"]),
            f"{load['not_in_own_top10']} / {end['not_in_own_top10']}",
        ]
        cells += [f"{x['found_at_200000_after_all']} / {x['confirmed_at_200000']}" for x in (load, end)]
        cells.append((folder / "effort.txt").read_text().split(maxsplit=1)[1].strip())
        table.append("| " + " | ".join(cells) + " |")
        ran += 1
    if not ran:
        sys.exit("no run yet")
    note = [
        "",
        "Not found: a live row that a search with its own vector does not return in its top 100 at effort 20,000, the same for every",
        "library. Where a row turned up at 200,000, that library's counts are upper bounds. Not in own top 10 is at the run's effort and",
        "has ordinary misses of an approximate search in it.",
    ]
    if missing:
        note += ["", "No run yet: " + ", ".join(missing)]
    out.write_text("\n".join(table + note) + "\n")
    print(out.read_text(), end="")


if __name__ == "__main__":
    main()
