"""Writes TABLES.md from raw/*.tsv: python tables.py. Every number of the README is in one of these tables."""

import csv
from collections import defaultdict
from pathlib import Path
from statistics import mean

from flat import CHECKPOINTS
from graph import ARMS

HERE = Path(__file__).resolve().parent
RULES = ["off", "never", "double", "seg2k", "seg10k", "fresh"]


def read(name):
    with open(HERE / "raw" / name) as f:
        return list(csv.DictReader(f, delimiter="\t"))


def table(head, rows):
    out = ["| " + " | ".join(head) + " |", "|" + "|".join(["---"] + ["---:"] * (len(head) - 1)) + "|"]
    return "\n".join(out + ["| " + " | ".join(r) + " |" for r in rows]) + "\n"


def label(name):
    return name + (" (made)" if name.startswith("made") else "")


def cell(values):
    """mean over seeds, and the lowest seed"""
    return f"{mean(values):.4f} ({min(values):.4f})"


def both(r, kind="recall"):
    """old and new queries together: 200 and 300 of them"""
    return 0.4 * float(r[f"{kind}_old"]) + 0.6 * float(r[f"{kind}_new"])


def planned():
    """every setting that measure.sh names, read from it; returns the ones that have no row"""
    script = (HERE / "measure.sh").read_text()
    lists = {k: script.split(f"\n{k}=(")[1].split(")")[0].split() for k in ("FLAT", "GRAPH")}
    missing = []
    got = {(r["scenario"], r["seed"], int(r["rows"]), r["rule"]) for r in read("flat.tsv")}
    for n in lists["FLAT"]:
        for seed in "123":
            sizes = sorted(k[2] for k in got if k[:2] == (n, seed) and k[3] == "off")
            want = [p for p in CHECKPOINTS if p < sizes[-1]] + [sizes[-1]] if sizes else [None]
            missing += [f"flat {n} seed {seed} rows {p} {k}" for p in want for k in RULES if (n, seed, p, k) not in got]
    got = {(r["scenario"], r["seed"], r["arm"], int(r["ef"])) for r in read("graph.tsv")}
    for n in lists["GRAPH"]:
        for seed in "123":
            for arm, codes, _ in ARMS:
                if codes == "proxy" and n.endswith(":sift"):
                    continue  # the proxy is a dot-product graph, for cosine only
                missing += [
                    f"graph {n} seed {seed} {arm} ef {ef}" for ef in (40, 80, 320) if (n, seed, arm, ef) not in got
                ]
    # the last size of a set is all of its rows: 100,000, or fewer for dbpedia, which has 100,000 rows with the queries
    got = {(r["set"], r["seed"]) for r in read("first-n.tsv") if int(r["n"]) >= 99_000}
    missing += [
        f"first-n {s} seed {k}"
        for s in ("wiki", "caselaw", "dbpedia", "sift")
        for k in "12345"
        if (s, str(k)) not in got
    ]
    return missing


def headlines():
    """the largest losses, over scenarios, seeds, sizes and (for the scan) old or new queries"""
    flat = read("flat.tsv")
    at = {(r["scenario"], r["rule"], r["seed"], r["rows"]): r for r in flat}

    def worst(rule, against, made, sides, kind="recall"):
        out = []
        for (n, k, seed, rows), r in at.items():
            if k == rule and n.startswith("made") == made:
                b = at[n, against, seed, rows]
                if sides:
                    out += [float(b[f"{kind}_{s}"]) - float(r[f"{kind}_{s}"]) for s in ("old", "new")]
                else:
                    out.append(both(b, kind) - both(r, kind))
        return f"{max(out):.4f}"

    rows = []
    for rule in RULES:
        line = [rule]
        for against in ("fresh", "off"):
            for made in (False, True):
                line.append(f"{worst(rule, against, made, True)} / {worst(rule, against, made, False)}")
        rows.append(line)
    head = ["rule", "below fresh, real", "below fresh, made", "below no mean, real", "below no mean, made"]
    out = [
        "## Headlines: scan of the codes, largest recall@10 loss (old or new queries / all 500)\n",
        table(head, rows),
    ]

    g = defaultdict(list)
    for r in read("graph.tsv"):
        g[r["scenario"], r["arm"], r["ef"]].append(r)
    pairs = [
        ("never", "off"),
        ("never", "fresh"),
        ("never-rescore", "off-rescore"),
        ("seg5k", "off-seg5k"),
        ("proxy-double", "proxy-fresh"),
        ("fresh", "proxy-fresh"),
    ]
    rows = []
    for a, b in pairs:
        line = [f"{a} below {b}"]
        for made in (False, True):
            for side in ("new", "old"):
                got = [
                    (
                        mean(float(r[f"recall_{side}"]) for r in g[n, b, ef])
                        - mean(float(r[f"recall_{side}"]) for r in v),
                        n,
                        ef,
                    )
                    for (n, arm, ef), v in g.items()
                    if arm == a and n.startswith("made") == made and (n, b, ef) in g
                ]
                d, n, ef = max(got)
                line.append(f"{d:.4f} ({n}, ef {ef})")
        rows.append(line)
    head = ["arms", "real, new queries", "real, old queries", "made, new queries", "made, old queries"]
    out += [
        "## Headlines: graph, largest loss of the 3-seed mean at any ef (negative: never lower)\n",
        table(head, rows),
    ]
    return out


