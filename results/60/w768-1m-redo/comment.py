import csv, re, sys
def rows(p): return list(csv.DictReader(open(p), delimiter="\t"))
orig = rows("results/60/results.tsv"); redo = rows("results/60/w768-1m-redo/results.tsv")
an_o = open("results/60/analysis.txt").read(); an_r = open("results/60/w768-1m-redo/analysis.txt").read()
def verdicts(an):
    v = {}
    for line in an.splitlines():
        f = line.split("\t")
        if len(f) == 11 and f[0].isdigit(): v[int(f[0])] = (f[9], f[10], max(float(f[5]), float(f[6])))
    return v
vo, vr = verdicts(an_o), verdicts(an_r)
key = lambda r: (r["mode"], int(r["writers"]), int(r["readers"]))
oidx = {key(r): i + 1 for i, r in enumerate(orig)}
n0 = lambda x: "NA" if x == "NA" else f"{float(x):,.0f}"
n3 = lambda x: "NA" if x == "NA" else f"{float(x):.3f}"
assert all(v[1] == "valid" for v in vr.values()), vr
L = []
p = L.append
p(f"The `w768-1m-redo` run is done and all {len(redo)} of its cells are read: foreign CPU stayed at or below {max(v[2] for v in vr.values()):.3f} cores in every cell window (bound 0.5), `throttle_ms` was 0, `wrongAnswers` 0, and the live count was 1,000,000 after every cell. It ran the 8 closed-loop cells with 1 or 2 writers and 0, 1, 4, or 8 readers: cells 7 to 11 of the first run, which were not read, plus cells 4 to 6, which were, as a check that the two runs agree.")
p("")
p("| First-run cell | `w` | `r` | First run | Write steps/s (first / redo) | Searches/s (first / redo) | Search p99 ms (first / redo) | Add max ms (redo) |")
p("| ---: | ---: | ---: | --- | ---: | ---: | ---: | ---: |")
for i, r in enumerate(redo, 1):
    o = orig[oidx[key(r)] - 1]; c = oidx[key(r)]
    first = "read" if vo[c][1] == "valid" else "not read"
    p(f"| {c} | {r['writers']} | {r['readers']} | {first} | {n0(o['writeStepsPerSec'])} / {n0(r['writeStepsPerSec'])} | {n0(o['searchesPerSec'])} / {n0(r['searchesPerSec'])} | {n3(o['searchP99Ms'])} / {n3(r['searchP99Ms'])} | {float(r['addMaxMs']):,.1f} |")
p("")
p("The first-run figures of cells 7 to 11 are shown only for comparison; they stay not read. The redo's figures replace them. The files and `analysis.txt` are in `results/60/w768-1m-redo/` (https://github.com/humemai/tiervec/pull/566); `report.py` from `results/60/` computes them: `uv run --no-project python -I ../report.py .` from that folder.")
sys.stdout.write("\n".join(L) + "\n")
# agreement on the cells both runs read
def pct(a, b): return 100.0 * (float(b) - float(a)) / float(a)
chk = []
for r in redo:
    c = oidx[key(r)]
    if vo[c][1] == "valid":
        o = orig[c - 1]
        chk.append((c, pct(o["writeStepsPerSec"], r["writeStepsPerSec"]), None if o["searchP99Ms"] == "NA" else pct(o["searchP99Ms"], r["searchP99Ms"]), None if o["searchesPerSec"] in ("0", "0.0") else pct(o["searchesPerSec"], r["searchesPerSec"])))
small = [x for x in chk if abs(x[1]) < 5 and (x[2] is None or abs(x[2]) < 5) and (x[3] is None or abs(x[3]) < 5)]
big = [x for x in chk if x not in small]
M = []
M.append("Agreement on the cells both runs read: " + "; ".join(f"cell {c}: write steps {w:+.1f}%" + ("" if p99 is None else f", search p99 {p99:+.1f}%") + ("" if s is None else f", searches {s:+.1f}%") for c, w, p99, s in chk) + ".")
if big:
    M.append(f"So cell{'s' if len(big) > 1 else ''} {' and '.join(str(x[0]) for x in big)} did not repeat within 5 percent on every figure. Observed: in the cells with 4 or 8 readers beside writers the slowest add takes about 10,000 ms in the redo. Inferred, not tested: that equals the bounded back-pressure wait (`addMaxMs` times the whole `add` call, so this is not shown by the figures), and those cells depend on when seals and merges fall inside the 60 s window, so one run per cell gives their order of magnitude and not a figure to within a few percent; repeated runs per cell would be needed for that.")
sys.stdout.write("\n" + "\n\n".join(M) + "\n")
