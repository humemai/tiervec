"""Tables and verdicts of the timed study of the Rust build against the Java build (humemai/tiervec#639), from the result files of the claims in
the kit folder. Usage: uv run --no-project python -I summarize.py <kit folder>

Every number is computed here from `results.jsonl` of the claim folders (`search-*`, `write-*`, `build-*`); nothing is typed. The rules are those of
PREREG.md: per cell and figure the ratio Rust / Java of the time (or of the bytes), taken per run from the mean of the two runs of each build (A/A);
the A/A ratio of each build (first copy over second) has to lie in [0.95, 1.05] at the median of the runs, otherwise the cell is INVALID; the verdict
is RUST-LOWER when every run's ratio is at most 0.95, RUST-HIGHER when every one is at least 1.05, NO DIFFERENCE when every one lies in [0.95, 1.05], and
NOT RESOLVED otherwise; a build whose first three runs spread by more than 5 percent ((max - min) / median) asks for runs 4 and 5.
"""

import glob
import json
import os
import re
import statistics
import sys

BAND = 0.05
LOWER_IS_BETTER_NOTE = "ratio = Rust / Java of the time (or bytes); below 1 is Rust lower"


def load(path):
    rows = []
    with open(path) as f:
        for line in f:
            if line.strip():
                rows.append(json.loads(line))
    return rows


def verdict(ratios):
    if len(ratios) < 3:
        return "NEEDS 3 RUNS"
    if all(r <= 1 - BAND for r in ratios):
        return "RUST-LOWER"
    if all(r >= 1 + BAND for r in ratios):
        return "RUST-HIGHER"
    if all(1 - BAND <= r <= 1 + BAND for r in ratios):
        return "NO DIFFERENCE"
    return "NOT RESOLVED"


def spread(values):
    v = values[:3]
    if len(v) < 3 or statistics.median(v) == 0:
        return None
    return (max(v) - min(v)) / statistics.median(v)


def matched(sweeps, recall):
    """the sweep line of least p50 among those that reach the recall, or None"""
    ok = [s for s in sweeps if s["recall"] >= recall]
    return min(ok, key=lambda s: s["p50_us"]) if ok else None


def search_figures(rows):
    """per arm: figure name -> value"""
    out = {}
    sweeps = [r for r in rows if r["kind"] == "sweep"]
    for recall in (0.95, 0.99):
        m = matched(sweeps, recall)
        if m is not None:
            out["p50_us@%.2f" % recall] = m["p50_us"]
            out["p99_us@%.2f" % recall] = m["p99_us"]
            out["mean_us@%.2f" % recall] = m["mean_us"]
            out["ef@%.2f" % recall] = m["ef"]
    o = next(r for r in rows if r["kind"] == "open")
    for k in ("open_ms", "first_query_us", "first100_ms", "bytes_per_row"):
        out[k] = o[k]
    return out


def write_figures(rows):
    c = next(r for r in rows if r["kind"] == "churn")
    return {
        "us_per_op": 1e6 / c["ops_per_s"],
        "add_p50_us": c["add_p50_us"],
        "add_p99_us": c["add_p99_us"],
        "replace_p99_us": c["replace_p99_us"],
        "delete_p50_us": c["delete_p50_us"],
        "delete_p99_us": c["delete_p99_us"],
        "drain_ms": c["drain_ms"],
    }


def build_figures(rows):
    out = {}
    for b in rows:
        if b["kind"] != "build":
            continue
        tag = "cold" if b["rep"] == 0 else "warm"
        for k in ("add_ms", "seal_ms", "merge_ms", "total_ms"):
            out["%s:%s" % (k, tag)] = b[k]
    return out


