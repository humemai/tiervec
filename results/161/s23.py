"""Tables and verdict of screen S23 (issue #161) from the result files of its run.

Usage, from the root of the repository:
    uv run --no-project python results/161/s23.py results/screen/<run id> > results/161/s23.txt

The folder holds one folder per size, seed, and arm, outside-confirm-<rows>-seed-<seed>-<arm>, with result.txt, checkpoints.tsv, and
filter.tsv.gz. A cell (size and seed) without all three arms counts as not run.
"""

import csv
import gzip
import pathlib
import re
import sys
from collections import Counter

SIZES = (10000, 30000, 100000)
SEEDS = (1, 2, 3)
JUDGED, A10, REBUILD = "graph-a10-out", "graph-a10", "rebuild"
ARMS = (JUDGED, A10, REBUILD)
ENDS = ("budget", "short", "drained", "full")
SCANS = ("budget", "short")


def load(folder):
    result = (folder / "result.txt").read_text().splitlines()
    assert result[-1] == "SUMMARY status=OK", f"{folder}: the run did not finish"
    lines = {x.split(" ", 1)[0]: x.split(" ", 1)[1] for x in result if " " in x}
    pairs = {k: dict(re.findall(r"(\w+)=(\S+)", v)) for k, v in lines.items()}
    with (folder / "checkpoints.tsv").open() as f:
        checkpoints = list(csv.DictReader(f, delimiter="\t"))
    search = {}
    with gzip.open(folder / "filter.tsv.gz", "rt") as f:
        for r in csv.DictReader(f, delimiter="\t"):
            key = (int(r["checkpoint"]), int(r["from"]), int(r["to"]), int(r["query"]))
            assert key not in search
            allowed, good = int(r["allowed"]), int(r["good"])
            search[key] = {
                "allowed": allowed,
                "recall": good / min(10, allowed),
                "hits": int(r["hits"]),
                "end": r["end"],
                "visited": int(r["visited"]),
                "collected": int(r["collected"]),
                "distances": int(r["distances"]),
            }
    assert len(checkpoints) == 16 and sorted({k[0] for k in search}) == list(range(16)), f"{folder}: checkpoints"
    return {"lines": pairs, "data": lines["DATA"], "checkpoints": checkpoints, "search": search}


def mean(values):
    values = list(values)
    return sum(values) / len(values) if values else float("nan")


def figures(run):
    s = run["search"].values()
    r = run["lines"]["REPLAY"]
    by_cp = [mean(v["recall"] for k, v in run["search"].items() if k[0] == c) for c in range(16)]
    return {
        "recall": mean(v["recall"] for v in s),
        "byCp": by_cp,
        "short10": sum(v["allowed"] >= 10 and v["hits"] < 10 for v in s),
        "eligible": sum(v["allowed"] >= 10 for v in s),
        "searches": len(s),
        "scanShare": mean(v["end"] in SCANS for v in s),
        "distances": mean(v["distances"] for v in s),
        "churn": float(r["recallChurnMean"]),
        "final": float(r["recallFinal"]),
        "violations": int(r["violations"]),
        "unreached": max(int(c["unreached"]) for c in run["checkpoints"]),
        "above10": sum(int(c["unreached"]) > 10 for c in run["checkpoints"]),
        "perWrite": int(r["writeDistances"]) / int(r["added"]),
        "perSearch": int(r["searchDistances"]) / int(r["checkpointSearches"]),
        "bytes": int(r["bytesHeld"]) / int(r["liveRows"]),
        "cross": float(run["checkpoints"][-1]["crossClusterShare"]),
        "lanes": run["lines"]["OUTSIDE-CONFIRM"]["lanes"],
    }


def yes(b):
    return "yes" if b else "no"


def table(header, rows):
    print("| " + " | ".join(header) + " |")
    print("|" + "---|" * len(header))
    for row in rows:
        print("| " + " | ".join(str(x) for x in row) + " |")
    print()


