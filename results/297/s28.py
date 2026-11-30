"""The seal-fold screen S28 (issue #297, option A with a fold into the largest segment; docs/SCREEN-IDEAS.md, "The seal-fold screen").

Run: uv run --no-project python results/297/s28.py results/screen/<run of S28> --s27 results/screen/<S27 generated> results/screen/<S27 real> > results/297/s28.txt

The S28 run holds one folder per artifact of the workflow (result.txt, results.tsv, and graph.tsv of one data and seed). The S27 folders
are read only for the port check: `d-a60`, `d-a0`, and `i-a60` ran in both screens on the same seeds and data. Every number printed comes
from those files; nothing is typed in.
"""

import argparse
import re
from pathlib import Path

from report import DATA, SEEDS, SHAPES, derived, load, span

VARIANTS = ("d-a60", "d-a0", "i-a60", "i-r25-a60", "i-r10-a60")
JUDGED = ("i-r25-a60", "i-r10-a60")
REPORTED = ("i-a60",)
PORT = ("d-a60", "d-a0", "i-a60")


def bars(rows, d, s, sh, arm):
    """the four bars of one cell, or None when a variant is missing"""
    a, c, z = rows.get((d, s, sh, arm)), rows.get((d, s, sh, "d-a60")), rows.get((d, s, sh, "d-a0"))
    if not (a and c and z):
        return None
    b = {
        "built_c": a["rowsBuiltPerRowWritten"] / c["rowsBuiltPerRowWritten"],
        "built_z": a["rowsBuiltPerRowWritten"] / z["rowsBuiltPerRowWritten"],
        "dist_c": a["distancesPerSearch"] / c["distancesPerSearch"],
        "dist_z": a["distancesPerSearch"] / z["distancesPerSearch"],
        "recall": a["recallChurnMean"] - c["recallChurnMean"],
        "bad": a["violations"] + a["tooFewHits"],
        "violations": a["violations"],
        "tooFewHits": a["tooFewHits"],
    }
    b["holds"] = (b["built_c"] <= 0.25, b["built_z"] <= 2.0, b["dist_c"] <= 1.05, b["recall"] >= -0.005, b["bad"] == 0)
    return b