def collect(root):
    """cells[(kind, cell name)][run][arm] = rows of that arm"""
    cells = {}
    for p in sorted(
        glob.glob(os.path.join(root, "*", "results.jsonl")) + glob.glob(os.path.join(root, "*", "*", "results.jsonl"))
    ):
        rel = os.path.relpath(p, root).split(os.sep)
        m = re.match(r"^(search|write|build)-(wiki|caselaw)-(100k|1m)(?:-(fp32|sq8))?-r([1-5])$", rel[0])
        if not m:
            continue
        kind, ds, size, codes, run = m.group(1), m.group(2), m.group(3), m.group(4), int(m.group(5))
        name = "%s-%s" % (ds, size) + ("-" + codes if codes else "") + ("-" + rel[1] if kind == "build" else "")
        arms = {}
        for r in load(p):
            arms.setdefault(r["arm"], []).append(r)
        cells.setdefault((kind, name), {})[run] = arms
    return cells


GATING = re.compile(
    r"^(p50_us@|p99_us@|bytes_per_row$|total_ms:|seal_ms:|merge_ms:|us_per_op$|add_p99_us$|replace_p99_us$|delete_p99_us$)"
)


def main(root):
    cells = collect(root)
    if not cells:
        print("no result files of the timed claims in", root)
        return
    print("# Rust against Java, same sealed segments (humemai/tiervec#639)\n")
    print(
        LOWER_IS_BETTER_NOTE
        + "; A/A = first copy over second copy of the same build (median of runs); verdict rules in PREREG.md.\n"
    )
    for kind in ("search", "write", "build"):
        print("## " + kind + "\n")
        print("| cell | figure | runs | Java | Rust | Rust / Java (per run) | A/A Java | A/A Rust | verdict |")
        print("|---|---|---|---|---|---|---|---|---|")
        for (k, name), runs in sorted(cells.items()):
            if k != kind:
                continue
            per_run = {}
            for run, arms in runs.items():
                if not all(a in arms for a in ("java-a", "java-b", "rust-a", "rust-b")):
                    continue  # a run with an arm that was not decided because of heat does not count
                f = {
                    a: (search_figures if kind == "search" else write_figures if kind == "write" else build_figures)(
                        arms[a]
                    )
                    for a in arms
                }
                per_run[run] = f
            if not per_run:
                continue
            names = sorted(set.intersection(*[set(f[a]) for f in per_run.values() for a in f]))
            for fig in names:
                if fig.startswith("ef@"):
                    continue
                jv, rv, ratios, aaj, aar = [], [], [], [], []
                for run, f in sorted(per_run.items()):
                    j = (f["java-a"][fig] + f["java-b"][fig]) / 2
                    r = (f["rust-a"][fig] + f["rust-b"][fig]) / 2
                    jv.append(j)
                    rv.append(r)
                    if j > 0 and f["java-b"][fig] > 0 and f["rust-b"][fig] > 0:
                        ratios.append(r / j)
                        aaj.append(f["java-a"][fig] / f["java-b"][fig])
                        aar.append(f["rust-a"][fig] / f["rust-b"][fig])
                if not ratios:
                    continue
                mj, mr = statistics.median(aaj), statistics.median(aar)
                valid = (1 - BAND <= mj <= 1 + BAND) and (1 - BAND <= mr <= 1 + BAND)
                if not GATING.match(fig):
                    v = "information"
                else:
                    v = verdict(ratios) if valid else "INVALID (A/A)"
                more = [x for x in (spread(jv), spread(rv)) if x is not None and x > BAND]
                if more and len(ratios) == 3 and valid and GATING.match(fig):
                    v += " (spread > 5%: runs 4 and 5)"
                print(
                    "| %s | %s | %d | %.4g | %.4g | %s | %.3f | %.3f | %s |"
                    % (
                        name,
                        fig,
                        len(ratios),
                        statistics.median(jv),
                        statistics.median(rv),
                        ", ".join("%.3f" % x for x in ratios),
                        mj,
                        mr,
                        v,
                    )
                )
        print()


if __name__ == "__main__":
    main(sys.argv[1] if len(sys.argv) > 1 else ".")
