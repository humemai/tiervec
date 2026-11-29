"""Tables and verdict of screen S22 (issue #161) from the result files of its runs.

Usage, from the root of the repository (the folders are those of results/screen/):
    uv run --no-project python results/161/s22.py <S18 on the fix of #220> <S18 on main> <S22 filtered run> <S22 long churn run> <...> <...>

The first two folders are runs of screen S18 (s18.tsv), the third is the run of the filtered queries of S22 (s22.tsv), and the last three
are the long churn screens of S22, one per seed (results.tsv, graph.tsv).
"""

import csv
import pathlib
import re
import sys
from collections import defaultdict

SEEDS = ("1", "2", "3")
JUDGED = "graph-a10-out"
REPORTED = ("graph-a10-out1", "graph-a10")
ARMS = (JUDGED, *REPORTED, "rebuild")
# the long churn runs of S6, seeds 1 to 3: recallChurnMean and recallFinal of graph-a10 and rebuild
S6 = {
    "1": {"graph-a10": ("0.9772", "0.9800"), "rebuild": ("0.9799", "0.9850")},
    "2": {"graph-a10": ("0.9750", "0.9720"), "rebuild": ("0.9800", "0.9730")},
    "3": {"graph-a10": ("0.9700", "0.9730"), "rebuild": ("0.9793", "0.9790")},
}


def load_filter(folder, name):
    rows, results = [], {}
    for tsv in sorted(pathlib.Path(folder).rglob(name)):
        with tsv.open() as f:
            part = list(csv.DictReader(f, delimiter="\t"))
        rows += part
        results[part[0]["seed"]] = (tsv.parent / "result.txt").read_text().splitlines()
    assert sorted(results) == list(SEEDS), f"{folder}: seeds {sorted(results)}"
    return rows, results


def key(r):
    return (r["seed"], int(r["checkpoint"]), r["arm"], r["from"], r["to"])


def compare(a, b, arms):
    """(rows compared, rows that differ) over the columns that both files have"""
    left = {key(r): r for r in a if r["arm"] in arms}
    right = {key(r): r for r in b if r["arm"] in arms}
    assert left.keys() == right.keys() and left, "the two runs do not hold the same cells"
    shared = set(next(iter(left.values()))) & set(next(iter(right.values())))
    return len(left), sum(any(left[k][c] != right[k][c] for c in shared) for k in left)


def total(rows, column):
    return sum(float(r[column]) for r in rows)


def filtered(rows):
    """per seed and arm, the figures of the filtered queries"""
    by = defaultdict(list)
    for r in rows:
        by[(r["seed"], r["arm"], int(r["checkpoint"]))].append(r)
    out = {}
    for seed in SEEDS:
        cps = sorted({c for s, _, c in by if s == seed})
        assert len(cps) == 16, (seed, cps)
        for arm in sorted({a for s, a, _ in by if s == seed}):
            mine = [r for c in cps for r in by[(seed, arm, c)]]
            diffs = {
                c: total(by[(seed, arm, c)], "recallSum") / total(by[(seed, arm, c)], "queries")
                - total(by[(seed, "rebuild", c)], "recallSum") / total(by[(seed, "rebuild", c)], "queries")
                for c in cps
            }
            low = min(cps, key=lambda c: diffs[c])
            q = total(mine, "queries")
            out[(seed, arm)] = {
                "recall": total(mine, "recallSum") / q,
                "low": diffs[low],
                "lowCp": low,
                "below": sum(d < -0.01 for d in diffs.values()),
                "short": int(total(mine, "shortOfTen")),
                "eligible": int(total([r for r in mine if int(r["allowed"]) >= 10], "queries")),
                "scans": total(mine, "scans") / q,
                "distances": total(mine, "distances") / q if "distances" in mine[0] else None,
                "diffs": diffs,
            }
    return out


def churn(folders):
    out = {}
    for folder in folders:
        (results,) = pathlib.Path(folder).rglob("results.tsv")
        here = results.parent
        text = (here / "result.txt").read_text()
        seed = re.search(r"OPTIONS .*seed=(\d+),", text).group(1)
        run = {
            "commit": re.search(r"RUN .*commit=([0-9a-f]+)", text).group(1),
            "lanes": re.search(r"RUN .*lanes=(\d+)", text).group(1),
            "sha": re.search(r"SHAPE name=a10k .*runbookSha256=([0-9a-f]+)", text).group(1),
            "status": re.search(r"SUMMARY status=(\w+) failures=(\d+)", text).groups(),
        }
        with results.open() as f:
            for r in csv.DictReader(f, delimiter="\t"):
                out[(seed, r["variant"])] = dict(r, **run)
        unreached, cross = defaultdict(dict), defaultdict(dict)
        with (here / "graph.tsv").open() as f:
            for r in csv.DictReader(f, delimiter="\t"):
                unreached[r["variant"]][int(r["checkpoint"])] = int(r["unreached"])
                cross[r["variant"]][int(r["checkpoint"])] = r["crossClusterShare"]
        for variant, cps in unreached.items():
            assert sorted(cps) == list(range(16)), (seed, variant, sorted(cps))
            out[(seed, variant)].update(unreached=max(cps.values()), above=sum(v > 10 for v in cps.values()), cross=cross[variant][15])
    assert sorted({s for s, _ in out}) == list(SEEDS), sorted(out)
    return out


