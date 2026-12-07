#!/usr/bin/env python3
"""REMOVE WHEN: the exact-vs-graph-agent-memory-20261101 study is reported or dropped. score.py OUTDIR: OUTDIR/ab/<unit>.<arm>.<k>.{txt,meta} (run_ab.sh) -> per-pair, per-figure rounds jsonl (A = G, B = X or Z, same unit and round)
-> tools/ab.py --noise -> OUTDIR/ab-score.md (tables, the decision of README.md "Rule", the claims it allows), OUTDIR/ab.txt ('== <unit> G -> <arm> <figure>' blocks), OUTDIR/weak.txt (one line per weakness, each starting with its unit,
or "(all)"; empty = not weak). Ratio B/A > 1 means B is slower / costlier. Exit 0 = evaluable, 3 = WEAK (run_ab.sh tops up the units named in weak.txt, then it is reported as weak, never as a verdict). WRITTEN 2026-11-01, NOT RUN.
Pattern of ../agent-memory-20261028/score.py. The decision per unit is on q_p99_ms of X against G (README "Rule"); the A/A pair Z against G must show no difference on q_p50_ms and q_p99_ms, or the unit is weak."""
import glob, json, os, re, statistics, subprocess, sys
H = os.path.dirname(os.path.abspath(__file__)); AB = os.path.join(H, "../../tools/ab.py"); NOISE = os.environ.get("SCORE_NOISE") or os.path.expanduser("~/build-scratch/laptop_noise.jsonl")  # SCORE_NOISE=none: synthetic rounds only
O = os.path.abspath(sys.argv[1]); D = os.path.join(O, "ab")
UNITS = ["n2000", "n10000", "n30000", "n100000"]   # n2000 = the dry-run world only (never in the timed OUTs)
NMIN = {"n2000": 1, "n10000": 10, "n30000": 10, "n100000": 3}   # clean pairs; n100000 has only 3: enough for a factor >= 2 claim, not for a smaller one (rule below)
ARMS = ["G", "X", "Z"]; GATING = "q_p99_ms"; REPORTED = ["q_p50_ms", "q_p95_ms", "ins_p50_ms", "ins_p99_ms", "turn_p99_ms", "loop_wall_s", "cpu_s", "rss_mb"]
THRESH = 1.10   # the rule: X's p99 exceeds G's by more than 10 percent
ONLY = os.environ.get("UNITS_ONLY")
try: OUT_UNITS = re.search(r"; units ([^;]*); arms:", open(os.path.join(O, "arms.txt")).readline()).group(1).split()   # amendment 2026-11-08: only the units of THIS OUT are decided (the first version counted n2000, the dry-run world, as a unit needing a pair, which marked every timed OUT WEAK)
except (OSError, AttributeError): OUT_UNITS = None
units = [u for u in UNITS if (not ONLY or u in ONLY.split()) and (OUT_UNITS is None or u in OUT_UNITS)]
runs, failed = {}, []
for meta in glob.glob(f"{D}/*.meta"):
    p = os.path.basename(meta)[:-5].split(".")
    if len(p) != 3 or not p[2].isdigit() or p[0] not in units or p[1] not in ARMS: continue
    unit, arm, k = p[0], p[1], int(p[2]); f = meta[:-5] + ".txt"
    if not os.path.exists(f): continue
    t = open(f, errors="replace").read()
    if not re.search(r"^CHECK ok " + re.escape(f"{unit}.{arm}") + r"\s*$", t, re.M):
        m = re.search(r"^CHECK FAIL .*$", t, re.M); failed.append((unit, arm, k, m.group(0) if m else "no CHECK line")); continue
    runs[(unit, arm, k)] = ({m.group(1): float(m.group(2)) for m in re.finditer(r"^RESULT (\w+) (\S+) \S+", t, re.M)}, json.load(open(meta)))
