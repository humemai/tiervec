"""Read the files of the trace of lost rows (docs/SCREEN-IDEAS.md, "Which operation cuts a lost row off", issue #161).

From the root of the repository:

    uv run --no-project python results/161/lost_ways.py <run id> > results/161/lost_ways.txt

It first checks that each seed repeats the earlier runs of graph-a10 and rebuild, and stops when one does not. Then it prints the tables that
answer the four questions registered on the issue, in Markdown.
"""

import csv
import gzip
import re
import statistics
import sys
from collections import Counter, defaultdict
from pathlib import Path

SCREEN = Path("results/screen")
EARLIER_TRACE = "46205112393"
LONG_CHURN = {1: "46123693234", 2: "46123694997", 3: "46123696956"}
SEEDS = (1, 2, 3)


def table(head, rows):
    out = ["| " + " | ".join(head) + " |", "|" + "---|" * len(head)]
    out += ["| " + " | ".join(str(c) for c in r) + " |" for r in rows]
    return "\n".join(out)


def share(part, whole):
    return "-" if whole == 0 else f"{100 * part / whole:.1f}%"


def count_share(part, whole):
    return f"{part:,} ({share(part, whole)})"


def read(run, seed):
    folder = SCREEN / run / f"lost-ways-results-seed-{seed}"
    with gzip.open(folder / "rows.tsv.gz", "rt") as f:
        rows = list(csv.DictReader(f, delimiter="\t"))
    with open(folder / "cuts.tsv") as f:
        cuts = list(csv.DictReader(f, delimiter="\t"))
    stats = defaultdict(lambda: defaultdict(list))
    with open(folder / "stats.tsv") as f:
        for r in csv.DictReader(f, delimiter="\t"):
            stats[int(r["checkpoint"])][r["key"]].append(r["value"])
    result = (folder / "result.txt").read_text()
    return rows, cuts, stats, result


def one(stats, c, key):
    values = stats[c][key]
    assert len(values) == 1, (c, key, len(values))
    return values[0]


def total(stats, c, key):
    return sum(int(v) for v in stats[c][key])


def field(text, name):
    return re.search(name + r"=(\S+)", text).group(1)


def checks(seed, rows, stats, result):
    earlier = (SCREEN / EARLIER_TRACE / f"connectivity-results-seed-{seed}" / "result.txt").read_text()
    long_churn = SCREEN / LONG_CHURN[seed] / "screen-results"
    lines = (long_churn / "result.txt").read_text()
    with open(long_churn / "graph.tsv") as f:
        graph = {(r["variant"], int(r["checkpoint"])): int(r["unreached"]) for r in csv.DictReader(f, delimiter="\t")}
    points = sorted(stats)
    assert points == list(range(16)), points
    for name in ("runbookSha256", "recallChurnMean", "recallFinal"):
        assert field(result, name) == field(earlier, name), (seed, name)
    assert field(result, "violations") == "0"
    unreached_before = [int(x) for x in re.findall(r"CHECKPOINT n=\d+ unreached=(\d+)", earlier)]
    assert [int(one(stats, c, "unreached")) for c in points] == unreached_before, (seed, "unreached of graph-a10")
    gap = 0.0
    for c in points:
        assert int(one(stats, c, "unreached")) == graph[("graph-a10", c)]
        assert int(one(stats, c, "rebuildUnreached")) == graph[("rebuild", c)], (seed, c, "unreached of rebuild")
        n = total(stats, c, "truthLost") + total(stats, c, "truthReached")
        assert n == 1000, (seed, c, n)
        for variant, suffix in (("graph-a10", "Found"), ("rebuild", "FoundByRebuild")):
            found = total(stats, c, "truthLost" + suffix) + total(stats, c, "truthReached" + suffix)
            recorded = re.search(rf"CHECKPOINT shape=a10k variant={variant} n={c} recall=([0-9.]+)", lines).group(1)
            # the trace counts row ids; the benchmark also counts a row that ties the tenth one
            gap = max(gap, abs(found / n - float(recorded)))
            assert gap <= 0.0021, (seed, c, variant, found / n, recorded)
        assert sum(1 for r in rows if int(r["checkpoint"]) == c) == int(one(stats, c, "unreached"))
    return [
        seed,
        field(result, "recallChurnMean") + " / " + field(result, "recallFinal"),
        f"{sum(unreached_before):,}",
        f"{max(unreached_before):,}",
        max(int(one(stats, c, "rebuildUnreached")) for c in points),
        sum(int(one(stats, c, "indegMismatch")) for c in points),
        field(result, "listsHoldingRemoved"),
        f"{int(field(result, 'slotsReused')):,}",
        field(result, "reusedWhileReached"),
        f"{gap:.3f}",
    ]