def yes(flag):
    return "yes" if flag else "no"


def table(head, rows):
    return "\n".join(["| " + " | ".join(head) + " |", "|" + "---|" * len(head)] + ["| " + " | ".join(str(x) for x in r) + " |" for r in rows])


def main():
    old_folder, main_folder, new_folder, *churn_folders = sys.argv[1:]
    old, _ = load_filter(old_folder, "s18.tsv")
    base, base_results = load_filter(main_folder, "s18.tsv")
    new, new_results = load_filter(new_folder, "s22.tsv")
    long = churn(churn_folders)

    print("== S18 on main against S18 on the fix of #220 ==\n")
    n, d = compare(old, base, ("graph-a10", "rebuild"))
    print(f"{n} lines (checkpoint, arm, pair of clusters) compared over all their columns, {d} differ")
    n, d = compare(base, new, ("graph-a10", "rebuild"))
    print(f"S22 run against S18 on main, arms graph-a10 and rebuild: {n} lines, {d} differ")
    for seed in SEEDS:
        for name, res in (("S18 on main", base_results), ("S22 run", new_results)):
            line = " ".join(res[seed])
            got = {k: re.search(k + r"=(\S+)", line).group(1) for k in ("lanes", "runbookSha256", "violations", "recallChurnMean", "recallFinal")}
            got["runbookSha256"] = got["runbookSha256"][:12]
            print(f"replay, {name}, seed {seed}: " + " ".join(f"{k}={v}" for k, v in got.items()))
    print()
    f = filtered(base)
    print(table(["Seed", "recall@10: `graph-a10` / `rebuild`", "Lowest difference (checkpoint)", "Checkpoints below -0.01, of 16", "Share ending in a scan"],
                [[s, f"{f[(s, 'graph-a10')]['recall']:.4f} / {f[(s, 'rebuild')]['recall']:.4f}", f"{f[(s, 'graph-a10')]['low']:+.4f} ({f[(s, 'graph-a10')]['lowCp']})",
                  f[(s, "graph-a10")]["below"], f"{f[(s, 'graph-a10')]['scans']:.3f} / {f[(s, 'rebuild')]['scans']:.3f}"] for s in SEEDS]))

    q = filtered(new)
    verdict = {}
    print("\n== S22, bar 1: the rule of S18 ==\n")
    rows = []
    for arm in (JUDGED, *REPORTED):
        for s in SEEDS:
            g, b = q[(s, arm)], q[(s, "rebuild")]
            holds = g["below"] == 0 and g["short"] == 0
            verdict[(arm, s, 1)] = holds
            rows.append([f"`{arm}`", s, f"{g['recall']:.4f} / {b['recall']:.4f}", f"{g['low']:+.4f} ({g['lowCp']})", g["below"],
                         f"{g['short']:,} of {g['eligible']:,}", f"{g['scans']:.3f} / {b['scans']:.3f}", yes(holds)])
    print(table(["Arm", "Seed", "recall@10: arm / `rebuild`", "Lowest difference, arm minus `rebuild` (checkpoint; at least -0.01)", "Checkpoints below -0.01, of 16",
                 "Searches with fewer than 10 hits", "Share ending in a scan: arm / `rebuild`", "Holds"], rows))

    print("\n== S22, bar 2: the bar of S6 ==\n")
    rows = []
    for arm in (JUDGED, *REPORTED):
        for s in SEEDS:
            g, b = long[(s, arm)], long[(s, "rebuild")]
            mean = float(g["recallChurnMean"]) - float(b["recallChurnMean"])
            final = float(g["recallFinal"]) - float(b["recallFinal"])
            holds = round(mean, 4) >= -0.005 and round(final, 4) >= -0.01 and g["unreached"] <= 10 and g["violations"] == "0"
            verdict[(arm, s, 2)] = holds
            rows.append([f"`{arm}`", s, f"{g['recallChurnMean']} / {b['recallChurnMean']}", f"{mean:+.4f}", f"{g['recallFinal']} / {b['recallFinal']}", f"{final:+.4f}",
                         f"{g['unreached']:,} / {b['unreached']:,}", g["above"], g["violations"], yes(holds)])
    print(table(["Arm", "Seed", "`recallChurnMean`: arm / `rebuild`", "Difference (at least -0.005)", "`recallFinal`: arm / `rebuild`", "Difference (at least -0.01)",
                 "Most unreached rows at any checkpoint: arm (at most 10) / `rebuild`", "Checkpoints above 10", "Violations", "Holds"], rows))

    print("\n== S22, bars 3 and 4: cost against graph-a10 ==\n")
    rows = []
    for arm in (JUDGED, "graph-a10-out1"):
        for s in SEEDS:
            writes = float(long[(s, arm)]["distancesPerRowWritten"]) / float(long[(s, "graph-a10")]["distancesPerRowWritten"])
            reads = q[(s, arm)]["distances"] / q[(s, "graph-a10")]["distances"]
            verdict[(arm, s, 3)] = writes <= 1.25
            verdict[(arm, s, 4)] = reads <= 1.1
            rows.append([f"`{arm}`", s, f"{long[(s, arm)]['distancesPerRowWritten']} / {long[(s, 'graph-a10')]['distancesPerRowWritten']}", f"{writes:.3f}", yes(writes <= 1.25),
                         f"{q[(s, arm)]['distances']:.0f} / {q[(s, 'graph-a10')]['distances']:.0f}", f"{reads:.3f}", yes(reads <= 1.1)])
    print(table(["Arm", "Seed", "Distances per row written: arm / `graph-a10`", "Ratio (at most 1.25)", "Holds", "Distances per filtered search: arm / `graph-a10`",
                 "Ratio (at most 1.1)", "Holds"], rows))

    print("\n== reported: all variants of the long churn ==\n")
    rows = []
    for arm in ARMS:
        for s in SEEDS:
            g = long[(s, arm)]
            rows.append([f"`{arm}`", s, g["distancesPerSearch"], g["distancesPerRowWritten"], g["bytesHeldPerRow"], g["cross"], g["unreached"], g["lanes"]])
    print(table(["Arm", "Seed", "Distances per unfiltered search", "Distances per row written", "Bytes held per row", "Share of edges between clusters, checkpoint 15",
                 "Most unreached rows", "Vector lanes of the runner"], rows))
    print("\n== reported: filtered queries, all arms ==\n")
    print(table(["Arm", "Seed", "recall@10", "Share ending in a scan", "Distances per filtered search"],
                [[f"`{a}`", s, f"{q[(s, a)]['recall']:.4f}", f"{q[(s, a)]['scans']:.3f}", f"{q[(s, a)]['distances']:.0f}"] for a in ARMS for s in SEEDS]))

    print("\n== replay against the runs of S6 (library of 7ab31fd) ==\n")
    for s in SEEDS:
        for arm in ("graph-a10", "rebuild"):
            now = (long[(s, arm)]["recallChurnMean"], long[(s, arm)]["recallFinal"])
            print(f"seed {s} {arm}: recallChurnMean, recallFinal now {now[0]}, {now[1]}; S6 {S6[s][arm][0]}, {S6[s][arm][1]}; same={yes(now == S6[s][arm])}")
        print(f"seed {s}: commit={long[(s, JUDGED)]['commit'][:7]} runbookSha256={long[(s, JUDGED)]['sha'][:12]} status={long[(s, JUDGED)]['status']}")

    print("\n== verdict ==\n")
    for arm in (JUDGED, *REPORTED):
        bars = [1, 2] if arm == "graph-a10" else [1, 2, 3, 4]
        for b in bars:
            print(f"{arm} bar {b}: " + " ".join(f"seed {s}={yes(verdict[(arm, s, b)])}" for s in SEEDS))
    passed = all(verdict[(JUDGED, s, b)] for s in SEEDS for b in (1, 2, 3, 4))
    print(f"S22 ({JUDGED}) {'passed' if passed else 'failed'}")

    print("\n== recall@10 of the filtered queries per checkpoint, arm minus rebuild ==\n")
    print("seed checkpoint " + " ".join((JUDGED, *REPORTED)))
    for s in SEEDS:
        for c in range(16):
            print(f"{s} {c} " + " ".join(f"{q[(s, a)]['diffs'][c]:+.4f}" for a in (JUDGED, *REPORTED)))


if __name__ == "__main__":
    main()
