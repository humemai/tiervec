#!/usr/bin/env python3
"""The one setting of each library for the final of the fair round (humemai/tiervec#752), by the rule written down before the runs.

    uv run --no-project python -I pick.py --settings settings.tsv --results <tune kit>/results [--results-of LIBRARY=<another tune kit>/results] --out picked.tsv

Every setting must have a counted run (<results>/<setting>-write/RAN). A setting is eligible when its run has a result line that was not stopped,
meets the limits, reached the tuning target, returned no deleted row, and had no failure of its maintenance. Among the eligible settings of a library: the lowest CPU time per 1,000
operations; of those within 5 percent of it, the lowest peak anonymous memory (load or stream); of equals, the one listed first. A library without
an eligible setting still enters the final: of its runs that were not stopped, returned no deleted row, and had no failure of the maintenance (of those, the ones that met the limits,
if any did), those whose lowest recall is within 0.005 of the highest (and at least 0.95 when the highest is) are compared by the same rule; without such a run its first setting enters. The output has one line per library: library, library, params.
"""

import argparse
import json
import sys
from pathlib import Path

CPU_MARGIN = 0.05
RECALL_MARGIN = 0.005
RECALL_LIMIT = 0.95


def clean(r):
    """The run went to its end, and nothing in it was wrong. The program writes the line also when the maintenance failed."""
    return r["aborted_at_op"] == 0 and r["violations_deleted_returned"] == 0 and r["maintain"]["error"] is None


def eligible(r):
    return clean(r) and r["meets_limits"] is True and r["target_met"] is True


def peak_anon(r):
    return max(r["mem"]["peak_load"]["anon_kib"], r["mem"]["peak_stream"]["anon_kib"])


def pick(runs):
    """runs: (setting, result or None) in the order of the settings file. Returns (setting, why)."""
    good, word = [(s, r) for s, r in runs if r and eligible(r)], "eligible"
    if not good:
        word = "NONE ELIGIBLE, the cheapest near the highest recall"
        good = [(s, r) for s, r in runs if r and clean(r)]
        good = [(s, r) for s, r in good if r["meets_limits"]] or good
        if not good:
            return runs[0][0], "NONE ELIGIBLE: no run went to its end without a deleted row or a failed maintenance, so the first setting enters"
        top = max(r["recall_min"] for _, r in good)
        least = max(top - RECALL_MARGIN, RECALL_LIMIT) if top >= RECALL_LIMIT else top - RECALL_MARGIN
        good = [(s, r) for s, r in good if r["recall_min"] >= least - 1e-9]
    least = min(r["cpu_s_per_1000_ops"] for _, r in good)
    near = [(s, r) for s, r in good if r["cpu_s_per_1000_ops"] <= least * (1 + CPU_MARGIN)]
    s, r = min(near, key=lambda x: peak_anon(x[1]))  # min keeps the first of equals
    cost = f"{r['cpu_s_per_1000_ops']:.3f} CPU s per 1,000 operations, peak {peak_anon(r)} KiB"
    return s, f"{word}: lowest recall {r['recall_min']:.3f}, {cost}"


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
    ap.add_argument("--results-of", action="append", default=[], metavar="LIBRARY=DIR", help="read the runs of this library here instead")
    ap.add_argument("--out", required=True)
    a = ap.parse_args(argv)
    libraries = {}
    for line in Path(a.settings).read_text().splitlines():
        name, library, params = line.split("\t")
        libraries.setdefault(library, {})[name] = params
    folders = dict(x.split("=", 1) for x in a.results_of)
    if unknown := set(folders) - set(libraries):
        ap.error(f"--results-of names no library of the settings: {sorted(unknown)}")
    rows = []
    try:
        for library, settings in libraries.items():
            setting, why = pick([(s, read(Path(folders.get(library, a.results)), s)) for s in settings])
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
