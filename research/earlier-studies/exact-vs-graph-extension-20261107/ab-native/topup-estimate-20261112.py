#!/usr/bin/env python3
"""topup-estimate-20261112.py [OUTDIR]: ESTIMATE (not measured) of the n500 A/A top-up OUT, from the n500 runs of OUTDIR (default: this folder). Read-only; prints the figures that the amendment and the queue comment quote.
Run: uv run --no-project --python 3.12 python -I topup-estimate-20261112.py"""
import glob, json, os, re, statistics, sys
O = os.path.abspath(sys.argv[1]) if len(sys.argv) > 1 else os.path.dirname(os.path.abspath(__file__)); AB = os.path.join(O, "ab")
ROUNDS_TOPUP = 6   # rounds 1..6 kept, round 0 is the warm-up that ab.py drops
rounds = {}
for m in glob.glob(AB + "/n500.*.*.meta"):
    p = os.path.basename(m)[:-5].split(".")
    if len(p) != 3 or not p[2].isdigit(): continue
    rounds.setdefault(int(p[2]), {})[p[1]] = json.load(open(m))
full = {k: v for k, v in rounds.items() if set(v) >= {"G", "X", "Z"}}
wall = {k: max(a["t1"] for a in v.values()) - min(a["t0"] for a in v.values()) for k, v in full.items()}
runs = {a: statistics.median(v[a]["t1"] - v[a]["t0"] for v in full.values()) for a in "GXZ"}
gap = [full[k][b]["t0"] - full[k][a]["t1"] for k in full for a, b in (("G", "X"), ("X", "Z"), ("Z", "X"), ("X", "G"), ("G", "Z"), ("Z", "G")) if a in full[k] and b in full[k] and full[k][b]["t0"] > full[k][a]["t1"] and full[k][b]["t0"] - full[k][a]["t1"] < 600]
ab = open(os.path.join(O, "ab.txt")).read()
def pairs(fig):
    blk = re.search(r"== n500 G -> " + fig + r"\n(.*?)(?=\n== |\Z)", ab, re.S).group(1); return int(re.search(r"clean pairs (\d+)", blk).group(1))
zg, xg = pairs("Z q_p99_ms"), pairs("X q_p99_ms"); kept = len([k for k in full if k >= 1])
p = zg / kept
mw = statistics.median(wall[k] for k in full)
n_rounds = ROUNDS_TOPUP + 1
print(f"n500 unit-rounds on disk in {os.path.basename(O)}: {len(full)} (rounds {min(full)}..{max(full)}); kept rounds (>= 1): {kept}")
print(f"median run seconds: G {runs['G']:.0f}, X {runs['X']:.0f}, Z {runs['Z']:.0f}; median unit-round wall (first start to last end) {mw:.0f} s; median gap between two runs of a round {statistics.median(gap):.0f} s")
print(f"observed clean pairs: Z/G q_p99_ms {zg} of {kept} kept rounds (yield {p:.2f}), X/G q_p99_ms {xg} of {kept}; ab.py prints a median and a CI only from 7 clean pairs")
print(f"top-up: rounds 0..{ROUNDS_TOPUP} = {n_rounds} unit-rounds, {ROUNDS_TOPUP} kept; ESTIMATE (not measured) {n_rounds * mw / 3600:.1f} h of timed lane at {mw:.0f} s per unit-round (gates and cooling between rounds not counted: add about 10 percent)")
print(f"expected clean Z/G pairs in the top-up at the observed yield: {ROUNDS_TOPUP * p:.1f}; P(at least 1, so that 6 + new >= 7) = {1 - (1 - p) ** ROUNDS_TOPUP:.3f} (independent rounds at the observed yield, an assumption)")
print(f"pairs needed for the A/A CI by ab.py: 7; already have {zg}; missing {7 - zg}")
