"""report.py OUT: one table from the counting attempt of every cell of a claim (SUMMARY lines of the example), and the checks.
Fails (exit 1) when a cell of the claim (smoke or ab, named by the last part of OUT) has no folder, has no counting attempt, fewer rounds than KIT_ROUNDS, or a SUMMARY line that does not say the hits were equal in every round."""
import os
import re
import sys

out = sys.argv[1]
rounds_want = int(os.environ.get("KIT_ROUNDS", "15"))
rows_out = []
bad = []
cells = os.path.join(out, "cells")
# the full cell set of the claim (the same lists as run_ab.sh): a hand run on an incomplete folder must not exit 0
SMOKE = ["rand-2k-sq8", "rand-2k-fp32"]
AB = ["rand-%s-%s" % (sz, m) for sz in ("2k", "20k", "100k", "1m") for m in ("sq8", "fp32")] + ["real-%s-%s" % (sz, m) for sz in ("100k", "1m") for m in ("sq8", "fp32")]
expected = {"smoke": SMOKE, "ab": AB}.get(os.path.basename(os.path.normpath(out)), [])
found = sorted(os.listdir(cells))
for cell in expected:
    if cell not in found:
        rows_out.append((cell, "MISSING: no folder for this cell"))
        bad.append(cell)
for cell in found:
    cdir = os.path.join(cells, cell)
    counting = open(os.path.join(cdir, "COUNTING")).read().strip() if os.path.exists(os.path.join(cdir, "COUNTING")) else ""
    if not counting.startswith("attempt-"):
        rows_out.append((cell, "not decided: " + (counting or "no counting attempt")))
        bad.append(cell)
        continue
    log = open(os.path.join(cdir, counting, "run.log")).read()
    n = len(re.findall(r"^ROUND \d+ ", log, re.M))
    m = re.search(r"^SUMMARY .*off_us q1 (\S+) med (\S+) q3 (\S+) on_us q1 (\S+) med (\S+) q3 (\S+) ratio_off_over_on q1 (\S+) med (\S+) q3 (\S+) hits_equal_every_round true$", log, re.M)
    if not m or n != rounds_want:
        rows_out.append((cell, "INVALID: %d rounds, summary %s" % (n, "ok" if m else "missing")))
        bad.append(cell)
        continue
    heat = open(os.path.join(cdir, counting, "heat.txt")).read().split()[1:2]
    rows_out.append((cell, counting, n, *m.groups(), heat[0] if heat else "?"))
print("| cell | attempt | rounds | off us med (q1-q3) | on us med (q1-q3) | ratio off/on med (q1-q3) | heat |")
print("|---|---|---|---|---|---|---|")
for r in rows_out:
    if len(r) == 2:
        print("| %s | %s | | | | | |" % r)
    else:
        c, a, n, o1, o2, o3, n1, n2, n3, r1, r2, r3, h = r
        print("| %s | %s | %d | %s (%s-%s) | %s (%s-%s) | %s (%s-%s) | %s |" % (c, a, n, o2, o1, o3, n2, n1, n3, r2, r1, r3, h))
sys.exit(1 if bad else 0)
