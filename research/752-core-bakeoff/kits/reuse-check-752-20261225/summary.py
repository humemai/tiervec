"""Fresh against reused rows: medians of three runs of each form, their difference, and the spread inside each form."""

import json
import statistics
import sys
from pathlib import Path

LIMIT = 5.0  # percent
RECALL_LIMIT = 0.005  # absolute: 5 percent of a recall near 0.97 would hide a real change
# name, how it is read, and whether it decides (recall, search time, CPU)
MEASURES = [
    ("effort", lambda r: r["setting"], False),
    ("recall, lowest checkpoint", lambda r: r["recall_min"], True),
    ("recall, end", lambda r: r["aging"]["recall_end"], True),
    ("search p50 in the stream, us", lambda r: r["search"]["p50_us"], True),
    ("search p99 in the stream, us", lambda r: r["search"]["sched_p99_us"], False),
    ("search p50 at recall 0.97, end, us", lambda r: r["equal_recall_end"].get("p50_us_at_target"), True),
    ("CPU s per 1000 operations", lambda r: r["cpu_s_per_1000_ops"], True),
    ("stream clock stopped at checkpoints, s", lambda r: r["maintain"]["checkpoint_wait_s"], False),
    ("library memory at end, trimmed, KiB", lambda r: r["mem"]["library_end_trimmed"]["total_kib"], False),
]


def read(results: Path, label: str):
    path = results / label / "result.jsonl"
    if not (results / label / "RAN").is_file() or not path.is_file():
        return None
    return json.loads(path.read_text().splitlines()[-1])


def versions(results: Path, lib: str) -> set[str]:
    """The second line of each RAN file of a library: what its runs were made with."""
    return {"".join(p.read_text().splitlines()[1:]) for p in results.glob(f"{lib}-*-p-r*/RAN")}


def main() -> None:
    results = Path(sys.argv[1])
    print("Fresh against reused rows (--reuse-after). A measure is marked when the medians differ by more than 5 percent; a recall also when they differ by more than 0.005.\n")
    if any(len(versions(results, lib)) > 1 for lib in ("diskann3", "tiervec")):
        sys.exit("the runs of one library were made with different versions")
    for lib in ("diskann3", "tiervec"):
        runs = {f: [r for i in (1, 2, 3) if (r := read(results, f"{lib}-{f}-p-r{i}"))] for f in ("fresh", "reuse")}
        print(f"## {lib} (runs: {len(runs['fresh'])} fresh, {len(runs['reuse'])} reused)\n")
        if not runs["fresh"] or not runs["reuse"]:
            print("not both forms yet\n")
            continue
        print("| Measure | fresh | reused | difference % | spread fresh % | spread reused % | |")
        print("| --- | ---: | ---: | ---: | ---: | ---: | --- |")
        for name, get, decides in MEASURES:
            values = {f: [v for r in runs[f] if (v := get(r)) is not None] for f in runs}
            if not values["fresh"] or not values["reuse"]:
                print(f"| {name} | - | - | - | - | - | missing |")
                continue
            med = {f: statistics.median(v) for f, v in values.items()}
            spread = {f: 100 * (max(v) - min(v)) / med[f] if med[f] else 0.0 for f, v in values.items()}
            diff = 100 * (med["reuse"] - med["fresh"]) / med["fresh"] if med["fresh"] else 0.0
            mark = "**over 5%**" if decides and abs(diff) > LIMIT else ""
            if not mark and name.startswith("recall") and abs(med["reuse"] - med["fresh"]) > RECALL_LIMIT:
                mark = "**over 0.005**"
            print(f"| {name} | {med['fresh']:.4g} | {med['reuse']:.4g} | {diff:+.1f} | {spread['fresh']:.1f} | {spread['reuse']:.1f} | {mark} |")
        for f in runs:
            missed = sum(not r["meets_limits"] for r in runs[f])
            if missed:
                print(f"\n{missed} {f} run(s) miss a limit.")
        print()


if __name__ == "__main__":
    main()
