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
        if not re.search(r"^SUMMARY status=OK ", text, re.M):
            sys.exit(f"{folder} is not a run that ended with status OK")
        seed = re.search(r"^OPTIONS .*?\bseed=(\d+)", text, re.M).group(1)
        data = "real" if re.search(r"^POOL dir=", text, re.M) else "generated"
        rows = read_tsv(results)
        cell = cells.setdefault(
            (data, seed, rows[0]["shape"]), {"rows": {}, "recall": defaultdict(list), "trainings": {}}
        )
        again = sorted({r["variant"] for r in rows} & set(cell["rows"]))
        if again:
            sys.exit(
                f"{folder}: the cell {(data, seed, rows[0]['shape'])} already has the variants {again} from another run folder (two downloads of one cell?)"
            )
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


VARIANTS = Path(__file__).resolve().parents[2] / "java" / "src" / "bench" / "ivf-screen.variants"
EPS = 1e-9  # the inclusive limits of the bars, against the rounding of a difference of two figures


def le(x, limit):
    return x <= limit + EPS


def at_budget(points, budget):
    """recall at a number of distances, linear in the logarithm of the distances between sweep points; None below the cheapest point, the last point above"""
    points = sorted(points)
    if budget < points[0][0]:
        return None
    for (d0, r0), (d1, r1) in zip(points, points[1:]):
        if d0 <= budget <= d1:
            return (
                r0 if d1 == d0 else r0 + (r1 - r0) * (math.log(budget) - math.log(d0)) / (math.log(d1) - math.log(d0))
            )
    return points[-1][1]


def fall(recall):
    """the largest fall from any checkpoint after the load to a later one; the same measure for every arm (bar 3)"""
    worst, high = 0.0, recall[1]
    for r in recall[1:]:
        high = max(high, r)
        worst = max(worst, high - r)
    return worst


def drop(recall, trainings):
    """the largest fall of recall inside a stretch with no training: from any checkpoint of the stretch to a later one of the same stretch, as drift is measured over the whole run (the load is checkpoint 0)"""
    worst, top = 0.0, None
    for i in range(1, len(recall)):
        if top is None or (trainings and trainings[i] > trainings[i - 1]):
            top = recall[i]
        top = max(top, recall[i])
        worst = max(worst, top - recall[i])
    return worst


def nearest(costs, base):
    """the variant whose distances per search are nearest to base, by the difference of the counts (not of their logarithms)"""
    return min(costs, key=lambda v: abs(costs[v] - base))


def budget_deltas(g_points, i_points, base):
    """IVF minus graph recall at each budget; None where the budget is below the cheapest point of either sweep: a miss, never dropped"""
    out = []
    for b in BUDGETS:
        g, i = at_budget(g_points, b * base), at_budget(i_points, b * base)
        out.append(None if g is None or i is None else i - g)
    return out


def check_sweeps(cell):
    """every sweep must change the work of a search: the segment distances rise with the knob, or the sweep does not sweep"""
    groups = defaultdict(list)
    for v, r in cell["rows"].items():
        m = re.match(r"((?:hnsw|ivf)-[a-z0-9]+(?:-o\d)?)-(?:ef|p)(\d+)$", v)
        if m:
            groups[m.group(1)].append((int(m.group(2)), cost(r)))
    for arm, points in groups.items():
        costs = [c for _, c in sorted(points)]
        if any(b <= a for a, b in zip(costs, costs[1:])):
            sys.exit(f"the sweep {arm} does not raise the distances per search with its knob: {costs}")


def judge(cell, code, overlap):
    rows = cell["rows"]
    graph = {v: r for v, r in rows.items() if v.startswith(f"hnsw-{code}-")}
    ivf = {v: r for v, r in rows.items() if v.startswith(f"ivf-{code}-{overlap}-")}
    anchor = graph[f"hnsw-{code}-{DEFAULT_EF}"]
    base = cost(anchor)
    g_points = [(cost(r), float(r["recallChurnMean"])) for r in graph.values()]
    i_points = [(cost(r), float(r["recallChurnMean"])) for r in ivf.values()]
    deltas = budget_deltas(g_points, i_points, base)
    near = nearest({v: cost(r) for v, r in ivf.items()}, base)
    gname = f"hnsw-{code}-{DEFAULT_EF}"
    lost = float(ivf[near]["lostShareMax"]) - float(anchor["lostShareMax"])
    d_ivf, d_graph = fall(cell["recall"][near]), fall(cell["recall"][gname])
    stretch = drop(cell["recall"][near], cell["trainings"].get(near))
    w = float(ivf[near]["distancesPerRowWritten"]) / float(anchor["distancesPerRowWritten"])
    b = float(ivf[near]["bytesHeldPerRow"]) / float(anchor["bytesHeldPerRow"])
    bars = {
        1: all(x is not None and le(-x, RECALL_SLACK) for x in deltas),
        2: le(lost, LOST_SLACK),
        3: le(d_ivf - d_graph, DRIFT_SLACK),
        4: (le(w, CHEAPER) and le(b, DEARER)) or (le(b, CHEAPER) and le(w, DEARER)),
    }
    return {
        "near": near,
        "deltas": deltas,
        "lost": lost,
        "drift": (d_ivf, d_graph),
        "stretch": stretch,
        "total": (float(ivf[near]["distancesPerSearch"]), float(anchor["distancesPerSearch"])),
        "w": w,
        "b": b,
        "bars": bars,
        "trainings": (cell["trainings"].get(near) or [0])[-1],
        "base": base,
    }