def main():
    missing = planned()
    out = ["# Tables of research/779-centring-drift (written by tables.py)\n"]
    out.append("## Completeness\n")
    out.append(
        "Every planned setting has its rows.\n"
        if not missing
        else "MISSING:\n\n" + "".join(f"- {m}\n" for m in missing)
    )

    out += headlines()
    out.append("## Control: static rows of research/779-sq8-mean\n")
    head = [
        "set",
        "rule",
        "error",
        "published error",
        "recall@10, library score (dot)",
        "recall@10, score of the offline study (L2)",
    ]
    keys = ["set", "rule", "error", "published_error", "recall_dot_score", "recall_l2_score"]
    out.append(table(head, [[r[k] for k in keys] for r in read("control.tsv")]))

    flat = read("flat.tsv")
    by = defaultdict(list)
    for r in flat:
        by[r["scenario"], r["rule"]].append(r)
    names = list(dict.fromkeys(r["scenario"] for r in flat))

    def at(n, rule):
        return {(r["seed"], r["rows"]): r for r in by[n, rule]}

    def last(n, rule):
        """the rows of the largest size of each seed"""
        top_size = {seed: max(int(r["rows"]) for r in by[n, rule] if r["seed"] == seed) for seed in "123"}
        return [r for r in by[n, rule] if int(r["rows"]) == top_size[r["seed"]]]

    for kind, title in (("recall", "codes alone"), ("rescored", "best 20 by code score ranked again in fp32")):
        for side in ("new", "old"):
            out.append(
                f"## Scan, {title}, at the last size: recall@10 of the {side} queries, mean of 3 seeds (lowest)\n"
            )
            rows = [[label(n)] + [cell([float(r[f"{kind}_{side}"]) for r in last(n, k)]) for k in RULES] for n in names]
            out.append(table(["scenario"] + RULES, rows))

    out.append("## Scan, codes alone: lowest recall@10 at any size and seed, the worse of old and new queries\n")
    rows = [
        [label(n)]
        + [f"{min(min(float(r['recall_old']), float(r['recall_new'])) for r in by[n, k]):.4f}" for k in RULES]
        for n in names
    ]
    out.append(table(["scenario"] + RULES, rows))

    for kind, title in (("recall", "codes alone"), ("rescored", "with the rescore")):
        out.append(
            f"## Scan, {title}: the largest loss against a fresh mean at any size and seed (old and new queries, and all 500)\n"
        )
        out.append("Each cell: worst of old or new queries / worst of all 500. Negative: never below the fresh mean.\n")
        rows = []
        for n in names:
            fresh = at(n, "fresh")
            line = [label(n)]
            for k in RULES[:-1]:
                side = max(
                    float(fresh[key][f"{kind}_{s}"]) - float(r[f"{kind}_{s}"])
                    for key, r in at(n, k).items()
                    for s in ("old", "new")
                )
                whole = max(both(fresh[key], kind) - both(r, kind) for key, r in at(n, k).items())
                line.append(f"{side:.4f} / {whole:.4f}")
            rows.append(line)
        out.append(table(["scenario"] + RULES[:-1], rows))

    for kind, title in (("recall", "codes alone"), ("rescored", "with the rescore")):
        out.append(
            f"## Scan, {title}: the largest loss against no mean at any size and seed, the worse of old and new queries\n"
        )
        rows = []
        for n in names:
            off = at(n, "off")
            line = [label(n)]
            for k in RULES[1:]:
                line.append(
                    f"{max(float(off[key][f'{kind}_{s}']) - float(r[f'{kind}_{s}']) for key, r in at(n, k).items() for s in ('old', 'new')):.4f}"
                )
            rows.append(line)
        out.append(table(["scenario"] + RULES[1:], rows))

    out.append(
        "## Coding error at the last size, as a multiple of the error with no mean (mean of 3 seeds); in brackets the share of rows worse than with no mean\n"
    )
    rows = []
    for n in names:
        base = mean(float(r["error"]) for r in last(n, "off"))
        line = [label(n), f"{base:.2e}"]
        for k in RULES[1:]:
            line.append(
                f"{mean(float(r['error']) for r in last(n, k)) / base:.2f} ({mean(float(r['worse_rows']) for r in last(n, k)):.0%})"
            )
        rows.append(line)
    out.append(table(["scenario", "error, no mean"] + RULES[1:], rows))

    out.append("## Rows coded again under the doubling rule (arithmetic)\n")
    rows = []
    for n in (1999, 2000, 16_000, 64_000, 100_000, 128_000, 1_000_000):
        p, again = 1000, 0
        while 2 * p <= n:
            p *= 2
            again += p
        rows.append([f"{n:,}", f"{again:,}", f"{again / (n - 1000):.2f}"])
    out.append(table(["rows, growing from 1,000", "rows coded again", "per row added"], rows))

    first = read("first-n.tsv")
    out.append(
        "## Mean of the first N rows, 100,000 rows, mean of 5 seeds (error as a multiple of the mean of all rows; lowest recall@10)\n"
    )
    g = defaultdict(list)
    for r in first:
        g[r["set"], r["first_rows_from"], int(r["n"])].append(r)
    for source in ("random", "one-topic"):
        sets = list(dict.fromkeys(k[0] for k in g if k[1] == source))
        # the size "all rows" of a set that has fewer than 100,000 is shown in the row of 100,000
        sizes = sorted({min(k[2], 100_000) if k[2] < 99_000 else 100_000 for k in g if k[1] == source})
        rows = []
        for n in sizes:
            line = ["no mean" if n == 0 else f"{n:,}"]
            for s in sets:
                whole = max(k[2] for k in g if k[:2] == (s, "random"))
                got = g.get((s, source, whole if n == 100_000 else n))
                if not got:
                    line.append("-")
                    continue
                full = {r["seed"]: float(r["error"]) for r in g[s, "random", whole]}
                ratio = mean(float(r["error"]) / full[r["seed"]] for r in got)
                line.append(f"{ratio:.2f}x, {min(float(r['recall']) for r in got):.4f}")
            rows.append(line)
        out.append(f"First rows: {source}\n")
        out.append(table(["N"] + sets, rows))

    out.append("## Byte-valued rows: SIFT as published (0 to 255, L2), 100,000 rows\n")
    out.append(
        table(
            ["rule", "error", "recall@10"],
            [[r[k] for k in ("rule", "error", "recall")] for r in read("byte-values.tsv")],
        )
    )

    graph = read("graph.tsv")
    g = defaultdict(list)
    for r in graph:
        g[r["scenario"], r["arm"], int(r["ef"])].append(r)
    names = list(dict.fromkeys(r["scenario"] for r in graph))
    arms = list(dict.fromkeys(r["arm"] for r in graph))
    for ef in (40, 80, 320):
        for side in ("new", "old"):
            out.append(f"## Graph, 20,000 rows, ef {ef}: recall@10 of the {side} queries, mean of 3 seeds (lowest)\n")
            rows = []
            for a in arms:
                line = [a]
                for n in names:
                    got = g.get((n, a, ef))
                    line.append(cell([float(r[f"recall_{side}"]) for r in got]) if got else "-")
                rows.append(line)
            out.append(table(["arm"] + [label(n) for n in names], rows))

    (HERE / "TABLES.md").write_text("\n".join(out))


if __name__ == "__main__":
    main()