def by_kind(title, data, key):
    kinds = Counter()
    for seed in SEEDS:
        kinds.update(key(r) for r in data[seed][0])
    rows = []
    for kind, _ in kinds.most_common():
        row = [f"`{kind}`"]
        for seed in SEEDS:
            lost = data[seed][0]
            row.append(count_share(sum(1 for r in lost if key(r) == kind), len(lost)))
        rows.append(row)
    rows.append(["all"] + [f"{len(data[s][0]):,}" for s in SEEDS])
    return table([title, "Seed 1", "Seed 2", "Seed 3"], rows)


def main():
    run = sys.argv[1]
    data = {seed: read(run, seed) for seed in SEEDS}
    print(f"# The trace of lost rows, run {run}\n")
    print("## Checks: each seed repeats the earlier runs\n")
    print("Runbook SHA-256, recall, and the unreached rows of `graph-a10` and `rebuild` at all 16 checkpoints equal the earlier runs.\n")
    print(table(
        ["Seed", "`recallChurnMean` / `recallFinal`", "Lost rows, all checkpoints", "Most at a checkpoint", "Most in a rebuild",
         "In-degree counts that differ", "List entries to removed rows after `consolidate()`", "Node numbers used again", "Of them while reached",
         "Largest gap of a checkpoint recall counted by row id"],
        [checks(seed, data[seed][0], data[seed][2], data[seed][3]) for seed in SEEDS]))

    print("\n## Question 1: which operation cuts the last way in\n")
    print("Lost rows (row and checkpoint) by the operation that last made them unreached.\n")
    print(by_kind("Operation", data, lambda r: r["cause"]))
    print("\nThe same with each row that was born unreached counted under the operation that cut off the rows it chose.\n")
    print(by_kind("Operation", data, lambda r: r["inherit"] if r["cause"] == "born" else r["cause"]))
    print("\nRows born unreached, by the operation that cut off the rows they chose.\n")
    born = {s: ([r for r in data[s][0] if r["cause"] == "born"],) for s in SEEDS}
    print(by_kind("Born unreached, after", born, lambda r: r["inherit"]))

    print("\nEvery operation that cut live rows off, from the load to the end (`cuts.tsv`).\n")
    rows = []
    operations = sorted({c["operation"] for s in SEEDS for c in data[s][1]})
    for op in operations:
        for seed in SEEDS:
            cuts = [c for c in data[seed][1] if c["operation"] == op]
            whole = sum(int(c["cut"]) for c in data[seed][1])
            sizes = [int(c["cut"]) for c in cuts]
            rows.append([f"`{op}`", seed, f"{len(cuts):,}", count_share(sum(sizes), whole), f"{max(sizes, default=0):,}",
                         share(sum(x for x in sizes if x >= 100), sum(sizes))])
    print(table(["Operation", "Seed", "Calls that cut rows off", "Rows cut off (share of all cuts)", "Most by one call",
                 "Share cut by calls that cut 100 rows or more"], rows))

    print("\nOne dropped edge: calls of an insert that cut rows off by changing one list (`insert-reverse-prune`, `insert-forced-link`).\n")
    rows = []
    for seed in SEEDS:
        cuts = [c for c in data[seed][1] if c["operation"] in ("insert-reverse-prune", "insert-forced-link")]
        for label, chosen in (("the target kept no incoming edge", [c for c in cuts if int(c["targetsWithoutInEdge"]) > 0]),
                              ("the target kept incoming edges", [c for c in cuts if int(c["targetsWithoutInEdge"]) == 0])):
            n = sum(int(c["cut"]) for c in chosen)
            dropped = sum(int(c["treeEdgesDropped"]) for c in chosen)
            cross = sum(int(c["crossDropped"]) for c in chosen)
            rows.append([seed, label, f"{len(chosen):,}", f"{n:,}", f"{cross:,} of {dropped:,}",
                         statistics.median_high([int(c["targetMostInEdges"]) for c in chosen]) if chosen else "-"])
    print(table(["Seed", "After the drop", "Calls", "Rows cut off", "Dropped edges of the walk between clusters",
                 "Median incoming edges left to the target"], rows))

    print("\nLost rows that no live list holds, by what took the last live listing away.\n")
    none = {s: ([r for r in data[s][0] if r["listedByNone"] == "1"],) for s in SEEDS}
    print(by_kind("Last live listing lost by", none, lambda r: r["lastListingLostBy"]))
    print()
    print(table(["Seed", "Lost rows that no live list holds", "Lost rows that live rows (all lost too) still list"],
                [[s, count_share(len(none[s][0]), len(data[s][0])), count_share(len(data[s][0]) - len(none[s][0]), len(data[s][0]))] for s in SEEDS]))

    print("\n## Question 2: what the rebuild has that the live graph lacks\n")
    print("The first edge on the rebuild's path to a lost row that goes from a row the live graph reaches to one it does not.\n")
    print(by_kind("The live graph", data, lambda r: r["frontier"]))
    rows = []
    for seed in SEEDS:
        with_edge = [r for r in data[seed][0] if r["frontierCross"] != "-"]
        edges = Counter((r["checkpoint"], r["frontierEdge"]) for r in with_edge)
        biggest = defaultdict(int)
        for (checkpoint, _), n in edges.items():
            biggest[checkpoint] += 1
        first = {}
        for r in with_edge:
            first.setdefault((r["checkpoint"], r["frontierEdge"]), r)
        distinct = list(first.values())
        rows.append([
            seed, f"{len(with_edge):,}", f"{len(edges):,}",
            share(sum(r["frontierCross"] == "1" for r in with_edge), len(with_edge)),
            share(sum(r["frontierCross"] == "1" for r in distinct), len(distinct)),
            share(sum(r["uFromLoad"] == "1" for r in distinct), len(distinct)),
            share(sum(r["vFromLoad"] == "1" for r in distinct), len(distinct)),
            share(sum(r["frontierNewer"] == "source" for r in distinct), len(distinct)),
        ])
    print()
    print(table(["Seed", "Lost rows with such an edge", "Distinct edges (per checkpoint)", "Rows whose edge is between clusters",
                 "Edges between clusters", "Edges whose source is from the load", "Edges whose target is from the load",
                 "Edges whose source is the newer row"], rows))
    print("\nThe distinct edges, by case.\n")
    distinct = {}
    for s in SEEDS:
        first = {}
        for r in data[s][0]:
            if r["frontierCross"] != "-":
                first.setdefault((r["checkpoint"], r["frontierEdge"]), r)
        distinct[s] = (list(first.values()),)
    print(by_kind("The live graph", distinct, lambda r: r["frontier"]))

    print("\nThe same from every row that the live graph reaches, not only along the path from the rebuild's entry: the first edge of the "
          "rebuild's shortest path from them to the lost row. This count was added after the first run.\n")
    print(by_kind("The live graph", data, lambda r: r["near"]))
    rows = []
    distinct = {}
    for seed in SEEDS:
        with_edge = [r for r in data[seed][0] if r["nearCross"] != "-"]
        first = {}
        for r in with_edge:
            first.setdefault((r["checkpoint"], r["nearEdge"]), r)
        d = list(first.values())
        distinct[seed] = (d,)
        live = [int(r["nearNewerClusterRowsLive"]) for r in d]
        again = [int(r["nearNewerClusterRowsRebuild"]) for r in d]
        rows.append([
            seed, f"{len(d):,}", share(sum(r["nearCross"] == "1" for r in with_edge), len(with_edge)),
            share(sum(r["nearCross"] == "1" for r in d), len(d)), share(sum(r["nearNewer"] == "source" for r in d), len(d)),
            f"{statistics.median_high(live):,}", share(sum(x < 200 for x in live), len(live)),
            f"{statistics.median_high(again):,}", share(sum(x < 200 for x in again), len(again)),
        ])
    print()
    print(table(["Seed", "Distinct edges (per checkpoint)", "Rows whose edge is between clusters", "Edges between clusters",
                 "Edges whose source is the newer row", "Rows of the newer end's cluster at its insert, live graph, median",
                 "Edges where that is under 200", "The same in the rebuild, median", "Edges where that is under 200"], rows))
    print("\nThe distinct edges, by case.\n")
    print(by_kind("The live graph", distinct, lambda r: r["near"]))

    print("\n## Question 3: embedding space and age\n")
    rows = []
    for seed in SEEDS:
        stats, result = data[seed][2], data[seed][3]
        n = [sum(total(stats, c, k) for c in stats) for k in
             ("nnLostRows", "nnLostRowsLostNeighbours", "nnReachedRows", "nnReachedRowsLostNeighbours", "partLost", "partLive")]
        lost, reached = n[1] / (10 * n[0]) if n[0] else 0, n[3] / (10 * n[2]) if n[2] else 0
        rows.append([seed, f"{n[4]:,} of {len(data[seed][0]):,}", f"{n[0]:,} / {n[2]:,}", share(n[1], 10 * n[0]), share(n[3], 10 * n[2]),
                     f"{lost / reached:.2f}" if reached else "-", share(n[4], n[5])])
    print("Clusters cut off in part only (between 1 row and 99% of the cluster lost): the lost rows among the 10 nearest live rows.\n")
    print(table(["Seed", "Lost rows in such clusters", "Rows sampled, lost / reached", "Lost among the neighbors of a lost row",
                 "Of a reached row", "Ratio", "Share of those clusters that is lost"], rows))
    rows = []
    for seed in SEEDS:
        stats, result = data[seed][2], data[seed][3]
        lost, reached = int(field(result, "medianLost")), int(field(result, "medianReached"))
        older = younger = counted = 0
        for c in stats:
            a, b = one(stats, c, "ageMedianLost"), one(stats, c, "ageMedianReached")
            if a != "-" and int(one(stats, c, "unreached")) > 10:
                counted += 1
                older += int(a) >= 1.5 * int(b)
                younger += int(a) <= int(b) * 2 / 3
        whole = data[seed][0]
        rows.append([seed, f"{lost:,}", f"{reached:,}", f"{lost / reached:.2f}", f"{older} / {younger} of {counted}",
                     share(sum(r["fromLoad"] == "1" for r in whole), len(whole)), share(sum(r["cause"] == "born" for r in whole), len(whole))])
    print("\nAge: writes (adds and deletes) since the row's last write, over all checkpoints.\n")
    print(table(["Seed", "Median age, lost", "Median age, reached", "Ratio",
                 "Checkpoints with more than 10 lost rows where lost are 1.5 times older / younger",
                 "Lost rows that are from the load", "Lost rows born unreached"], rows))
    print("\nLost rows by cluster, and how much of their cluster is lost with them.\n")
    rows = []
    for seed in SEEDS:
        whole = data[seed][0]
        rows.append([seed] + [count_share(sum(1 for r in whole if lo <= int(r["clusterLost"]) / int(r["clusterLive"]) < hi), len(whole))
                              for lo, hi in ((0.99, 2), (0.5, 0.99), (0.0, 0.5))])
    print(table(["Seed", "99% or more of the cluster lost", "50% to 99%", "below 50%"], rows))

    print("\n## Question 4: where a search for a lost row fails\n")
    print("A search with the row's own vector, `k` 10, `efSearch` 100, at every checkpoint.\n")
    rows = []
    for seed in SEEDS:
        whole, stats = data[seed][0], data[seed][2]
        failed = [r for r in whole if r["selfFound"] == "0"]
        outside = [r for r in failed if r["handoffReaches"] == "0"]
        rows.append([
            seed, share(sum(total(stats, c, "reachedSelfFound") for c in stats), sum(total(stats, c, "reachedSelfSearches") for c in stats)),
            count_share(len(whole) - len(failed), len(whole)), share(sum(r["rebuildFound"] == "1" for r in whole), len(whole)),
            f"{len(failed):,}", count_share(len(outside), len(failed)), count_share(len(failed) - len(outside), len(failed)),
            count_share(sum(r["upperReaches"] == "0" for r in outside), len(outside)),
        ])
    print(table(["Seed", "Reached rows found", "Lost rows found", "The same rows found in the rebuild", "Failed searches for lost rows",
                 "Layer 0 started where the row cannot be reached", "Started where it can, and missed it",
                 "Of the first: no upper-layer row reaches it"], rows))
    print()
    rows = []
    for seed in SEEDS:
        whole = data[seed][0]
        found = [r for r in whole if r["selfFound"] == "1"]
        rows.append([seed, share(sum(r["handoffReaches"] == "1" for r in whole), len(whole)),
                     share(sum(r["upperReaches"] == "1" for r in whole), len(whole)),
                     share(sum(r["handoffReaches"] == "1" for r in found), len(found))])
    print(table(["Seed", "Lost rows that the handoff of their own search reaches", "Lost rows that some upper-layer row reaches",
                 "Found lost rows whose handoff reaches them"], rows))
    print("\nThe 100 queries of each checkpoint: the true 10 nearest rows that are returned.\n")
    rows = []
    for seed in SEEDS:
        stats = data[seed][2]
        t = {k: sum(total(stats, c, k) for c in stats) for k in
             ("truthLost", "truthLostFound", "truthLostFoundByRebuild", "truthReached", "truthReachedFound", "truthReachedFoundByRebuild")}
        rows.append([seed, count_share(t["truthLost"], t["truthLost"] + t["truthReached"]), share(t["truthLostFound"], t["truthLost"]),
                     share(t["truthLostFoundByRebuild"], t["truthLost"]), share(t["truthReachedFound"], t["truthReached"]),
                     share(t["truthReachedFoundByRebuild"], t["truthReached"])])
    print(table(["Seed", "True neighbors that are lost rows", "Of them returned", "The same by the rebuild", "Of the reached ones returned",
                 "The same by the rebuild"], rows))

    print("\n## By checkpoint\n")
    rows = []
    for seed in SEEDS:
        whole, stats = data[seed][0], data[seed][2]
        for c in sorted(stats):
            lost = [r for r in whole if int(r["checkpoint"]) == c]
            if len(lost) <= 10:
                continue
            kinds = Counter(r["inherit"] if r["cause"] == "born" else r["cause"] for r in lost)
            top = ", ".join(f"`{k}` {share(v, len(lost))}" for k, v in kinds.most_common(3))
            rows.append([seed, c, f"{len(lost):,}", one(stats, c, "clusterLost"), top, share(sum(r["selfFound"] == "1" for r in lost), len(lost))])
    print(table(["Seed", "Checkpoint", "Lost rows", "Lost rows by cluster 0 to 7", "Operations, born rows counted with the cut",
                 "Lost rows found by their own vector"], rows))


if __name__ == "__main__":
    main()
