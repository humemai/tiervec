"""Prints one table: rows that a search for their own vector does not find, after changes and in a new build of the same final rows."""

import json
import pathlib
import statistics as st
from collections import defaultdict

HERE = pathlib.Path(__file__).parent
CELLS = [
    ("DiskANN3, beam 40", "dann.storel40-5000-updates", "after updates", "dann.storel40-5000-cost"),
    ("DiskANN3, beam 64", "dann.storel64-5000-updates", "after updates", "dann.storel64-5000-cost"),
    ("DiskANN3, beam 100", "dann.storel100-5000-updates", "after updates", "dann.storel100-5000-cost"),
    ("DiskANN3, beam 40", "dann.store-20000", "round 6", None),
    ("Qdrant", "qdrant.qdrant-20000", "round 6", None),
]


def rows(cell):
    out = defaultdict(list)
    for line in open(HERE / "results" / cell / "rows.jsonl"):
        r = json.loads(line)
        out[r["at"]].append(r)
    return out


def missed(v, i):
    return f"{st.mean(r['effort_lost_recall'][i][1] for r in v):.1f}"


print("| library | live rows | seeds | not found at 64 / 320, after changes | new build | not found with a beam of all rows, after changes | new build | recall@10 at 64, after changes / new build | K instr per added / updated row |")
print("|---|---|---|---|---|---|---|---|---|")
for name, cell, at, cost in CELLS:
    g = rows(cell)
    a, b = g[at], g["fresh at the end"]
    assert len(a) == len(b) == 5 and [r["live"] for r in a] == [r["live"] for r in b]
    cut = [f"{sum(r['not_found_full_beam'] for r in v)} of {sum(r['live'] for r in v):,}" for v in (a, b)]
    rec = " / ".join(f"{st.mean(r['effort_lost_recall'][3][2] for r in v):.3f}" for v in (a, b))
    c = rows(cost) if cost else None
    k = " / ".join(f"{st.mean(r['instr_per_row'] for r in c[w]) / 1e3:,.0f}" for w in ("add cost", "update cost")) if c else "not measured apart"
    print(f"| {name} | {st.mean(r['live'] for r in a):,.0f} | {len(a)} | {missed(a, 3)} / {missed(a, 5)} | {missed(b, 3)} / {missed(b, 5)} | {cut[0]} | {cut[1]} | {rec} | {k} |")
