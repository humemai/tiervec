"""One table for each test and core type: the median of the counted runs of plain and store, and their ratio.

uv run --no-project python -I summary.py <results folder>
"""

import json
import statistics
import sys
from pathlib import Path

MEASURE = {f"KIT_{n}" for n in ("ANY", "N", "WRITE_OPS", "AGING_OPS", "SETTLE", "POOL", "QUERIES")}
FIGURES = [
    ("recall_min", ["recall_min"]),
    ("search p50 back to back, us", ["idle", "p50_us"]),
    ("search p99 back to back, us", ["idle", "p99_us"]),
    ("search p50 in the stream, us", ["search", "p50_us"]),
    ("search p99 in the stream, us", ["search", "p99_us"]),
    ("add p50, us", ["add", "p50_us"]),
    ("update p50, us", ["update", "p50_us"]),
    ("delete p50, us", ["delete", "p50_us"]),
    ("CPU s per 1,000 operations", ["cpu_s_per_1000_ops"]),
    ("load s", ["load_s"]),
    ("library memory, peak of the load, KiB", ["mem", "library_peak_load", "total_kib"]),
    ("library memory, peak of the stream, KiB", ["mem", "library_peak_stream", "total_kib"]),
    ("library memory, peak of the save, KiB", ["mem", "library_peak_save", "total_kib"]),
]


def get(row, keys):
    for k in keys:
        row = row.get(k) if isinstance(row, dict) else None
    return row if isinstance(row, (int, float)) else None


def main(results):
    runs, failed, changed = {}, {}, []
    for ran in sorted(Path(results).glob("*/RAN")):
        parts = ran.parent.name.split("-")
        if len(parts) != 4:
            continue
        arm, mix, core, _ = parts
        env = ran.parent / "env.txt"
        # a run with an override of what is measured (a rehearsal, another size or data) is not one of this kit's: named, not counted
        lines = env.read_text().splitlines() if env.is_file() else []
        given = {w.split("=")[0] for l in lines if l.startswith("KIT overrides:") for w in l.split()}
        if given & MEASURE:
            changed.append(ran.parent.name)
            continue
        if ran.read_text().strip() != "result":
            failed.setdefault((mix, core, arm), []).append(ran.parent.name)
            continue
        row = json.loads((ran.parent / "result.jsonl").read_text())
        # back to back: the searches at the checkpoints, with nothing else going on
        row["idle"] = {k: statistics.median(c[f"idle_{k}"] for c in row["checkpoints"]) for k in ("p50_us", "p99_us")}
        # a run that stopped early or returned a deleted row has figures of another stream: named, not counted
        if row.get("aborted_at_op") or row.get("violations_deleted_returned"):
            failed.setdefault((mix, core, arm), []).append(ran.parent.name)
            continue
        runs.setdefault((mix, core), {}).setdefault(arm, []).append(row)
    for (mix, core), arms in sorted(runs.items()):
        print(f"\n## {mix}, {core} cores ({', '.join(f'{a}: {len(r)} runs' for a, r in sorted(arms.items()))})\n")
        print("| figure | plain | store | store / plain |\n| --- | ---: | ---: | ---: |")
        for name, keys in FIGURES:
            cells, medians = [], []
            for arm in ("plain", "store"):
                values = [v for v in (get(r, keys) for r in arms.get(arm, [])) if v is not None]
                medians.append(statistics.median(values) if values else None)
                cells.append(f"{medians[-1]:g} ({min(values):g} to {max(values):g})" if values else "")
            ratio = f"{medians[1] / medians[0]:.2f}" if medians[0] and medians[1] is not None else ""
            print(f"| {name} | {cells[0]} | {cells[1]} | {ratio} |")
        total = {a: len(arms.get(a, [])) + len(failed.get((mix, core, a), [])) for a in ("plain", "store")}
        met = [f"{sum(bool(r.get('meets_limits')) for r in arms.get(a, []))} of {total[a]}" for a in ("plain", "store")]
        print(f"| runs that met every limit | {met[0]} | {met[1]} | |")
    if changed:
        print(f"\nNot counted, run with an override of what is measured: {', '.join(changed)}.")
    for names in failed.values():
        print(f"\nNot in the medians (crashed, stopped early, or returned a deleted row): {', '.join(names)}.")


if __name__ == "__main__":
    main(sys.argv[1])
