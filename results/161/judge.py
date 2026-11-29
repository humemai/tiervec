#!/usr/bin/env python3
"""Judge S5 and S17 (docs/SCREEN-IDEAS.md, "The low-degree repair", issue #161) from the result files of their runs.

From the root of the repository:

    uv run --no-project python results/161/judge.py > results/161/analysis.txt

The runs are named in RUNS below, a graph run (control rebuild) and a tier run (control tier-m1) for each seed. The bars are those that
were written before the runs. Every comparison is within one run.
"""
import csv
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent.parent
SCREEN = ROOT / "results" / "screen"

# seed -> (graph run, tier run)
RUNS = {1: ("46270094607", "46270097142"), 2: ("46270099703", "46270102116"), 3: ("46270104648", "46270107054")}

GROUPS = {
    "graph": ("rebuild", ["graph-a10-low", "graph-a10-fallen", "graph-a12", "graph-a12-low", "graph-a12-fallen"], ["graph-a10", "graph-a11"]),
    "tier": ("tier-m1", ["tier-m1-insert-low", "tier-m1-insert-fallen", "tier-m1-insert-a12", "tier-m1-insert-a12-low", "tier-m1-insert-a12-fallen"],
             ["tier-m1-insert"]),
}
ORDER = ["rebuild", "graph-a10", "graph-a10-low", "graph-a10-fallen", "graph-a11", "graph-a12", "graph-a12-low", "graph-a12-fallen",
         "tier-m1", "tier-m1-insert", "tier-m1-insert-low", "tier-m1-insert-fallen", "tier-m1-insert-a12", "tier-m1-insert-a12-low",
         "tier-m1-insert-a12-fallen"]


def tsv(file):
    with open(file, newline="") as f:
        return list(csv.DictReader(f, delimiter="\t", quoting=csv.QUOTE_NONE))


def load(run):
    folder = SCREEN / run / "screen-results"
    out = {}
    for r in tsv(folder / "results.tsv"):
        out[r["variant"]] = {"r": r, "g": [], "c": {}}
    for g in tsv(folder / "graph.tsv"):
        out[g["variant"]]["g"].append(g)
    text = (folder / "result.txt").read_text()
    for line in text.splitlines():
        if line.startswith("COUNTERS "):
            kv = dict(p.split("=", 1) for p in line.split()[1:])
            out[kv.pop("variant")]["c"] = {k: v for k, v in kv.items() if k != "shape"}
    head = re.search(r"^RUN .*commit=(\S+) jdk=(\S+) .*lanes=(\d+)", text, re.M)
    book = re.search(r"runbookSha256=(\S+)", text).group(1)
    status = re.search(r"^SUMMARY status=(\S+) failures=(\d+)", text, re.M)
    meta = {"commit": head.group(1), "jdk": head.group(2), "lanes": head.group(3), "book": book, "status": status.group(1)}
    for v in out.values():
        assert [int(g["checkpoint"]) for g in v["g"]] == list(range(16)), (run, v["r"]["variant"], "needs 16 checkpoints")
    return out, meta


def f(v, key):
    return float(v["r"][key])


def mean(values):
    values = list(values)
    return sum(values) / len(values)


def table(head, rows):
    print("| " + " | ".join(head) + " |")
    print("|" + "---|" * len(head))
    for row in rows:
        print("| " + " | ".join(row) + " |")
    print()