def fmt(x):
    return "miss" if x is None else f"{x:+.4f}"


def main(root):
    cells = load(root)
    if not cells:
        sys.exit(f"no run under {root}")
    expected = {(d, s, sh) for d in ("generated", "real") for s in ("1", "2", "3") for sh in ("a10k", "a30k")}
    if set(cells) != expected:
        sys.exit(
            f"no verdict: the screen has 12 cells (generated and real, seeds 1, 2, 3, shapes a10k and a30k); missing {sorted(expected - set(cells))}, unexpected {sorted(set(cells) - expected)}"
        )
    configured = {
        line.split()[0] for line in VARIANTS.read_text().splitlines() if line.strip() and not line.startswith("#")
    }
    for key, cell in cells.items():
        if configured - set(cell["rows"]):
            sys.exit(f"the cell {key} lacks the variants {sorted(configured - set(cell['rows']))}")
        check_sweeps(cell)
    arms = [(c, o) for c in CODES for o in OVERLAPS]
    verdicts = {arm: [] for arm in arms}
    print(
        "Recall at matched distance computations of the segment: the IVF sweep minus the graph sweep, both read at 0.5, 1, and 2 times the segment distances per search of the graph at ef 100 (the scan of the tail left out). Drift is the largest fall of recall from any checkpoint after the load to a later one.\n"
    )
    print(
        "| Data | Seed | Shape | Code | Overlap | Graph, segment distances per search | IVF point of bars 2 to 4 | Recall difference at 0.5 / 1 / 2 (bar 1) | Lost rows, IVF minus graph (bar 2) | Fall of recall over the run, IVF / graph (bar 3) | Fall inside a stretch with no training, IVF (reported) | Trainings | Write distances, IVF / graph | Bytes per row, IVF / graph | Total distances per search, IVF / graph (reported) | Bars held |"
    )
    print("|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|")
    for key in sorted(cells):
        for arm in arms:
            j = judge(cells[key], *arm)
            verdicts[arm].append(j)
            held = ",".join(str(n) for n, ok in j["bars"].items() if ok) or "none"
            print(
                f"| {key[0]} | {key[1]} | {key[2]} | {arm[0]} | {arm[1][1]} | {j['base']:.0f} | {j['near']} | {' / '.join(fmt(x) for x in j['deltas'])} | {j['lost']:+.4f} | "
                f"{j['drift'][0]:.4f} / {j['drift'][1]:.4f} | {j['stretch']:.4f} | {j['trainings']} | {j['w']:.3f} | {j['b']:.3f} | {j['total'][0]:.0f} / {j['total'][1]:.0f} | {held} |"
            )
    print()
    for arm in arms:
        js = verdicts[arm]
        print(
            f"{arm[0]} overlap {arm[1][1]}: {len(js)} cells; bars 1 to 4 held in "
            + ", ".join(f"{n}: {sum(j['bars'][n] for j in js)}" for n in (1, 2, 3, 4))
        )
    print()

    def name(a):
        return f"{a[0]} overlap {a[1][1]}"

    passed = [a for a in arms if all(all(j["bars"].values()) for j in verdicts[a])]
    rabitq = [
        a
        for a in arms
        if all(
            j["bars"][1] and j["bars"][2] and j["bars"][3] and j["w"] <= CHEAPER and j["b"] > DEARER
            for j in verdicts[a]
        )
    ]
    lire = [
        a
        for a in arms
        if all(j["bars"][1] and j["bars"][2] for j in verdicts[a])
        and any(not j["bars"][3] or j["w"] > CHEAPER for j in verdicts[a])
    ]
    print("VERDICT passed (a code passes if either overlap does): " + (", ".join(name(a) for a in passed) or "none"))
    print("VERDICT second batch, 1-bit codes admitted by: " + (", ".join(name(a) for a in rabitq) or "none"))
    print("VERDICT second batch, split and merge admitted by: " + (", ".join(name(a) for a in lire) or "none"))
    if not (passed or rabitq or lire):
        print("VERDICT parked: no arm holds bars 1 and 2 on every cell")


if __name__ == "__main__":
    main(Path(sys.argv[1]))