def missed(h):
    """the bars a cell missed, by number"""
    names = []
    if not (h[0] and h[1]):
        names.append("1")
    if not h[2]:
        names.append("2")
    if not h[3]:
        names.append("3")
    if not h[4]:
        names.append("4")
    return names


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("run", type=Path)
    ap.add_argument("--s27", type=Path, nargs="+", required=True)
    a = ap.parse_args()
    rows, counters, share, collections, files = load([a.run])
    rows27, counters27, _, _, _ = load(a.s27)

    print("# Seal-fold screen S28 (#297, option A with a fold into the largest segment): analysis")
    print()
    print(f"Printed by results/297/s28.py from the files in results/screen/{a.run.name}/; the port check also reads "
          + " and ".join(f"results/screen/{p.name}/" for p in a.s27) + " (S27).")
    print()
    print("## Files")
    print()
    print("| folder | data | seed | commit | status |")
    print("|---|---|---|---|---|")
    for f in files:
        print(f"| {f[0]} | {f[1]} | {f[2]} | `{f[3][:10]}` | {f[4]} |")
    for check in sorted(a.run.glob("*/age-seal.txt")):
        line = re.search(r"^AGE-SEAL result=\S+.*$", check.read_text(), re.M)
        print()
        print(f"`{check.parent.name}/{check.name}`: {line.group(0) if line else 'no result line'}")
    print()

    print("## Variants, range over seeds 1 to 3")
    print()
    print("Merges and merges into the largest (`bigMerges`) per collection. Copied rows: the rows of the graphs that `ageSealInsert` copied, "
          "per row written; the rows that an insert merge copies are not counted.")
    print()
    print("| shape, data | variant | rows built per row written | rows copied per row written | merges | merges into the largest "
          "| segments per search | distances per search | recallChurnMean | edges between clusters, last checkpoint |")
    print("|---|---|---|---|---|---|---|---|---|---|")
    for sh in SHAPES:
        for d in DATA:
            for v in VARIANTS:
                keys = [(d, s, sh, v) for s in SEEDS]
                der = [derived(rows, counters, collections, k) for k in keys]
                big = [counters[k]["bigMerges"] / collections[sh] if k in counters else None for k in keys]
                cells = [
                    span([rows[k]["rowsBuiltPerRowWritten"] if k in rows else None for k in keys], 2),
                    span([x.get("copiedPerRowWritten") for x in der], 1),
                    span([x.get("merges") for x in der], 0),
                    span(big, 0),
                    span([x.get("segmentsPerSearch") for x in der], 2),
                    span([rows[k]["distancesPerSearch"] if k in rows else None for k in keys], 0),
                    span([rows[k]["recallChurnMean"] if k in rows else None for k in keys], 4),
                    span([share.get(k) for k in keys], 4),
                ]
                print(f"| {sh}, {d} | `{v}` | " + " | ".join(cells) + " |")
    print()

    verdicts = {}
    for arm in JUDGED + REPORTED:
        role = "judged" if arm in JUDGED else "reported, as in S27"
        print(f"## The four bars, cell by cell: `{arm}` ({role})")
        print()
        print("Bar 1: built at most 0.25 times `d-a60` and at most 2 times `d-a0`. Bar 2: distances at most 1.05 times `d-a60`. "
              "Bar 3: recallChurnMean at least `d-a60` minus 0.005. Bar 4: no violation and no search with fewer than k ids.")
        print()
        print("| shape | data | seed | built / d-a60 | built / d-a0 | distances / d-a60 | distances / d-a0 | recall difference "
              "| violations, too few hits | holds |")
        print("|---|---|---|---|---|---|---|---|---|---|")
        ok_all = True
        for sh in SHAPES:
            for d in DATA:
                for s in SEEDS:
                    b = bars(rows, d, s, sh, arm)
                    if b is None:
                        print(f"| {sh} | {d} | {s} | - | - | - | - | - | - | not run |")
                        ok_all = False
                        continue
                    ok = all(b["holds"])
                    ok_all &= ok
                    why = "yes" if ok else "no (bar " + ", ".join(missed(b["holds"])) + ")"
                    print(f"| {sh} | {d} | {s} | {b['built_c']:.3f} | {b['built_z']:.3f} | {b['dist_c']:.3f} | {b['dist_z']:.3f} "
                          f"| {b['recall']:+.4f} | {b['violations']}, {b['tooFewHits']} | {why} |")
        verdicts[arm] = ok_all
        print()
        print(f"`{arm}`:", "PASSES (all four bars in every cell)" if ok_all else "FAILS (a bar missed in at least one cell, or a cell did not run)")
        print()

    print("## Summary by shape (for docs/SCREEN-IDEAS.md and the comment on #297)")
    print()
    print("| shape | variant | rows built, times `d-a60` (bar 1: at most 0.25) | times `d-a0` (at most 2) "
          "| distances per search, times `d-a60` (bar 2: at most 1.05) | `recallChurnMean` minus `d-a60` (bar 3: at least -0.005) "
          "| violations, too few hits (bar 4) | cells that hold |")
    print("|---|---|---|---|---|---|---|---|")
    for arm in REPORTED + JUDGED:
        for sh in SHAPES:
            cells = [bars(rows, d, s, sh, arm) for d in DATA for s in SEEDS]
            got = [b for b in cells if b is not None]
            held = sum(1 for b in got if all(b["holds"]))
            bad = sorted({n for b in got if not all(b["holds"]) for n in missed(b["holds"])})
            why = ([f"bar {', '.join(bad)}"] if bad else []) + ([f"{len(cells) - len(got)} not run"] if len(got) < len(cells) else [])
            note = f"{held} of {len(cells)}" + (f" ({'; '.join(why)})" if why else "")
            print(f"| `{sh}` | `{arm}` | {span([b['built_c'] for b in got], 3)} | {span([b['built_z'] for b in got], 3)} "
                  f"| {span([b['dist_c'] for b in got], 3)} | {span([b['recall'] for b in got], 4)} "
                  f"| {sum(b['violations'] for b in got)}, {sum(b['tooFewHits'] for b in got)} | {note} |")
    print()

    print("## Port check: `d-a60`, `d-a0`, and `i-a60` against S27")
    print()
    print("| variant | cells | the same in every column of results.tsv | the same COUNTERS line |")
    print("|---|---|---|---|")
    for v in PORT:
        keys = [(d, s, sh, v) for sh in SHAPES for d in DATA for s in SEEDS]
        both = [k for k in keys if k in rows and k in rows27]
        same = sum(1 for k in both if rows[k] == rows27[k])
        line = sum(1 for k in both if counters.get(k) == counters27.get(k))
        print(f"| `{v}` | {len(both)} of {len(keys)} | {same} of {len(both)} | {line} of {len(both)} |")
    print()
    for k in sorted(k for k in rows if k in rows27 and k[3] in PORT and rows[k] != rows27[k]):
        cols = ", ".join(f"`{c}` {rows[k][c]} (S27: {rows27[k][c]})" for c in rows[k] if rows[k][c] != rows27[k][c])
        print(f"- results.tsv differs: {k[2]}, {k[0]}, seed {k[1]}, `{k[3]}`: {cols}")
    differ = [k for k in counters if k in counters27 and k[3] in PORT and counters[k] != counters27[k]]
    keys = sorted({c for k in differ for c in set(counters[k]) | set(counters27[k]) if counters[k].get(c) != counters27[k].get(c)})
    if differ:
        print(f"- COUNTERS lines that differ: {len(differ)}; the keys that differ in any of them: " + ", ".join(f"`{c}`" for c in keys))
    print()

    print("## Verdict")
    print()
    for arm in JUDGED:
        print(f"- `{arm}`:", "PASSES" if verdicts[arm] else "FAILS")


if __name__ == "__main__":
    main()
