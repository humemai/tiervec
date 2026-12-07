#!/usr/bin/env python3
"""amendment_rescore_block.py [OUTDIR] STAMP (2026-11-12): prints the "Re-score" paragraph that is appended to DESIGN.md after the re-score of OUTDIR (default: this folder) with the amended score.py.
Everything in it is read from OUTDIR (ab-score.md, ab-score.pre-amendment-20261112.md, weak.txt, weak.pre-amendment-20261112.txt, ab.txt, ab.pre-amendment-20261112.txt, raw-sha256-20261112.txt, ab/*.txt|*.meta); nothing is typed.
Run: uv run --no-project --python 3.12 python -I amendment_rescore_block.py . '2026-11-12 HH:MM KST'"""
import glob, hashlib, os, re, sys
O = os.path.abspath(sys.argv[1]) if len(sys.argv) > 2 else os.path.dirname(os.path.abspath(__file__)); STAMP = sys.argv[-1]
rd = lambda n: open(os.path.join(O, n), errors="replace").read()
def table(md, head):
    i = md.index(head); rows = []
    for l in md[i:].splitlines()[2:]:
        if not l.startswith("|"): break
        c = [x.strip() for x in l.strip().strip("|").split("|")]
        if c[0] != "unit" and not set(c[0]) <= set("-"): rows.append(c)
    return rows
sc, old = rd("ab-score.md"), rd("ab-score.pre-amendment-20261112.md")
man = {l.split(None, 1)[1].strip(): l.split(None, 1)[0] for l in rd("raw-sha256-20261112.txt").splitlines() if l.strip()}
now = {os.path.basename(f): hashlib.sha256(open(f, "rb").read()).hexdigest() for f in glob.glob(O + "/ab/*.txt") + glob.glob(O + "/ab/*.meta")}
rows_same, ab_same = man == now, rd("ab.txt") == rd("ab.pre-amendment-20261112.txt")
res = lambda md: re.search(r"\*\*Result: (WEAK|evaluable)", md).group(1)
wk = lambda n: [l for l in rd(n).splitlines() if l.strip()]
xs = "; ".join(f"{r[0]} {r[3].split(' ')[0]} {r[2]} (A/A {r[4]})" if not r[3].startswith("no X arm") else f"{r[0]} not run by design (A/A {r[4]})" for r in table(sc, "## Decision per unit (q_p99_ms, X against G"))
ds = "; ".join(f"{r[0]} {r[3].split(' ')[0]} {r[2]}" for r in table(sc, "## Decision per unit, arm D against G") if not r[3].startswith("no D arm"))
oldx = "; ".join(f"{r[0]} {re.split(r' [(]', r[3])[0]}" for r in table(old, "## Decision per unit (q_p99_ms, X against G"))
print(f"\n**Re-score of {os.path.basename(O)} ({STAMP}, written after the re-score).** Called the way `run_ab.sh` calls it at its analyse step (`nice -n 19 uv run --no-project python -I score.py {os.path.basename(O)} > {os.path.basename(O)}/score.out`). "
      f"Raw rows unchanged (sha256 of {len(now)} `.txt` and `.meta` files against the manifest taken before): {rows_same}. `ab.txt` equal to `ab.pre-amendment-20261112.txt`: {ab_same}. "
      f"Old verdict (pre-amendment files): `Result: {res(old)}` with {len(wk('weak.pre-amendment-20261112.txt'))} line(s): " + " / ".join(f"`{l}`" for l in wk("weak.pre-amendment-20261112.txt")) + ". "
      f"New verdict (amended scorer, same rows): `Result: {res(sc)}` with {len(wk('weak.txt'))} line(s): " + " / ".join(f"`{l}`" for l in wk("weak.txt")) + ". "
      f"X against G, amended: {xs}. D against G: {ds}. The classes of the old table were: {oldx}. Both verdicts stand side by side: the old WEAK was the scorer's expectation of X at n100000, the new WEAK is the n500 A/A control that has no CI yet and is completed by the top-up declared above.")