weak, raw, res = [], [], {}
try: PKGTXT = open(os.path.join(O, "arms.txt")).readline().split(", engine")[0]
except OSError: PKGTXT = "package unknown"
md = ["# ab.py score: exact scan (X) against the LSM_VECTOR graph (G, explicit idle builds) on the agent-memory workload (" + PKGTXT + ", engine a3a5d12457, bindings 2f28a328be)\n",
      "ab.py --noise, round 0 dropped, ratio B / A with A = G, > 1 means B is slower / costlier. Figures are per run over all T turns: query latency of all queries of a turn (1 read-your-writes + 3 from the set). Z is G again (A/A): its ratio shows the noise floor of the method.\n",
      "| unit | arm B | figure | clean pairs | median ratio | 95% CI | note |", "|---|---|---|---|---|---|---|"]
def ab_for(u, b, name):
    rows = []
    for k in sorted({k for (uu, a, k) in runs if uu == u}):
        ra, rb = runs.get((u, "G", k)), runs.get((u, b, k))
        if ra is None or rb is None or name not in ra[0] or name not in rb[0] or ra[0][name] <= 0 or rb[0][name] <= 0: continue
        rows += [{"round": k, "arm": "A", "value": ra[0][name], **ra[1]}, {"round": k, "arm": "B", "value": rb[0][name], **rb[1]}]
    if not rows: return None
    p = f"{D}/fig-{u}-{b}-{name}.jsonl"; open(p, "w").write("\n".join(json.dumps(r) for r in rows) + "\n")
    out = subprocess.run([sys.executable, AB, p] + ([] if NOISE == "none" else ["--noise", NOISE]), capture_output=True, text=True).stdout
    raw.append(f"== {u} G -> {b} {name}\n{out}")
    n = int((re.search(r"clean pairs (\d+)", out) or [0, 0])[1]); mm = re.search(r"median ratio B vs A ([\d.]+)  95% CI \[([\d.]+), ([\d.]+)\]", out)
    med, lo, hi = (float(mm.group(1)), float(mm.group(2)), float(mm.group(3))) if mm else (None, None, None)
    return n, med, lo, hi, ("COLLISION:" in out)
for u in units:
    for b in ("X", "Z"):
        for name in [GATING] + REPORTED:
            r = ab_for(u, b, name)
            if r is None: continue
            n, med, lo, hi, coll = r; res[(u, b, name)] = r
            md.append(f"| {u} | {b} | {name} | {n} | {med if med is not None else '-'} | {'[%s, %s]' % (lo, hi) if med is not None else '-'} | {'COLLISION' if coll else ''} |")
            if coll and name in (GATING, "q_p50_ms"): weak.append(f"{u} {b} {name}: COLLISION (another timed job overlapped)")
# ---- decision per unit (README "Rule")
md += ["", "## Decision per unit (q_p99_ms, X against G; written before any run, README \"Rule\")", "", "| unit | clean pairs needed | X/G p99 ratio (95% CI) | verdict | A/A (Z/G) p99 and p50 CIs contain 1.00 |", "|---|---|---|---|---|"]
verdict = {}
for u in units:
    r = res.get((u, "X", GATING)); nmin = NMIN[u]
    aa = [res.get((u, "Z", nm)) for nm in (GATING, "q_p50_ms")]
    aa_ok = all(x is not None and x[1] is not None and x[2] <= 1.0 <= x[3] for x in aa)
    aa_txt = "yes" if aa_ok else ("NO" if all(x is not None and x[1] is not None for x in aa) else "n/a")
    if r is None or r[1] is None or r[0] < nmin:
        verdict[u] = "not evaluable"; weak.append(f"{u} X {GATING}: n = {r[0] if r else 0} < {nmin} clean pairs")
        md.append(f"| {u} | {nmin} | {'-' if r is None else r[1]} | not evaluable | {aa_txt} |"); continue
    n, med, lo, hi, coll = r
    big = lo > (1.0 if n >= 10 else 2.0)    # fewer than 10 pairs: only a factor >= 2 counts as a difference (README "Rule")
    if med > THRESH and big: v = "GRAPH (X slower than G by more than 10 percent)"
    elif hi <= THRESH: v = "EXACT-OK (X no more than 10 percent slower than G, upper CI end <= 1.10)"
    else: v = "undecided"; weak.append(f"{u} X {GATING}: ratio {med} CI [{lo}, {hi}] decides neither GRAPH nor EXACT-OK")
    if not aa_ok and aa_txt == "NO": weak.append(f"{u} Z/G: the A/A pair differs (a CI excludes 1.00): the method has a bias here")
    if n < nmin: weak.append(f"{u}: n = {n} < {nmin}")
    verdict[u] = v.split(" ")[0]
    md.append(f"| {u} | {nmin} | {med} [{lo}, {hi}] (n {n}) | {v} | {aa_txt} |")