def main():
    root = pathlib.Path(sys.argv[1])
    runs, missing = {}, []
    for n in SIZES:
        for seed in SEEDS:
            have = {}
            for arm in ARMS:
                folder = root / f"outside-confirm-{n}-seed-{seed}-{arm}"
                if (folder / "filter.tsv.gz").exists() and (folder / "checkpoints.tsv").exists():
                    have[arm] = load(folder)
                else:
                    missing.append(folder.name)
            if len(have) == 3:
                runs[(n, seed)] = have
    cells = sorted(runs)
    print(f"cells run: {len(cells)} of {len(SIZES) * len(SEEDS)}; folders missing: {', '.join(missing) or 'none'}\n")

    print("== data and replays ==\n")
    data = set()
    for c in cells:
        shas = {runs[c][a]["lines"]["RUNBOOK"]["sha256"] for a in ARMS}
        assert len(shas) == 1, f"{c}: the arms replayed different runbooks"
        keys = {a: set(runs[c][a]["search"]) for a in ARMS}
        assert keys[JUDGED] == keys[A10] == keys[REBUILD], c
        assert all(runs[c][a]["search"][k]["allowed"] == runs[c][JUDGED]["search"][k]["allowed"] for a in ARMS for k in keys[a]), c
        data |= {re.search(r"poolSha256=(\w+)", runs[c][a]["data"]).group(1) for a in ARMS}
        d = runs[c][JUDGED]
        lanes = ", ".join(f"{a} {runs[c][a]['lines']['OUTSIDE-CONFIRM']['lanes']}" for a in ARMS)
        print(f"{c[0]} rows seed {c[1]}: runbookSha256={shas.pop()[:12]} intrinsicDimension={d['lines']['ANSWERS']['intrinsicDimension']} "
              f"contrast10={d['lines']['ANSWERS']['contrast10']} lanes: {lanes}")
    assert len(data) == 1, "the runs did not use one pool"
    first = runs[cells[0]][JUDGED]["lines"]["DATA"]
    print("pool: " + " ".join(f"{k}={first[k]}" for k in ("count", "rowsRead", "duplicatesDropped", "shards", "clusterSizes", "kmeansRounds",
                                                           "labelsChangedInTheLastRound", "poolSha256")) + "\n")
    fig = {c: {a: figures(runs[c][a]) for a in ARMS} for c in cells}

    holds = {}
    for judged in (JUDGED, A10):
        print(f"== bar 1, filtered recall: {judged} ==\n")
        rows = []
        for c in cells:
            f, b = fig[c][judged], fig[c][REBUILD]
            diff = [x - y for x, y in zip(f["byCp"], b["byCp"])]
            low = min(range(16), key=lambda i: diff[i])
            ok = diff[low] >= -0.01 and f["short10"] == 0
            holds[(judged, c, 1)] = ok
            rows.append((c[0], c[1], f"{f['recall']:.4f} / {b['recall']:.4f}", f"{diff[low]:+.4f} ({low})", sum(d < -0.01 for d in diff),
                         f"{f['short10']} of {f['eligible']:,}", yes(ok)))
        table(("Rows", "Seed", "Filtered recall@10: arm / `rebuild`", "Lowest difference at a checkpoint (checkpoint; at least -0.01)",
               "Checkpoints below -0.01, of 16", "Searches with fewer than 10 hits", "Holds"), rows)

        print(f"== bar 2, churn: {judged} ==\n")
        rows = []
        for c in cells:
            f, b = fig[c][judged], fig[c][REBUILD]
            dm, dl = f["churn"] - b["churn"], f["final"] - b["final"]
            ok = dm >= -0.005 - 1e-9 and dl >= -0.01 - 1e-9 and f["unreached"] <= 10 and f["violations"] == 0
            holds[(judged, c, 2)] = ok
            rows.append((c[0], c[1], f"{f['churn']:.4f} / {b['churn']:.4f}", f"{dm:+.4f}", f"{f['final']:.4f} / {b['final']:.4f}", f"{dl:+.4f}",
                         f"{f['unreached']:,} / {b['unreached']:,}", f["above10"], f["violations"], yes(ok)))
        table(("Rows", "Seed", "`recallChurnMean`: arm / `rebuild`", "Difference (at least -0.005)", "`recallFinal`: arm / `rebuild`",
               "Difference (at least -0.01)", "Most unreached rows: arm (at most 10) / `rebuild`", "Checkpoints above 10", "Violations", "Holds"), rows)

    print("== bar 3, write cost, and bar 4, filtered search cost: graph-a10-out ==\n")
    rows = []
    for c in cells:
        f, a, b = (fig[c][x] for x in ARMS)
        w, s4, sa = f["perWrite"] / a["perWrite"], f["distances"] / b["distances"], f["distances"] / a["distances"]
        holds[(JUDGED, c, 3)], holds[(JUDGED, c, 4)] = w <= 1.25, s4 <= 1.1
        rows.append((c[0], c[1], f"{f['perWrite']:.1f} / {a['perWrite']:.1f}", f"{w:.3f}", yes(w <= 1.25),
                     f"{f['distances']:.0f} / {b['distances']:.0f}", f"{s4:.3f}", yes(s4 <= 1.1), f"{sa:.3f}"))
    table(("Rows", "Seed", "Distances per row written: arm / `graph-a10`", "Ratio (at most 1.25)", "Holds",
           "Distances per filtered search: arm / `rebuild`", "Ratio (at most 1.1)", "Holds", "Not judged: times `graph-a10`"), rows)

    print("== verdict ==\n")
    rows = [(c[0], c[1], *(yes(holds[(JUDGED, c, i)]) for i in (1, 2, 3, 4)),
             yes(holds[(A10, c, 1)] and holds[(A10, c, 2)])) for c in cells]
    table(("Rows", "Seed", "Bar 1", "Bar 2", "Bar 3", "Bar 4", "`graph-a10` holds bars 1 and 2"), rows)
    passed = len(cells) == 9 and all(holds[(JUDGED, c, i)] for c in cells for i in (1, 2, 3, 4))
    print(f"S23 (graph-a10-out) {'passed' if passed else 'failed'}\n")

    print("== summary: per size, over seeds 1 to 3 ==\n")
    rows = []
    for n in SIZES:
        mine = [c for c in cells if c[0] == n]
        if not mine:
            continue

        def rng(values, fmt):
            lo, hi = format(min(values), fmt), format(max(values), fmt)
            return lo if lo == hi else f"{lo} to {hi}"

        low = min(min(x - y for x, y in zip(fig[c][JUDGED]["byCp"], fig[c][REBUILD]["byCp"])) for c in mine)
        low10 = min(min(x - y for x, y in zip(fig[c][A10]["byCp"], fig[c][REBUILD]["byCp"])) for c in mine)
        rows.append((n, f"{low:+.4f}", sum(fig[c][JUDGED]["short10"] for c in mine),
                     rng([fig[c][JUDGED]["churn"] - fig[c][REBUILD]["churn"] for c in mine], "+.4f"),
                     rng([fig[c][JUDGED]["final"] - fig[c][REBUILD]["final"] for c in mine], "+.4f"),
                     max(fig[c][JUDGED]["unreached"] for c in mine), rng([fig[c][JUDGED]["perWrite"] / fig[c][A10]["perWrite"] for c in mine], ".3f"),
                     rng([fig[c][JUDGED]["distances"] / fig[c][REBUILD]["distances"] for c in mine], ".3f"),
                     rng([fig[c][JUDGED]["distances"] / fig[c][A10]["distances"] for c in mine], ".3f"),
                     f"{low10:+.4f}", max(fig[c][A10]["unreached"] for c in mine)))
    table(("Rows", "Bar 1: lowest filtered recall difference to `rebuild` at any checkpoint (at least -0.01)", "Bar 1: searches with fewer than 10 hits",
           "Bar 2: `recallChurnMean` difference (at least -0.005)", "Bar 2: `recallFinal` difference (at least -0.01)",
           "Bar 2: most unreached rows (at most 10)", "Bar 3: distances per row written, times `graph-a10` (at most 1.25)",
           "Bar 4: distances per filtered search, times `rebuild` (at most 1.1)", "Not judged: the same, times `graph-a10`",
           "`graph-a10`: lowest filtered recall difference", "`graph-a10`: most unreached rows"), rows)

    print("== reported: per size and arm, over seeds ==\n")
    rows = []
    for n in SIZES:
        mine = [c for c in cells if c[0] == n]
        if not mine:
            continue
        for a in ARMS:
            def span(k, fmt):
                v = [fig[c][a][k] for c in mine]
                lo, hi = format(min(v), fmt), format(max(v), fmt)
                return lo if lo == hi else f"{lo} to {hi}"
            rows.append((n, f"`{a}`", span("recall", ".4f"), span("scanShare", ".3f"), span("distances", ",.0f"), span("churn", ".4f"),
                         span("perSearch", ",.0f"), span("perWrite", ",.0f"), span("bytes", ",.0f"), span("unreached", ",d"), span("cross", ".4f")))
    table(("Rows", "Arm", "Filtered recall@10", "Share of filtered searches that end in a scan", "Distances per filtered search",
           "`recallChurnMean`", "Distances per unfiltered search", "Distances per row written (`rebuild`: not a live graph)",
           "Bytes held per row", "Most unreached rows", "Share of edges between clusters, checkpoint 15"), rows)

    def pooled(n, a):
        return [(c, k, v) for c in cells if c[0] == n for k, v in runs[c][a]["search"].items()]

    sizes = [n for n in SIZES if any(c[0] == n for c in cells)]
    print("== counters: how the walk of a filtered search ends, per size and arm, seeds pooled ==\n")
    rows = []
    for n in sizes:
        for a in ARMS:
            all_ = pooled(n, a)
            for e in ENDS:
                mine = [v for _, _, v in all_ if v["end"] == e]
                if not mine:
                    rows.append((n, f"`{a}`", f"`{e}`", "0.000", "-", "-", "-", "-"))
                    continue
                rows.append((n, f"`{a}`", f"`{e}`", f"{len(mine) / len(all_):.3f}", f"{mean(v['recall'] for v in mine):.4f}",
                             f"{mean(v['visited'] for v in mine):,.0f}", f"{mean(v['collected'] for v in mine):.1f}",
                             f"{mean(v['distances'] for v in mine):,.0f}"))
    table(("Rows", "Arm", "End", "Share of searches", "Recall@10 of the answers", "Nodes the walk visited, mean",
           "Results the walk held at its end, mean", "Distances per search, mean"), rows)

    print("== counters: where the distances go, per size and arm (a scan computes one distance per allowed row) ==\n")
    rows = []
    for n in sizes:
        for a in ARMS:
            all_ = pooled(n, a)
            scan = mean(v["allowed"] if v["end"] in SCANS else 0 for _, _, v in all_)
            total = mean(v["distances"] for _, _, v in all_)
            rows.append((n, f"`{a}`", f"{total:,.0f}", f"{total - scan:,.0f}", f"{scan:,.0f}"))
    table(("Rows", "Arm", "Distances per filtered search", "In the walk (with the descent)", "In scans"), rows)

    print("== counters: the walks that the budget stopped, by the results that they held ==\n")
    rows = []
    for n in sizes:
        for a in ARMS:
            mine = [v for _, _, v in pooled(n, a) if v["end"] == "budget"]
            held = Counter("0" if v["collected"] == 0 else "1 to 9" if v["collected"] < 10 else "10 to 99" if v["collected"] < 100 else "100"
                           for v in mine)
            rows.append((n, f"`{a}`", f"{len(mine):,}", *(f"{held[k] / len(mine):.3f}" if mine else "-" for k in ("0", "1 to 9", "10 to 99", "100"))))
    table(("Rows", "Arm", "Walks stopped by the budget", "Share holding 0", "1 to 9", "10 to 99", "100"), rows)

    for other in (A10, REBUILD):
        print(f"== counters: the same search in {other} and in graph-a10-out, per size, seeds pooled ==\n")
        rows = []
        for n in sizes:
            all_ = pooled(n, other)
            pair = Counter()
            for c, k, v in all_:
                pair[(v["end"], runs[c][JUDGED]["search"][k]["end"])] += 1
            for e in ENDS:
                total = sum(pair[(e, x)] for x in ENDS)
                rows.append((n, f"`{e}`", f"{total:,}", *(f"{pair[(e, x)]:,}" for x in ENDS)))
        table(("Rows", f"End in `{other}`", "Searches", *(f"`graph-a10-out`: `{e}`" for e in ENDS)), rows)

        print(f"== counters: filtered recall and distances, graph-a10-out minus {other}, split by who answered ==\n")
        rows = []
        for n in sizes:
            all_ = pooled(n, other)
            groups = {}
            for c, k, v in all_:
                o = runs[c][JUDGED]["search"][k]
                group = (v["end"] in SCANS, o["end"] in SCANS)
                groups.setdefault(group, []).append((v, o))
            for group, name in (((False, False), "both walk"), ((False, True), f"`{other}` walks, the arm scans"),
                                ((True, False), f"`{other}` scans, the arm walks"), ((True, True), "both scan")):
                g = groups.get(group, [])
                if not g:
                    rows.append((n, name, "0.000", "-", "-", "+0.0000", "+0"))
                    continue
                dr = sum(o["recall"] - v["recall"] for v, o in g) / len(all_)
                dd = sum(o["distances"] - v["distances"] for v, o in g) / len(all_)
                rows.append((n, name, f"{len(g) / len(all_):.3f}", f"{mean(v['recall'] for v, _ in g):.4f}",
                             f"{mean(o['recall'] for _, o in g):.4f}", f"{dr:+.4f}", f"{dd:+,.0f}"))
        table(("Rows", "Group", "Share of searches", f"Recall@10 in `{other}`", "Recall@10 in `graph-a10-out`",
               "Part of the recall difference over all searches", "Part of the difference in distances per search"), rows)

    print("== counters: the searches that end in `full` in graph-a10, by how graph-a10-out ends them ==\n")
    rows = []
    for n in sizes:
        group = {"budget": [], "full": []}
        for c in cells:
            if c[0] != n:
                continue
            # the visit budget of the cell is about the fewest nodes that a walk stopped by it visited
            budget = min(v["visited"] for v in runs[c][A10]["search"].values() if v["end"] == "budget")
            for k, v in runs[c][A10]["search"].items():
                o = runs[c][JUDGED]["search"][k]
                if v["end"] == "full":
                    group[o["end"]].append((v["visited"], budget))
        for end in ("budget", "full"):
            g = group[end]
            rows.append((n, f"`{end}`", f"{len(g):,}", f"{mean(x for x, _ in g):,.0f}", f"{mean(x >= 0.9 * b for x, b in g):.3f}"))
    table(("Rows", "End in `graph-a10-out`", "Searches that end in `full` in `graph-a10`", "Nodes that `graph-a10` visited, mean",
           "Share that visited at least 0.9 of the budget"), rows)

    print("== recall@10 of the filtered searches per checkpoint, arm minus rebuild ==\n")
    print("rows seed checkpoint graph-a10-out graph-a10")
    for c in cells:
        for i in range(16):
            print(c[0], c[1], i, *(f"{fig[c][a]['byCp'][i] - fig[c][REBUILD]['byCp'][i]:+.4f}" for a in (JUDGED, A10)))
    print()
    print("== unreached rows per checkpoint ==\n")
    print("rows seed checkpoint graph-a10-out graph-a10 rebuild")
    for c in cells:
        for i in range(16):
            print(c[0], c[1], i, *(runs[c][a]["checkpoints"][i]["unreached"] for a in ARMS))


if __name__ == "__main__":
    main()
