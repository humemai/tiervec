#!/usr/bin/env python3
"""n100000_order_check.py (2026-11-13): does the n100000 Z/G tail bias follow the run order? DESCRIPTIVE, read after the pre-declared A/A reading (DESIGN.md), the noise rule is NOT applied: every round of ab-jvm and of ab-jvm-n100000-aa (renumbered +100, round 0 and 100 left out) in which G and Z both have CHECK ok. Read-only; writes nothing, prints. Run: uv run --no-project --python 3.12 python -I n100000_order_check.py > n100000-order-check.txt"""
import glob, json, os, re
base = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
rows = {}
for out, off in (("ab-jvm", 0), ("ab-jvm-n100000-aa", 100)):
    for m in glob.glob(f"{base}/{out}/ab/n100000.*.*.meta"):
        p = os.path.basename(m)[:-5].split(".")
        if len(p) != 3 or p[1] not in ("G", "Z", "D") or not p[2].isdigit(): continue
        rnd = int(p[2]) + off
        t = open(m[:-5] + ".txt", errors="replace").read()
        if not re.search(r"^CHECK ok n100000\." + p[1] + r"\s*$", t, re.M): continue
        mm = re.search(r"^RESULT q_p99_ms (\S+)", t, re.M)
        if not mm: continue
        rows[(rnd, p[1])] = (json.load(open(m))["t0"], float(mm.group(1)))
rounds = sorted({r for r, a in rows if (r, "G") in rows and (r, "Z") in rows and r not in (0, 100)})
tab = []
for r in rounds:
    g, z = rows[(r, "G")], rows[(r, "Z")]
    tab.append((r, "G first" if g[0] < z[0] else "Z first", z[1] / g[1]))
for r, o, ratio in tab: print(f"round {r:3d} {o:8s} Z/G p99 = {ratio:.3f}")
for o in ("G first", "Z first"):
    xs = sorted(x[2] for x in tab if x[1] == o)
    print(o, "pairs", len(xs), "median Z/G", round(xs[len(xs) // 2], 3) if xs else None, "Z worse in", sum(1 for v in xs if v > 1))