order = [u for u in units if u != "n2000"]
g = [int(u[1:]) for u in order if verdict.get(u) == "GRAPH"]; e = [int(u[1:]) for u in order if verdict.get(u) == "EXACT-OK"]
if not weak and g:
    lo_n = max([x for x in e if x < min(g)] or [0])
    cross = f"The crossover N0 lies above {lo_n} (X within 10 percent of G) and at or below {min(g)} (X slower by more than 10 percent)." if lo_n else f"X is already slower than G by more than 10 percent at the smallest N0 measured ({min(g)})."
elif not weak: cross = "No unit reached GRAPH: exact search stays within 10 percent of the graph at every N0 measured."
else: cross = "Not decided (weak units listed below)."
md += ["", "**Crossover: " + cross + "**"]
md += ["", "## Per arm (kept rounds >= 1; medians; completeness and recall over ALL kept runs)", "",
       "| unit | arm | runs | reads complete (ryw misses / short reads) | recall@10 min..median | q p50 ms | q p99 ms | ins p50 ms | ins p99 ms | stall s (builds) | cpu cores | loop wall s | rss MB | X us/row |", "|---|---|---|---|---|---|---|---|---|---|---|---|---|---|"]
for u in units:
    for a in ARMS:
        rr = [v[0] for (uu, aa, k), v in runs.items() if uu == u and aa == a and k >= 1]
        if not rr: continue
        med = lambda nm: statistics.median([v[nm] for v in rr if nm in v]) if any(nm in v for v in rr) else float("nan")
        miss = int(sum(v.get("ryw_miss", 0) for v in rr)); sh = int(sum(v.get("short_reads", 0) for v in rr)); rc = [v["recall10"] for v in rr if "recall10" in v]
        md.append(f"| {u} | {a} | {len(rr)} | {'yes' if miss == 0 and sh == 0 else 'NO'} ({miss} / {sh}) | {min(rc):.4f}..{statistics.median(rc):.4f} | {med('q_p50_ms'):.2f} | {med('q_p99_ms'):.2f} | {med('ins_p50_ms'):.2f} | {med('ins_p99_ms'):.2f} | {med('stall_s'):.1f} ({med('explicit_builds'):.0f}) | {med('cpu_cores'):.2f} | {med('loop_wall_s'):.0f} | {med('rss_mb'):.0f} | {med('x_us_per_row'):.2f} |")
md += ["", f"Runs without CHECK ok: {len(failed)}" + ("".join(f"\n- {x[0]}.{x[1]} round {x[2]}: {x[3]}" for x in failed[:10]))]
if failed: weak.append(f"(all) {len(failed)} run(s) without CHECK ok (first: {failed[0][0]}.{failed[0][1]} round {failed[0][2]}: {failed[0][3]})")
md += ["", "**Result: " + ("WEAK, not reportable: top-up rounds or rerun (" + "; ".join(weak[:6]) + (f"; and {len(weak) - 6} more" if len(weak) > 6 else "") + ")." if weak else "evaluable: every unit decided, A/A clean, no collision; read the decisions above with the README \"Rule\".") + "**"]
open(f"{O}/ab-score.md", "w").write("\n".join(md) + "\n"); open(f"{O}/ab.txt", "w").write("\n".join(raw)); open(f"{O}/weak.txt", "w").write("".join(x + "\n" for x in weak))
print("\n".join(md)); sys.exit(3 if weak else 0)
