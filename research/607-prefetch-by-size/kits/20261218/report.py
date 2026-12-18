"""report.py OUT...: one table row per finished cell folder (OUT of a cell claim), the verdict of the cell, and the checks.
A cell is `faster`/`slower` when the quartiles of the per-round ratio off/on (above 1: the prefetch is faster) lie wholly above/below 1,
and `undecided` when they straddle 1. Exit 1 when a folder is not a valid cell (no SUMMARY line, fewer rounds than KIT_ROUNDS, or no equal-hits
flag); undecided is a verdict, not an error."""
import os
import re
import sys

want = int(os.environ.get("KIT_ROUNDS", "15"))
HEAD = "| cell | rounds | off us med (q1-q3) | on us med (q1-q3) | ratio off/on med (q1-q3) | verdict | load avg start/end | throttle | peak RSS MB |"
bad = []
rows = []
for out in sys.argv[1:]:
    cell = os.path.basename(os.path.normpath(out))
    try:
        log = open(os.path.join(out, "run.log")).read()
    except OSError:
        rows.append("| %s | INVALID: no run.log | | | | | | | |" % cell)
        bad.append(cell)
        continue
    n = len(re.findall(r"^ROUND \d+ ", log, re.M))
    m = re.search(r"^SUMMARY .*off_us q1 (\S+) med (\S+) q3 (\S+) on_us q1 (\S+) med (\S+) q3 (\S+) ratio_off_over_on q1 (\S+) med (\S+) q3 (\S+) hits_equal_every_round true$", log, re.M)
    if not m or n != want:
        rows.append("| %s | INVALID: %d rounds, summary %s | | | | | | | |" % (cell, n, "ok" if m else "missing"))
        bad.append(cell)
        continue
    o1, o2, o3, n1, n2, n3, r1, r2, r3 = m.groups()
    q1, q3 = float(r1), float(r3)
    verdict = "faster" if q1 > 1 else "slower" if q3 < 1 else "undecided"

    def meta(name, default="?"):
        p = os.path.join(out, name)
        return open(p).read().strip() if os.path.exists(p) else default

    rows.append("| %s | %d | %s (%s-%s) | %s (%s-%s) | %s (%s-%s) | %s | %s | %s | %s |"
                % (cell, n, o2, o1, o3, n2, n1, n3, r2, r1, r3, verdict, meta("load.txt"), meta("heat.txt"), meta("maxrss_mb.txt")))
print(HEAD)
print("|---|---|---|---|---|---|---|---|---|")
print("\n".join(rows))
sys.exit(1 if bad else 0)