def main():
    if len(sys.argv) > 1:  # seed:graphRun:tierRun ... for a look before RUNS is filled in
        for a in sys.argv[1:]:
            seed, g, t = a.split(":")
            RUNS[int(seed)] = (g, t)
    data, metas = {}, []
    for seed, (graph_run, tier_run) in sorted(RUNS.items()):
        for group, run in (("graph", graph_run), ("tier", tier_run)):
            d, m = load(run)
            control, judged, beside = GROUPS[group]
            assert set(d) == {control, *judged, *beside}, (run, sorted(d))
            data[(seed, group)] = d
            metas.append([str(seed), group, f"[{run}](https://github.com/humemai/tiervec/actions/runs/{run})", f"`{m['commit'][:7]}`",
                          m["jdk"], m["lanes"], f"`{m['book'][:12]}`", m["status"]])
    seeds = sorted(RUNS)
    print("## Runs\n")
    table(["Seed", "Run of", "Run", "Commit", "JDK", "Vector lanes", "Runbook", "Status"], metas)
    for seed in seeds:
        books = {row[6] for row in metas if row[0] == str(seed)}
        assert len(books) == 1, ("the two runs of a seed differ in their runbook", seed, books)

    print("## S17, the bar of S6\n")
    rows, verdict = [], {}
    for group, (control, judged, beside) in GROUPS.items():
        for arm in judged + beside:
            for seed in seeds:
                d = data[(seed, group)]
                a, c = d[arm], d[control]
                churn = f(a, "recallChurnMean") - f(c, "recallChurnMean")
                final = f(a, "recallFinal") - f(c, "recallFinal")
                worst = max(int(g["unreached"]) for g in a["g"])
                worst_c = max(int(g["unreached"]) for g in c["g"])
                violations = int(a["r"]["violations"])
                ok = (round(churn, 4) >= -0.005, round(final, 4) >= -0.01, worst <= 10, violations == 0)
                if arm in judged:
                    verdict.setdefault(arm, []).append(ok)
                rows.append([f"`{arm}`" + ("" if arm in judged else " (not judged)"), str(seed),
                             f"{f(a, 'recallChurnMean'):.4f} / {f(c, 'recallChurnMean'):.4f}", f"{churn:+.4f} {'holds' if ok[0] else 'fails'}",
                             f"{f(a, 'recallFinal'):.4f} / {f(c, 'recallFinal'):.4f}", f"{final:+.4f} {'holds' if ok[1] else 'fails'}",
                             f"{worst:,} / {worst_c:,} {'holds' if ok[2] else 'fails'}", str(violations)])
    table(["Arm", "Seed", "`recallChurnMean` arm / control", "Difference (needs -0.005 or more)", "`recallFinal` arm / control",
           "Difference (needs -0.01 or more)", "Most unreached rows, arm / control (at most 10)", "Violations"], rows)

    print("## S17, verdicts\n")
    rows = []
    for arm in [a for a in ORDER if a in verdict]:
        v = verdict[arm]
        held = [f"{sum(s[i] for s in v)} of {len(v)}" for i in range(3)]
        rows.append([f"`{arm}`", *held, "passed" if all(all(s) for s in v) and len(v) == 3 else "failed"])
    table(["Arm", "Mean recall held (seeds)", "Final recall held", "Unreached held", "Verdict"], rows)

    print("## S5\n")
    rows, all_ok = [], len(seeds) == 3
    for seed in seeds:
        d = data[(seed, "graph")]
        a, b = d["graph-a10-low"], d["graph-a10"]
        gain = f(a, "recallChurnMean") - f(b, "recallChurnMean")
        cost = f(a, "distancesPerRowWritten") / f(b, "distancesPerRowWritten")
        ok = (round(gain, 4) >= 0.005, cost <= 1.25)
        all_ok = all_ok and all(ok)
        rows.append([str(seed), f"{f(a, 'recallChurnMean'):.4f}", f"{f(b, 'recallChurnMean'):.4f}", f"{gain:+.4f} {'holds' if ok[0] else 'fails'}",
                     f"{cost:.3f} {'holds' if ok[1] else 'fails'}"])
    table(["Seed", "`graph-a10-low`", "`graph-a10`", "Difference (needs +0.005 or more)", "`distancesPerRowWritten` ratio (at most 1.25)"], rows)
    print(f"S5 {'passed' if all_ok else 'failed'}.\n")

    print("## Work, degrees, and links between clusters (no bar)\n")
    print("Means over the seeds. Ratios are against the control of the same run. Degrees and shares are means over checkpoints 1 to 15; "
          "the last column is checkpoint 15. The smallest and largest value over the seeds follow a mean in brackets where they matter.\n")

    def spread(values, fmt):
        return f"{mean(values):{fmt}} ({min(values):{fmt}} to {max(values):{fmt}})"

    for group, (control, judged, beside) in GROUPS.items():
        rows = []
        for arm in [a for a in ORDER if a == control or a in judged or a in beside]:
            ds = [data[(s, group)] for s in seeds]

            def checkpoints(key):
                return [mean(float(g[key]) for g in d[arm]["g"][1:]) for d in ds]

            rows.append([
                f"`{arm}`",
                spread([f(d[arm], "recallChurnMean") - f(d[control], "recallChurnMean") for d in ds], "+.4f"),
                spread([f(d[arm], "distancesPerSearch") / f(d[control], "distancesPerSearch") for d in ds], ".3f"),
                spread([f(d[arm], "distancesPerRowWritten") / f(d[control], "distancesPerRowWritten") for d in ds], ".3f"),
                f"{mean(checkpoints('degreeMean')):.2f}", f"{mean(checkpoints('degreeP10')):.1f}", f"{mean(checkpoints('shareBelowM')):.4f}",
                f"{mean(checkpoints('listedByNone')):.1f}",
                spread([float(d[arm]["g"][15]["crossClusterShare"]) for d in ds], ".4f"),
            ])
        table(["Arm", "`recallChurnMean` minus control", "`distancesPerSearch` ratio", "`distancesPerRowWritten` ratio", "Out-degree, mean",
               "Out-degree, 10th percentile", "Share below `M`", "Live rows listed by none", "Cross-cluster share, checkpoint 15"], rows)

    print("## Counts per seed\n")
    rows = []
    for group, (control, judged, beside) in GROUPS.items():
        for arm in [a for a in ORDER if a == control or a in judged or a in beside]:
            for seed in seeds:
                d = data[(seed, group)][arm]
                rows.append([f"`{arm}`", str(seed), d["r"]["distancesPerSearch"], d["r"]["distancesPerRowWritten"],
                             d["c"].get("repairedRows", "-"), d["c"].get("addedEdges", "-")])
    table(["Arm", "Seed", "`distancesPerSearch`", "`distancesPerRowWritten`", "Rows repaired", "Entries added"], rows)

    print("## Out-degrees at checkpoints 0, 5, 10, and 15 (seed means: share below `M`, unreached rows)\n")
    rows = []
    for group, (control, judged, beside) in GROUPS.items():
        for arm in [a for a in ORDER if a == control or a in judged or a in beside]:
            cells = [f"`{arm}`"]
            for k in (0, 5, 10, 15):
                gs = [data[(s, group)][arm]["g"][k] for s in seeds]
                cells.append(f"{mean(float(g['shareBelowM']) for g in gs):.4f}, {mean(float(g['unreached']) for g in gs):,.0f}")
            rows.append(cells)
    table(["Arm", "0", "5", "10", "15"], rows)


if __name__ == "__main__":
    main()
