"""The seal-insert screen (issue #297, option A; docs/SCREEN-IDEAS.md, "The seal-insert screen"): tables and the four bars.

Run: uv run --no-project python results/297/report.py results/screen/<run of generated> results/screen/<run of real> > results/297/analysis.txt

Each directory (one run) holds one folder per artifact of the workflow (result.txt, results.tsv, and graph.tsv of one data and seed).
Every number printed comes from those files; nothing is typed in.
"""

import csv
import re
import sys
from pathlib import Path

DATA = ("generated", "real")
SEEDS = ("1", "2", "3")
SHAPES = ("p2000", "a10k")
VARIANTS = ("exact", "d-a60", "d-a0", "i-a60", "fast-a60", "fast-i-a60")
COLS = ("recallChurnMean", "recallFinal", "distancesPerSearch", "rowsBuiltPerRowWritten", "bytesHeldPerRow")


def load(roots):
    rows, counters, share, collections, files = {}, {}, {}, {}, []
    folders = sorted((p for root in roots for p in root.iterdir() if (p / "result.txt").exists()), key=lambda p: p.name)
    for folder in folders:
        text = (folder / "result.txt").read_text()
        data = "real" if re.search(r"^POOL dir=", text, re.M) else "generated"
        seed = re.search(r"^OPTIONS .*\bseed=(\d+)", text, re.M).group(1)
        commit = re.search(r"^RUN .*\bcommit=(\S+)", text, re.M).group(1)
        status = re.search(r"^SUMMARY status=(\S+)", text, re.M)
        files.append((folder.parent.name + "/" + folder.name, data, seed, commit, status.group(1) if status else "unfinished"))
        for m in re.finditer(r"^SHAPE name=(\S+) .*\bcollections=(\d+)", text, re.M):
            collections[m.group(1)] = int(m.group(2))
        for m in re.finditer(r"^COUNTERS shape=(\S+) variant=(\S+) (.*)$", text, re.M):
            counters[(data, seed, m.group(1), m.group(2))] = {k: int(v) for k, v in (kv.split("=") for kv in m.group(3).split())}
        with open(folder / "results.tsv", newline="") as f:
            for r in csv.DictReader(f, delimiter="\t"):
                key = (data, seed, r["shape"], r["variant"])
                if key in rows:
                    raise SystemExit(f"{key} is in two folders")
                rows[key] = {c: float(r[c]) for c in COLS} | {"violations": int(r["violations"]), "tooFewHits": int(r["tooFewHits"])}
        if (folder / "graph.tsv").exists():
            last = {}
            with open(folder / "graph.tsv", newline="") as f:
                for r in csv.DictReader(f, delimiter="\t"):
                    key = (data, seed, r["shape"], r["variant"])
                    if key not in last or int(r["checkpoint"]) >= last[key][0]:
                        last[key] = (int(r["checkpoint"]), float(r["crossClusterShare"]))
            share.update({k: v for k, (_, v) in last.items()})
    return rows, counters, share, collections, files


def fmt(x, digits=4):
    if x is None:
        return "-"
    if digits == 0:
        return f"{x:,.0f}"
    return f"{x:,.{digits}f}"


def span(values, digits=4):
    values = [v for v in values if v is not None]
    if not values:
        return "-"
    lo, hi = fmt(min(values), digits), fmt(max(values), digits)
    return lo if lo == hi else f"{lo} to {hi}"


def derived(rows, counters, collections, key):
    """per collection figures of one COUNTERS line, and the rows of the copied graphs per row written"""
    c, r = counters.get(key), rows.get(key)
    if c is None or r is None:
        return {}
    n = collections[key[2]]
    built = c["ageSealRows"] + c["sizeSealRows"] + c["mergedRows"]
    ratio = r["rowsBuiltPerRowWritten"]
    return {
        "ageSeals": c["ageSeals"] / n,
        "rowsPerAgeSeal": c["ageSealRows"] / c["ageSeals"] if c["ageSeals"] else None,
        "ageInserts": c.get("ageInserts", 0) / n,
        # rows written = rows built / rowsBuiltPerRowWritten, both summed over the collections
        "copiedPerRowWritten": c.get("ageInsertCopiedRows", 0) * ratio / built if built and ratio else 0.0,
        "merges": c["merges"] / n,
        "segmentsPerSearch": c["segmentsSearched"] / c["searchCalls"] if c["searchCalls"] else None,
        "segmentsMax": c["segmentsMax"] / n,
    }


