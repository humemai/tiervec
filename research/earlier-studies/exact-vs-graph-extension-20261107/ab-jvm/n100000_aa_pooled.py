#!/usr/bin/env python3
"""n100000_aa_pooled.py [--base OUT] [--topup OUT] [--out FILE] (2026-11-12): the n100000 A/A completion of the JVM OUT declared in DESIGN.md, "n100000 A/A completion of ab-jvm (2026-11-13)", before any top-up row existed.
Reads the n100000 runs (arms G and Z, CHECK ok) of the base OUT (default: this folder, ab-jvm) and, if it exists, of the top-up OUT (default: ../ab-jvm-n100000-aa), writes ONE figure file per figure (q_p99_ms, q_p50_ms) with
the base rounds as they are and the top-up rounds 1.. renumbered +100 (round 0 of the top-up is left out; ab.py drops round 0 of the base itself), and runs `tools/ab.py --noise` once per figure, as score.py does.
Counted when ab.py has 7 or more clean pairs and both CIs contain 1.00; a CI that excludes 1.00 is a bias (unit stays weak); fewer than 7 pairs is pending. The pooling is allowed only when both pins.txt are equal.
Read-only on every raw and pinned file; writes FILE (default n100000-aa-pooled.txt in the base OUT) and the derived figure files next to it (fig-n100000-aa-pooled-*.jsonl).
Run: uv run --no-project --python 3.12 python -I n100000_aa_pooled.py"""
import glob, json, os, re, subprocess, sys
H = os.path.dirname(os.path.abspath(__file__)); AB = os.path.join(H, "../../../tools/ab.py")
NOISE = os.environ.get("SCORE_NOISE") or os.path.expanduser("~/build-scratch/laptop_noise.jsonl")
args = sys.argv[1:]
def opt(name, default): return os.path.abspath(args[args.index(name) + 1]) if name in args else default
BASE = opt("--base", H); TOP = opt("--topup", os.path.join(os.path.dirname(H), "ab-jvm-n100000-aa")); OUT = opt("--out", os.path.join(BASE, "n100000-aa-pooled.txt"))
FIGS = ["q_p99_ms", "q_p50_ms"]

def load(O):
    runs = {}
    for meta in glob.glob(os.path.join(O, "ab", "n100000.*.*.meta")):
        p = os.path.basename(meta)[:-5].split(".")
        if len(p) != 3 or not p[2].isdigit() or p[1] not in ("G", "Z"): continue
        f = meta[:-5] + ".txt"
        if not os.path.exists(f): continue
        t = open(f, errors="replace").read()
        if not re.search(r"^CHECK ok n100000\." + p[1] + r"\s*$", t, re.M): continue
        runs[(int(p[2]), p[1])] = ({m.group(1): float(m.group(2)) for m in re.finditer(r"^RESULT (\w+) (\S+) \S+", t, re.M)}, json.load(open(meta)))
    return runs

def rows_for(runs, fig, offset=0, skip_round0=False):
    rows = []
    for k in sorted({k for (k, a) in runs}):
        if skip_round0 and k == 0: continue
        ra, rb = runs.get((k, "G")), runs.get((k, "Z"))
        if ra is None or rb is None or fig not in ra[0] or fig not in rb[0] or ra[0][fig] <= 0 or rb[0][fig] <= 0: continue
        rows += [{"round": k + offset, "arm": "A", "value": ra[0][fig], **ra[1]}, {"round": k + offset, "arm": "B", "value": rb[0][fig], **rb[1]}]
    return rows

def call_ab(rows, path):
    open(path, "w").write("\n".join(json.dumps(r) for r in rows) + "\n")
    out = subprocess.run([sys.executable, AB, path] + ([] if NOISE == "none" else ["--noise", NOISE]), capture_output=True, text=True).stdout
    n = int((re.search(r"clean pairs (\d+)", out) or [0, 0])[1])
    mm = re.search(r"median ratio B vs A ([\d.]+)  95% CI \[([\d.]+), ([\d.]+)\]", out)
    return out, n, ((float(mm.group(1)), float(mm.group(2)), float(mm.group(3))) if mm else None), ("COLLISION:" in out)

base = load(BASE); top = load(TOP) if os.path.isdir(os.path.join(TOP, "ab")) else {}
base_pins = open(os.path.join(BASE, "pins.txt")).read().strip()
top_pins = open(os.path.join(TOP, "pins.txt")).read().strip() if top and os.path.exists(os.path.join(TOP, "pins.txt")) else None
pooled_ok = bool(top) and top_pins == base_pins
lines = [f"# n100000 A/A completion (n100000_aa_pooled.py): base {os.path.basename(BASE)}" + (f" + top-up {os.path.basename(TOP)}" if top else " (no top-up OUT on disk yet)"),
         f"# pins.txt of the top-up equals the base: {pooled_ok}" if top else "# no top-up rows: only the base rounds are read, and ab.py needs 7 clean pairs for a CI"]
results = {}
selfcheck = []
base_ab = open(os.path.join(BASE, "ab.txt")).read()
for fig in FIGS:
    # base alone: must reproduce the scorer's own block of ab.txt (a check of this script, not a result)
    out0, n0, r0, c0 = call_ab(rows_for(base, fig), os.path.join(BASE, "ab", f"fig-n100000-aa-base-{fig}.jsonl"))
    m = re.search(r"== n100000 G -> Z " + fig + r"\n(.*?)(?=\n== |\Z)", base_ab, re.S)
    selfcheck.append(bool(m) and m.group(1).strip() == out0.strip())
    rows = rows_for(base, fig) + (rows_for(top, fig, offset=100, skip_round0=True) if pooled_ok else [])
    out, n, r, coll = call_ab(rows, os.path.join(BASE, "ab", f"fig-n100000-aa-pooled-{fig}.jsonl")) if pooled_ok else (out0, n0, r0, c0)
    results[fig] = (n, r, coll)
    lines += ["", f"== n100000 G -> Z {fig} ({'pooled base + top-up' if pooled_ok else 'base only'})", out.rstrip()]
lines += ["", f"self-check: the base-only call reproduces the scorer's block of ab.txt for every figure: {all(selfcheck)} {selfcheck}"]
n = min(results[f][0] for f in FIGS); cis = [results[f][1] for f in FIGS]; coll = any(results[f][2] for f in FIGS)
if top and not pooled_ok: status = "NOT POOLED: the pins.txt of the top-up differs from the base"
elif coll: status = "WEAK: COLLISION in a pooled figure"
elif n < 7 or any(c is None for c in cis): status = f"PENDING: {n} clean pairs, ab.py needs 7 for a CI" + ("" if top else " (no top-up rows on disk)")
elif all(c[1] <= 1.0 <= c[2] for c in cis): status = f"COUNTED: {n} clean pairs, the CIs of q_p99_ms and q_p50_ms both contain 1.00"
else: status = f"BIAS: {n} clean pairs, a CI excludes 1.00: unit n100000 stays weak and carries no verdict"
lines += ["", "n100000 A/A: " + status]
open(OUT, "w").write("\n".join(lines) + "\n"); print("\n".join(lines))
sys.exit(0 if status.startswith("COUNTED") else 3)
