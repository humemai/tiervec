#!/usr/bin/env python3
"""The one setting of each library for the final of the fair round (humemai/tiervec#752), by the rule written down before the runs.

    uv run --no-project python -I pick.py --settings settings.tsv --results <tune kit>/results --out picked.tsv

Every setting must have a counted run (<results>/<setting>-write/RAN). A setting is eligible when its run has a result line that was not stopped,
meets the limits, reached the tuning target, and returned no deleted row. Among the eligible settings of a library: the lowest CPU time per 1,000
operations; of those within 5 percent of it, the lowest peak anonymous memory (load or stream); of equals, the one listed first. A library without
an eligible setting still enters the final, with the setting that returned no deleted row, was not stopped, and has the highest lowest recall
(of equals, listed first). The output has one line per library: library, library, params.
"""

import argparse
import json
import sys
from pathlib import Path

CPU_MARGIN = 0.05


def eligible(r):
    return (
        r["aborted_at_op"] == 0
        and r["meets_limits"] is True
        and r["target_met"] is True
        and r["violations_deleted_returned"] == 0
    )


def peak_anon(r):
    return max(r["mem"]["peak_load"]["anon_kib"], r["mem"]["peak_stream"]["anon_kib"])


def pick(runs):
    """runs: (setting, result or None) in the order of the settings file. Returns (setting, why)."""
    good = [(s, r) for s, r in runs if r and eligible(r)]
    if good:
        least = min(r["cpu_s_per_1000_ops"] for _, r in good)
        near = [(s, r) for s, r in good if r["cpu_s_per_1000_ops"] <= least * (1 + CPU_MARGIN)]
        s, r = min(near, key=lambda x: peak_anon(x[1]))  # min keeps the first of equals
        return s, f"eligible: {r['cpu_s_per_1000_ops']:.3f} CPU s per 1,000 operations, peak {peak_anon(r)} KiB"
    rest = [(s, r) for s, r in runs if r and r["violations_deleted_returned"] == 0]
    if not rest:
        return runs[0][0], "NONE ELIGIBLE: no run gave a result without a deleted row, so the first setting enters"
    s, r = max(rest, key=lambda x: (x[1]["aborted_at_op"] == 0, x[1]["recall_min"]))  # max keeps the first of equals
    return s, f"NONE ELIGIBLE: highest lowest recall {r['recall_min']:.3f}"


def read(results, setting):
    run = results / f"{setting}-write"
    if not (run / "RAN").is_file():
        raise ValueError(f"{setting} has no counted run")
    path = run / "result.jsonl"
    lines = path.read_text().split("\n") if path.is_file() else []
    lines = [x for x in lines if x.strip()]
    return json.loads(lines[-1]) if lines else None


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--settings", required=True)
    ap.add_argument("--results", required=True)
    ap.add_argument("--out", required=True)
    a = ap.parse_args(argv)
    libraries = {}
    for line in Path(a.settings).read_text().splitlines():
        name, library, params = line.split("\t")
        libraries.setdefault(library, {})[name] = params
    rows = []
    try:
        for library, settings in libraries.items():
            setting, why = pick([(s, read(Path(a.results), s)) for s in settings])
            print(f"{library}: {setting} ({why})")
            rows.append(f"{library}\t{library}\t{settings[setting]}\n")
    except ValueError as e:
        print(f"pick failed: {e}", file=sys.stderr)
        return 1
    out = Path(a.out)
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text("".join(rows))
    return 0


if __name__ == "__main__":
    sys.exit(main())