def main(roots):
    rows, counters, share, collections, files = load(roots)
    print("# Seal-insert screen (#297, option A): analysis")
    print()
    print("Printed by results/297/report.py from the files in", " and ".join(f"results/screen/{root.name}/" for root in roots) + ".")
    print()
    print("## Files")
    print()
    print("| folder | data | seed | commit | status |")
    print("|---|---|---|---|---|")
    for f in files:
        print(f"| {f[0]} | {f[1]} | {f[2]} | `{f[3][:10]}` | {f[4]} |")
    print()
    print("## Variants, range over seeds 1 to 3")
    print()
    print("Seals by age, age inserts, and merges per collection. Copied rows: the rows of the graphs that `ageSealInsert` copied, per row written.")
    print()
    print("| shape, data | variant | seals by age | rows per age seal | age inserts | rows built per row written | rows copied per row written "
          "| merges | segments per search | distances per search | recallChurnMean | edges between clusters, last checkpoint |")
    print("|---|---|---|---|---|---|---|---|---|---|---|---|")
    for sh in SHAPES:
        for d in DATA:
            for v in VARIANTS:
                keys = [(d, s, sh, v) for s in SEEDS]
                der = [derived(rows, counters, collections, k) for k in keys]
                tier = v != "exact"
                cells = [
                    span([x.get("ageSeals") for x in der], 0) if tier else "-",
                    span([x.get("rowsPerAgeSeal") for x in der], 1) if tier else "-",
                    span([x.get("ageInserts") for x in der], 0) if tier else "-",
                    span([rows[k]["rowsBuiltPerRowWritten"] if k in rows else None for k in keys], 2),
                    span([x.get("copiedPerRowWritten") for x in der], 1) if tier else "-",
                    span([x.get("merges") for x in der], 0) if tier else "-",
                    span([x.get("segmentsPerSearch") for x in der], 2) if tier else "-",
                    span([rows[k]["distancesPerSearch"] if k in rows else None for k in keys], 0),
                    span([rows[k]["recallChurnMean"] if k in rows else None for k in keys], 4),
                    span([share.get(k) for k in keys], 4) if tier else "-",
                ]
                print(f"| {sh}, {d} | `{v}` | " + " | ".join(cells) + " |")
    print()
    print("## The four bars, cell by cell (`i-a60` against `d-a60` and `d-a0`)")
    print()
    print("Bar 1: built at most 0.25 times `d-a60` and at most 2 times `d-a0`. Bar 2: distances at most 1.05 times `d-a60`. "
          "Bar 3: recallChurnMean at least `d-a60` minus 0.005. Bar 4: no violation and no search with fewer than k ids.")
    print()
    print("| shape | data | seed | built / d-a60 | built / d-a0 | distances / d-a60 | recall difference | violations, too few hits | holds |")
    print("|---|---|---|---|---|---|---|---|---|")
    verdict = True
    for sh in SHAPES:
        for d in DATA:
            for s in SEEDS:
                a, c, z = rows.get((d, s, sh, "i-a60")), rows.get((d, s, sh, "d-a60")), rows.get((d, s, sh, "d-a0"))
                if not (a and c and z):
                    print(f"| {sh} | {d} | {s} | - | - | - | - | - | missing |")
                    verdict = False
                    continue
                b1 = a["rowsBuiltPerRowWritten"] / c["rowsBuiltPerRowWritten"]
                b1z = a["rowsBuiltPerRowWritten"] / z["rowsBuiltPerRowWritten"]
                b2 = a["distancesPerSearch"] / c["distancesPerSearch"]
                b3 = a["recallChurnMean"] - c["recallChurnMean"]
                b4 = a["violations"] + a["tooFewHits"]
                ok = b1 <= 0.25 and b1z <= 2.0 and b2 <= 1.05 and b3 >= -0.005 and b4 == 0
                verdict &= ok
                print(f"| {sh} | {d} | {s} | {b1:.3f} | {b1z:.3f} | {b2:.3f} | {b3:+.4f} | {a['violations']}, {a['tooFewHits']} | {'yes' if ok else 'no'} |")
    print()
    print("Option A:", "PASSES (all four bars in every cell)" if verdict else "FAILS (a bar missed in at least one cell, or a cell is missing)")
    print()
    print("## The fast writer, reported only (`fast-i-a60` against `fast-a60`)")
    print()
    print("| shape | data | seed | built / fast-a60 | distances / fast-a60 | recall difference | violations, too few hits |")
    print("|---|---|---|---|---|---|---|")
    for sh in SHAPES:
        for d in DATA:
            for s in SEEDS:
                a, c = rows.get((d, s, sh, "fast-i-a60")), rows.get((d, s, sh, "fast-a60"))
                if not (a and c):
                    print(f"| {sh} | {d} | {s} | - | - | - | - |")
                    continue
                print(f"| {sh} | {d} | {s} | {a['rowsBuiltPerRowWritten'] / c['rowsBuiltPerRowWritten']:.3f} | "
                      f"{a['distancesPerSearch'] / c['distancesPerSearch']:.3f} | {a['recallChurnMean'] - c['recallChurnMean']:+.4f} | "
                      f"{a['violations']}, {a['tooFewHits']} |")


if __name__ == "__main__":
    main([Path(a) for a in sys.argv[1:]])
