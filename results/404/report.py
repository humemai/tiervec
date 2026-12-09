"""The tables and the verdict of the IVF screen S32 (issue #404) from the run files of AgentMemory, and the bars of the rule posted on #404.

    uv run --no-project python results/404/report.py results/404 > results/404/analysis.txt

Every folder under the argument that holds a results.tsv, curve.tsv, and result.txt is one run of one shape; its data (generated or real) and
seed come from the OPTIONS and POOL lines of result.txt. The variants are those of java/src/bench/ivf-screen.variants:
hnsw-<code>-ef<n> and ivf-<code>-o<overlap>-p<n>, with the code fp32 or sq8. An arm is the IVF sweep of one code and one overlap, judged against
the graph sweep of the same code. The distances that decide are those of the segment: the distances per search minus the exact scan of the tail
(tailPerSearch), which the graph arm has and IVF has not. The totals are reported and not judged.
"""

import csv
import math
import re
import sys
from collections import defaultdict
from pathlib import Path

CODES = ("fp32", "sq8")
OVERLAPS = ("o1", "o2")
BUDGETS = (0.5, 1.0, 2.0)  # times the distances per search of the graph at its default beam, ef 100
DEFAULT_EF = "ef100"
RECALL_SLACK = 0.02  # bar 1
LOST_SLACK = 0.005  # bar 2
DRIFT_SLACK = 0.01  # bar 3
CHEAPER = 0.8  # bar 4: at most this times the graph
DEARER = 1.25  # bar 4: and at most this times the graph on the other column


def read_tsv(path):
    with path.open() as f:
        return list(csv.DictReader(f, delimiter="\t"))


def load(root):
    """cells[(data, seed, shape)] = {"rows": {variant: row}, "recall": {variant: [recall per checkpoint]}, "trainings": {variant: [...]}}"""
    cells = {}
    for results in sorted(root.rglob("results.tsv")):
        folder = results.parent
        text = (folder / "result.txt").read_text()
        seed = re.search(r"^OPTIONS .*?\bseed=(\d+)", text, re.M).group(1)
        data = "real" if re.search(r"^POOL dir=", text, re.M) else "generated"
        rows = read_tsv(results)
        cell = cells.setdefault((data, seed, rows[0]["shape"]), {"rows": {}, "recall": defaultdict(list), "trainings": {}})
        cell["rows"].update({r["variant"]: r for r in rows})
        for r in read_tsv(folder / "curve.tsv"):
            cell["recall"][r["variant"]].append(float(r["recall"]))
        for m in re.finditer(r"^COUNTERS shape=\S+ variant=(\S+) (.*)$", text, re.M):
            counts = dict(re.findall(r"(\w+)=(\d+)", m.group(2)))
            n = len([k for k in counts if k.startswith("trainingsAtCheckpoint")])
            cell["trainings"][m.group(1)] = [int(counts[f"trainingsAtCheckpoint{i}"]) for i in range(n)]
    return cells


def cost(row):
    """distance computations per search in the segment: float32 and on codes (distancesPerSearch holds both), without the scan of the tail"""
    return float(row["distancesPerSearch"]) - float(row["tailPerSearch"])


def at_budget(points, budget):
    """recall at a number of distances, linear in the logarithm of the distances between sweep points; None below the sweep, the last point above"""
    points = sorted(points)
    if budget < points[0][0]:
        return None
    for (d0, r0), (d1, r1) in zip(points, points[1:]):
        if d0 <= budget <= d1:
            return r0 if d1 == d0 else r0 + (r1 - r0) * (math.log(budget) - math.log(d0)) / (math.log(d1) - math.log(d0))
    return points[-1][1]


def fall(recall):
    """the largest fall from any checkpoint after the load to a later one; the same measure for every arm (bar 3)"""
    worst, high = 0.0, recall[1]
    for r in recall[1:]:
        high = max(high, r)
        worst = max(worst, high - r)
    return worst


def drop(recall, trainings):
    """the largest fall of recall inside a stretch with no training: from the first checkpoint of the stretch (the load is checkpoint 0) to its lowest"""
    worst, start = 0.0, 1
    for i in range(1, len(recall)):
        if trainings and trainings[i] > trainings[i - 1]:
            start = i
        worst = max(worst, recall[start] - recall[i])
    return worst


def judge(cell, code, overlap):
    rows = cell["rows"]
    graph = {v: r for v, r in rows.items() if v.startswith(f"hnsw-{code}-")}
    ivf = {v: r for v, r in rows.items() if v.startswith(f"ivf-{code}-{overlap}-")}
    anchor = graph[f"hnsw-{code}-{DEFAULT_EF}"]
    base = cost(anchor)
    g_points = [(cost(r), float(r["recallChurnMean"])) for r in graph.values()]
    i_points = [(cost(r), float(r["recallChurnMean"])) for r in ivf.values()]
    deltas = []
    for b in BUDGETS:
        g, i = at_budget(g_points, b * base), at_budget(i_points, b * base)
        deltas.append(None if g is None else (i - g if i is not None else -1.0))
    near = min(ivf, key=lambda v: abs(math.log(cost(ivf[v])) - math.log(base)))
    gname = f"hnsw-{code}-{DEFAULT_EF}"
    lost = float(ivf[near]["lostShareMax"]) - float(anchor["lostShareMax"])
    d_ivf, d_graph = fall(cell["recall"][near]), fall(cell["recall"][gname])
    stretch = drop(cell["recall"][near], cell["trainings"].get(near))
    w = float(ivf[near]["distancesPerRowWritten"]) / float(anchor["distancesPerRowWritten"])
    b = float(ivf[near]["bytesHeldPerRow"]) / float(anchor["bytesHeldPerRow"])
    bars = {
        1: all(x >= -RECALL_SLACK for x in deltas if x is not None),
        2: lost <= LOST_SLACK,
        3: d_ivf - d_graph <= DRIFT_SLACK,
        4: (w <= CHEAPER and b <= DEARER) or (b <= CHEAPER and w <= DEARER),
    }
    return {"near": near, "deltas": deltas, "lost": lost, "drift": (d_ivf, d_graph), "stretch": stretch, "total": (float(ivf[near]["distancesPerSearch"]), float(anchor["distancesPerSearch"])), "w": w, "b": b, "bars": bars,
            "trainings": (cell["trainings"].get(near) or [0])[-1], "base": base}


def fmt(x):
    return "-" if x is None else f"{x:+.4f}"


def main(root):
    cells = load(root)
    if not cells:
        sys.exit(f"no run under {root}")
    arms = [(c, o) for c in CODES for o in OVERLAPS]
    verdicts = {arm: [] for arm in arms}
    print("Recall at matched distance computations of the segment: the IVF sweep minus the graph sweep, both read at 0.5, 1, and 2 times the segment distances per search of the graph at ef 100 (the scan of the tail left out). Drift is the largest fall of recall from any checkpoint after the load to a later one.\n")
    print("| Data | Seed | Shape | Code | Overlap | Graph, segment distances per search | IVF point of bars 2 to 4 | Recall difference at 0.5 / 1 / 2 (bar 1) | Lost rows, IVF minus graph (bar 2) | Fall of recall over the run, IVF / graph (bar 3) | Fall inside a stretch with no training, IVF (reported) | Trainings | Write distances, IVF / graph | Bytes per row, IVF / graph | Total distances per search, IVF / graph (reported) | Bars held |")
    print("|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|")
    for key in sorted(cells):
        for arm in arms:
            j = judge(cells[key], *arm)
            verdicts[arm].append(j)
            held = ",".join(str(n) for n, ok in j["bars"].items() if ok) or "none"
            print(f"| {key[0]} | {key[1]} | {key[2]} | {arm[0]} | {arm[1][1]} | {j['base']:.0f} | {j['near']} | {' / '.join(fmt(x) for x in j['deltas'])} | {j['lost']:+.4f} | "
                  f"{j['drift'][0]:.4f} / {j['drift'][1]:.4f} | {j['stretch']:.4f} | {j['trainings']} | {j['w']:.3f} | {j['b']:.3f} | {j['total'][0]:.0f} / {j['total'][1]:.0f} | {held} |")
    print()
    for arm in arms:
        js = verdicts[arm]
        print(f"{arm[0]} overlap {arm[1][1]}: {len(js)} cells; bars 1 to 4 held in " + ", ".join(f"{n}: {sum(j['bars'][n] for j in js)}" for n in (1, 2, 3, 4)))
    print()
    name = lambda a: f"{a[0]} overlap {a[1][1]}"
    passed = [a for a in arms if all(all(j["bars"].values()) for j in verdicts[a])]
    rabitq = [a for a in arms if all(j["bars"][1] and j["bars"][2] and j["bars"][3] and j["w"] <= CHEAPER and j["b"] > DEARER for j in verdicts[a])]
    lire = [a for a in arms if all(j["bars"][1] and j["bars"][2] and (not j["bars"][3] or j["w"] > CHEAPER) for j in verdicts[a])]
    print("VERDICT passed (a code passes if either overlap does): " + (", ".join(name(a) for a in passed) or "none"))
    print("VERDICT second batch, 1-bit codes admitted by: " + (", ".join(name(a) for a in rabitq) or "none"))
    print("VERDICT second batch, split and merge admitted by: " + (", ".join(name(a) for a in lire) or "none"))
    if not (passed or rabitq or lire):
        print("VERDICT parked: no arm holds bars 1 and 2 on every cell")


if __name__ == "__main__":
    main(Path(sys.argv[1]))
