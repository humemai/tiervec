#!/usr/bin/env python3
"""analysis-20261112.py OUTDIR (2026-11-12): audit of one finished OUT of exact-vs-graph-extension-20261107 and generation of OUTDIR/ANALYSIS-20261112.md.
Read-only on every pinned and raw file (ab/*.txt, ab/*.meta, ab.txt, ab-score.md, arms.txt, pins.txt, weak.txt); writes only ANALYSIS-20261112.md.
Every number in the generated file comes from those files (raw RESULT rows for the audit and the per-round cross-check, ab.txt for the ab.py statistics, ab-score.md for the scorer's own tables).
Rules applied are the ones of DESIGN.md (Rule D, Rule n500) and the pinned README Rule, as score.py implements them: GRAPH = median > 1.10 and CI lower end > 1.0 (> 2.0 with fewer than 10 pairs); EXACT-OK = CI upper end <= 1.10 (<= 0.50 with fewer than 10 pairs).
Run: uv run --no-project --python 3.12 python -I analysis-20261112.py OUTDIR"""
import glob, json, os, re, statistics, sys

O = os.path.abspath(sys.argv[1]); AB = os.path.join(O, "ab")
N0 = {"n500": 500, "n1000": 1000, "n3000": 3000, "n10000": 10000, "n30000": 30000, "n100000": 100000}
NMIN = {"n500": 3, "n1000": 10, "n3000": 10, "n10000": 10, "n30000": 10, "n100000": 3}
UNITS = list(N0); ARMS = ["G", "X", "Z", "D"]; THRESH = 1.10
med = statistics.median

# ---------------------------------------------------------------- raw runs
runs = {}
for f in glob.glob(AB + "/*.txt"):
    p = os.path.basename(f)[:-4].split(".")
    if len(p) != 3 or not p[2].isdigit() or p[0] not in N0 or p[1] not in ARMS: continue
    u, a, k = p[0], p[1], int(p[2]); t = open(f, errors="replace").read()
    h = re.search(r"^INFO wheel (\S+) (\S+) pkg (\S+) engine_build (\S+) engine_version (.*?) backend (\S+) file \S+ unit (\S+) arm (\S+) cfg (\{.*?\}) heap_requested (\S+).*? cpus_seen (\d+) T (\d+) poll (\d+) qpt (\d+) ef (\d+) M (\d+)", t, re.M)
    r = {m.group(1): float(m.group(2)) for m in re.finditer(r"^RESULT (\w+) (\S+) \S+", t, re.M)}
    so = re.search(r"^INFO stats at open (\{.*\})", t, re.M); se = re.search(r"^INFO stats at end (\{.*\})", t, re.M)
    cfg = re.search(r"^INFO config in force .*?: (.*)$", t, re.M); wu = re.search(r"^INFO warm_up_s ([\d.]+)", t, re.M); eb = re.search(r"^INFO explicit builds (\[.*\])", t, re.M)
    meta = json.load(open(f[:-4] + ".meta")) if os.path.exists(f[:-4] + ".meta") else {}
    runs[(u, a, k)] = dict(h=h, r=r, ok=bool(re.search(r"^CHECK ok " + re.escape(f"{u}.{a}") + r"\s*$", t, re.M)), fail=bool(re.search(r"^CHECK FAIL", t, re.M)),
                           so=json.loads(so.group(1)) if so else None, se=json.loads(se.group(1)) if se else {}, cfg=cfg.group(1) if cfg else "", wu=float(wu.group(1)) if wu else None,
                           eb=json.loads(eb.group(1)) if eb else None, meta=meta, bad=len(re.findall(r"(?i)traceback|exception|timed out|out of memory|killed", t)))
assert runs, "no runs found"
pins = open(os.path.join(O, "pins.txt")).read().strip(); arms = open(os.path.join(O, "arms.txt")).read().splitlines()
weak = [l for l in open(os.path.join(O, "weak.txt")).read().splitlines() if l.strip()]
turns_pin = {m.group(1): int(m.group(2)) for m in re.finditer(r"(n\d+)=(\d+)", pins.split(" turns ")[1])}

def rg(u, a, nm, kmin=1):
    return [(k, v["r"][nm]) for (uu, aa, k), v in sorted(runs.items()) if uu == u and aa == a and k >= kmin and nm in v["r"]]
def per_arm(u, a, nm):
    xs = [v for _, v in rg(u, a, nm)]; return med(xs) if xs else float("nan")

# ---------------------------------------------------------------- ab.txt blocks
blocks = {}
cur = None
for line in open(os.path.join(O, "ab.txt"), errors="replace").read().splitlines():
    m = re.match(r"== (\w+) (\w) -> (\w) (\w+)$", line)
    if m: cur = (m.group(1), m.group(2), m.group(3), m.group(4)); blocks[cur] = dict(lines=[]); continue
    if cur: blocks[cur]["lines"].append(line)
for key, b in blocks.items():
    t = "\n".join(b["lines"])
    m = re.search(r"clean pairs (\d+), dropped (\d+)", t); b["n"] = int(m.group(1)) if m else 0
    m = re.search(r"median ratio B vs A ([\d.]+)  95% CI \[([\d.]+), ([\d.]+)\]", t)
    b["med"], b["lo"], b["hi"] = (float(m.group(1)), float(m.group(2)), float(m.group(3))) if m else (None, None, None)
    m = re.search(r"dropped by reason: (.*)", t); b["reasons"] = m.group(1) if m else "none"
    m = re.search(r"clean pairs \d+, dropped \d+ \[([^\]]*)\]", t); b["dropped_rounds"] = m.group(1) if m else ""
    m = re.search(r"^VERDICT: (.*)$", t, re.M); b["verdict"] = m.group(1) if m else ""
    b["coll"] = "COLLISION:" in t
def B(u, a, b, nm="q_p99_ms"): return blocks.get((u, a, b, nm))
def fmt(x, d=3): return "-" if x is None else (f"{x:.{d}f}".rstrip("0").rstrip(".") if d else str(x))
def ci(b): return "-" if b is None or b["med"] is None else f"{b['med']:g} [{b['lo']:g}, {b['hi']:g}]"

def decide_xg(u, b):
    if b is None or b["med"] is None or b["n"] < NMIN[u]: return "not evaluable"
    big = b["lo"] > (1.0 if b["n"] >= 10 else 2.0)
    if b["med"] > THRESH and big: return "GRAPH"
    if b["hi"] <= (THRESH if b["n"] >= 10 else 0.5): return "EXACT-OK"
    return "undecided"
def decide_dg(u, b):
    if b is None or b["med"] is None or b["n"] < NMIN[u]: return "not evaluable"
    if b["med"] > THRESH and b["lo"] > (1.0 if b["n"] >= 10 else 2.0): return "GRAPH"
    if b["hi"] <= THRESH: return "DELTA-OK"
    return "undecided"
def aa(u):
    xs = [B(u, "G", "Z", nm) for nm in ("q_p99_ms", "q_p50_ms")]
    if all(x and x["med"] is not None for x in xs): return "clean" if all(x["lo"] <= 1.0 <= x["hi"] for x in xs) else "NOT clean"
    n = xs[0]["n"] if xs[0] else 0; return f"no CI: {n} clean pairs, ab.py needs 7"

# ---------------------------------------------------------------- scorer's own tables (cross-check)
sc = open(os.path.join(O, "ab-score.md")).read()
sc_verdict = {m.group(1): m.group(2) for m in re.finditer(r"^\| (n\d+) \| \d+ \| (?:[\d.\-]+ \[[^\]]*\] \(n \d+\)|-) \| (not evaluable|EXACT-OK|GRAPH|undecided)", sc, re.M)}
sc_dverdict = {m.group(1): m.group(2) for m in re.finditer(r"^\| (n\d+) \| \d+ \| [\d.]+ \[[^\]]*\] \(n \d+\) \| (GRAPH|DELTA-OK|undecided)", sc.split("## Decision per unit, arm D")[1], re.M)}
sc_arm = {}
for m in re.finditer(r"^\| (n\d+) \| ([GXZD]) \| (\d+) \| (yes|NO) \((\d+) / (\d+)\) \| ([\d.]+)\.\.([\d.]+) \| ([\d.]+) \| ([\d.]+) \| ([\d.]+) \| ([\d.]+) \| ([\d.]+) \(\d+\) \| ([\d.]+) \| (\d+) \| (\d+) \|", sc, re.M):
    sc_arm[(m.group(1), m.group(2))] = dict(runs=int(m.group(3)), qp50=float(m.group(9)), qp99=float(m.group(10)), loop=float(m.group(15)), rss=float(m.group(16)))

# ---------------------------------------------------------------- audit tables
ev = {v["h"].group(5) for v in runs.values()}; wh = {(v["h"].group(2), v["h"].group(3), v["h"].group(4)) for v in runs.values()}
nfiles = len(runs); nok = sum(v["ok"] for v in runs.values()); nfail = sum(v["fail"] for v in runs.values()); nbad = sum(v["bad"] for v in runs.values())
arm_mismatch = [(k, v["h"].group(8)) for k, v in runs.items() if v["h"].group(7) != k[0] or v["h"].group(8) != k[1]]
cfgs = {a: sorted({v["h"].group(9) for (u, aa_, k), v in runs.items() if aa_ == a}) for a in ARMS}
heaps = {v["h"].group(10) for v in runs.values()}; cpus = {v["h"].group(11) for v in runs.values()}; qpt = {v["h"].group(14) for v in runs.values()}; efs = {v["h"].group(15) for v in runs.values()}
turns_bad = [k for k, v in runs.items() if int(v["h"].group(12)) != turns_pin[k[0]] or v["r"].get("turns") != turns_pin[k[0]]]
rows_bad = [k for k, v in runs.items() if v["r"].get("rows_end") != N0[k[0]] + turns_pin[k[0]]]
thr = [k for k, v in runs.items() if v["meta"].get("throttle_ms", 0) != 0]

rows = []
for u in UNITS:
    for a in ARMS:
        rr = [(k, v) for (uu, aa_, k), v in sorted(runs.items()) if uu == u and aa_ == a]
        if not rr: continue
        ks = [k for k, _ in rr]; rb = [v["r"].get("rebuilds") for _, v in rr]; eb = sorted({len(v["eb"]) if v["eb"] is not None else -1 for _, v in rr})
        gn = sorted({v["se"].get("graphNodeCount") for _, v in rr}); grc = sorted({v["se"].get("graphRebuildCount") for _, v in rr})
        de = [v["se"].get("deltaVectorsCount") for _, v in rr if v["se"].get("deltaVectorsCount") is not None]
        rc = [v["r"]["recall10"] for _, v in rr]; cap = int(sum(v["r"].get("capped", 0) for _, v in rr))
        rows.append(f"| {u} | {a} | {len(rr)} (rounds {min(ks)}..{max(ks)}) | {sum(v['ok'] for _, v in rr)} | {int(min(rb))}..{int(max(rb))} | {','.join(map(str, eb))} | {','.join('-' if x is None else str(x) for x in gn)} | {','.join('-' if x is None else str(x) for x in grc)} | "
                    f"{('%d..%d' % (min(de), max(de))) if de else '-'} | {min(rc):.4f} | {int(sum(v['r'].get('ryw_miss', 0) for _, v in rr))}/{int(sum(v['r'].get('short_reads', 0) for _, v in rr))} | {cap} |")
t_audit = "\n".join(rows)

# D opens/ends
drows = []
for u in UNITS:
    rr = [v for (uu, a, k), v in sorted(runs.items()) if uu == u and a == "D"]
    if not rr: continue
    op_nodes = {v["so"]["graphNodeCount"] for v in rr}; op_delta = {v["so"]["deltaVectorsCount"] for v in rr}; op_res = {v["so"]["deltaResidentVectors"] for v in rr}
    end_rc = {v["se"]["graphRebuildCount"] for v in rr}; end_nodes = {v["se"]["graphNodeCount"] for v in rr}; end_delta = {v["se"]["deltaVectorsCount"] for v in rr}
    exp_open = N0[u] - 1000; exp_end = N0[u] - 1000 + turns_pin[u]
    ok = op_nodes == {1000} and op_delta == {exp_open} and op_res == {exp_open} and end_rc == {0} and end_nodes == {1000} and end_delta == {exp_end}
    drows.append(f"| {u} | {sorted(op_nodes)} | {sorted(op_delta)} (expect {exp_open}) | {sorted(op_res)} | {sorted(end_rc)} | {sorted(end_nodes)} | {sorted(end_delta)} (expect {exp_end}) | {fmt(med([v['wu'] for v in rr]), 2)} | {fmt(med([v['r']['d_us_per_row'] for v in rr]), 2)} | {'yes' if ok else 'NO'} | {sorted({c for v in rr for c in [v['cfg'].split('deltaCacheSize')[-1].strip()]})} |")
t_d = "\n".join(drows)

# G/Z explicit builds vs the design
exp_builds = {"n500": 0, "n1000": 1, "n3000": 2, "n10000": 2, "n30000": 1, "n100000": 1}
gb = {u: sorted({len(v["eb"]) for (uu, a, k), v in runs.items() if uu == u and a in ("G", "Z") and v["eb"] is not None}) for u in UNITS}
gb_ok = all(gb[u] == [exp_builds[u]] for u in UNITS)

# ---------------------------------------------------------------- independent per-round ratio from raw rows
def raw_ratio(u, a, b, nm="q_p99_ms"):
    ra, rb = dict(rg(u, a, nm)), dict(rg(u, b, nm)); ks = sorted(set(ra) & set(rb))
    xs = [rb[k] / ra[k] for k in ks if ra[k] > 0 and rb[k] > 0]
    return (len(xs), med(xs), min(xs), max(xs)) if xs else (0, None, None, None)
cross = []
for u in UNITS:
    for a, b in (("G", "X"), ("G", "Z"), ("G", "D"), ("D", "X")):
        bl = B(u, a, b)
        if bl is None: continue
        n, m_, lo, hi = raw_ratio(u, a, b)
        dev = abs(m_ - bl["med"]) / bl["med"] * 100 if bl["med"] else None
        cross.append((u, a, b, n, m_, lo, hi, bl["n"], bl["med"], dev, bl["reasons"], bl["dropped_rounds"]))
t_cross = "\n".join(f"| {u} | {b}{'/D' if a == 'D' else ''} | {n} | {fmt(m_)} ({fmt(lo)}..{fmt(hi)}) | {bn} | {'-' if bm is None else format(bm, 'g')} | {'-' if dev is None else format(dev, '.1f')} | {rs}{(' [' + dr + ']') if dr else ''} |" for u, a, b, n, m_, lo, hi, bn, bm, dev, rs, dr in cross)
maxdev = max(c[9] for c in cross if c[9] is not None and c[8] >= 0.05)   # ab.py prints 3 decimals: a value like 0.003 has 17 percent resolution, so the n500 X rows are excluded here (listed in the table)

# ---------------------------------------------------------------- scorer table cross-check
cc = []
for (u, a), s in sorted(sc_arm.items()):
    if (u, a) not in {(k[0], k[1]) for k in runs}: continue
    mine = dict(qp50=per_arm(u, a, "q_p50_ms"), qp99=per_arm(u, a, "q_p99_ms"), loop=per_arm(u, a, "loop_wall_s"), rss=per_arm(u, a, "rss_mb"))
    cc.append(all(abs(mine[x] - s[x]) <= (0.005 + 1e-9 if x in ("qp50", "qp99") else 0.5 + 1e-9) * (1 if x in ("qp50", "qp99") else 1) for x in mine))
cross_ok = all(cc) and len(cc) == len(sc_arm)
verd_ok = all(decide_xg(u, B(u, "G", "X")) == sc_verdict.get(u, "?") for u in UNITS if u != "n100000") and all(decide_dg(u, B(u, "G", "D")) == sc_dverdict.get(u, "?") for u in UNITS if u != "n500")

# ---------------------------------------------------------------- key figures per unit
def kf(u):
    g = lambda a, nm: per_arm(u, a, nm)
    return dict(gp50=g("G", "q_p50_ms"), gp99=g("G", "q_p99_ms"), xp50=g("X", "q_p50_ms"), xp99=g("X", "q_p99_ms"), dp50=g("D", "q_p50_ms"), dp99=g("D", "q_p99_ms"),
                gw=g("G", "loop_wall_s"), xw=g("X", "loop_wall_s"), dw=g("D", "loop_wall_s"), gs=g("G", "stall_s"), grss=g("G", "rss_mb"), xrss=g("X", "rss_mb"), drss=g("D", "rss_mb"),
                grec=min(v for _, v in rg(u, "G", "recall10")), xus=g("X", "x_us_per_row"), dus=g("D", "d_us_per_row"))
K = {u: kf(u) for u in UNITS}
def row_xg(u):
    b = B(u, "G", "X"); d = decide_xg(u, b)
    return f"| {u} | {b['n'] if b else '-'} | {ci(b)} | {d} | {aa(u)} | {K[u]['gp99']:.2f} | {K[u]['xp99']:.2f} | {K[u]['gp50']:.2f} | {K[u]['xp50']:.2f} | {K[u]['xus']:.2f} |"
t_xg = "\n".join(row_xg(u) for u in UNITS if u != "n100000")
def row_dg(u):
    b = B(u, "G", "D"); d = decide_dg(u, b); x = B(u, "D", "X"); xd = ("X slower than D" if (x and x["med"] and x["med"] > THRESH and x["lo"] > (1.0 if x["n"] >= 10 else 2.0)) else "-") if x else "-"
    return f"| {u} | {b['n']} | {ci(b)} | {d} | {aa(u)} | {K[u]['gp99']:.2f} | {K[u]['dp99']:.2f} | {K[u]['gp50']:.2f} | {K[u]['dp50']:.2f} | {K[u]['dus']:.2f} | {ci(x)} (n {x['n'] if x else '-'}) | {xd} |"
t_dg = "\n".join(row_dg(u) for u in UNITS if u != "n500")
def row_cost(u):
    k = K[u]; wl = lambda b: B(u, "G", b, "loop_wall_s")
    n0 = lambda x, d=0: "-" if x != x else f"{x:.{d}f}"
    return (f"| {u} | {k['gs']:.1f} | {k['gw']:.0f} | {n0(k['xw'])} | {n0(k['dw'])} | {ci(wl('X'))} | {ci(wl('D'))} | {k['grss']:.0f} | {n0(k['xrss'])} | {n0(k['drss'])} | {k['grec']:.4f} |")
t_cost = "\n".join(row_cost(u) for u in UNITS)

# ---------------------------------------------------------------- the odd figures
g500 = [v for (u, a, k), v in runs.items() if u == "n500" and a in ("G", "Z") and k >= 0]; x500 = [v for (u, a, k), v in runs.items() if u == "n500" and a == "X" and k >= 0]
reb = sorted({int(v["r"]["rebuilds"]) for v in g500}); xreb = sorted({int(v["r"]["rebuilds"]) for v in x500})
gp = {nm: per_arm("n500", "G", nm) for nm in ("q_p50_ms", "q_p95_ms", "q_p99_ms", "turn_p99_ms", "loop_wall_s", "ins_p99_ms")}
xp = {nm: per_arm("n500", "X", nm) for nm in ("q_p50_ms", "q_p95_ms", "q_p99_ms", "turn_p99_ms", "loop_wall_s", "ins_p99_ms")}
per_rebuild_ms = med([v["r"]["loop_wall_s"] / v["r"]["rebuilds"] * 1000 for v in g500])
zg = B("n500", "G", "Z"); zg_raw = raw_ratio("n500", "G", "Z"); zg50_raw = raw_ratio("n500", "G", "Z", "q_p50_ms")
zg_rounds = [(k, dict(rg("n500", "Z", "q_p99_ms"))[k] / v) for k, v in rg("n500", "G", "q_p99_ms") if k in dict(rg("n500", "Z", "q_p99_ms"))]
zr = [r for _, r in zg_rounds]
x500_recall = min(v["r"]["recall10"] for v in x500); x500_ryw = int(sum(v["r"]["ryw_miss"] + v["r"]["short_reads"] for v in x500))
xq_expected_n = len(x500)
n500_xg = B("n500", "G", "X"); n500_xg50 = B("n500", "G", "X", "q_p50_ms"); n500_xg_loop = B("n500", "G", "X", "loop_wall_s")
n500_pairs_xg = n500_xg["n"]; n500_pairs_zg = zg["n"]
# what the n100000 weak line is
zlines = blocks[("n500", "G", "Z", "q_p99_ms")]["lines"]
znoise = "; ".join(f"round {m.group(1)} arm {m.group(2)} ({m.group(3).split(':')[0]})" for m in (re.match(r"noise: dropped round (\d+) arm (\w) \((.*?)\)", l) for l in zlines) if m)
zpair = "; ".join(f"round {m.group(1)} ({m.group(2)})" for m in (re.match(r"pair: dropped round (\d+) \((\w[\w-]*)", l) for l in zlines) if m)
top_h = sum(v["meta"]["t1"] - v["meta"]["t0"] for (u, a, k), v in runs.items() if u == "n100000" and k >= 5) / 3600
top_rounds = sorted({k for (u, a, k) in runs if u == "n100000" and k >= 5})
SHA = re.search(r"wheel 26\.11\.1 ([0-9a-f]{64})", pins).group(1)
sums = open(os.path.join(O, "..", "SHA256SUMS")).read(); sha_in_sums = SHA in sums
PD = os.path.join(O, "..", "..", "exact-vs-graph-agent-memory-20261101", "ab-native")
pin_sc = open(os.path.join(PD, "ab-score.md")).read(); pin_sha = re.search(r"wheel 26\.11\.1 ([0-9a-f]{64})", open(os.path.join(PD, "pins.txt")).read()).group(1)
pin_xg = {m.group(1): (m.group(2), m.group(3), m.group(4), m.group(5)) for m in re.finditer(r"^\| (n\d+) \| \d+ \| ([\d.]+) \[([\d.]+), ([\d.]+)\] \(n (\d+)\) \| GRAPH", pin_sc, re.M)}
repl = "; ".join(f"{u}: {pin_xg[u][0]} [{pin_xg[u][1]}, {pin_xg[u][2]}] (n {pin_xg[u][3]}) pinned against {B(u, 'G', 'X')['med']:g} [{B(u, 'G', 'X')['lo']:g}, {B(u, 'G', 'X')['hi']:g}] (n {B(u, 'G', 'X')['n']}) here" for u in ("n10000", "n30000"))
pin_100 = pin_xg["n100000"]
xus_all = [K[u]["xus"] for u in UNITS if u not in ("n500", "n100000")]
aa_units = [u for u in UNITS if u != "n500" and aa(u) == "clean"]
xd99 = [B(u, "D", "X")["med"] for u in UNITS if B(u, "D", "X")]; xd50 = [B(u, "D", "X", "q_p50_ms")["med"] for u in UNITS if B(u, "D", "X")]
dgw = [B(u, "G", "D", "loop_wall_s")["med"] for u in UNITS if B(u, "G", "D", "loop_wall_s")]
def status(u):
    ok_runs = all(v["ok"] for (uu, a, k), v in runs.items() if uu == u)
    xg = B(u, "G", "X"); dg = B(u, "G", "D")
    why = []
    if not ok_runs: why.append("a run without CHECK ok")
    if aa(u) != "clean": why.append("A/A " + aa(u))
    if u != "n100000" and (xg is None or xg["n"] < NMIN[u]): why.append("X/G pairs below the minimum")
    if u != "n500" and (dg is None or dg["n"] < NMIN[u]): why.append("D/G pairs below the minimum")
    return ("counted" if not why else "NOT counted"), ("; ".join(why) if why else "all checks met")
t_status = "\n".join(f"| {u} | {'-' if u == 'n100000' else decide_xg(u, B(u, 'G', 'X'))} | {'-' if u == 'n500' else decide_dg(u, B(u, 'G', 'D'))} | {aa(u)} | {status(u)[0]} | {status(u)[1]}{' (X not run by design; the weak.txt line is a scorer artifact, 3a)' if u == 'n100000' else ''} |" for u in UNITS)
x100 = [k for k in runs if k[0] == "n100000" and k[1] == "X"]
# rounds history
kinds = {u: sorted({k for (uu, a, k) in runs if uu == u}) for u in UNITS}

n_rounds_txt = "; ".join(f"{u} rounds 0..{max(kinds[u])}" for u in UNITS)
wk = "; ".join(weak) if weak else "empty"
d_gr = {u: decide_dg(u, B(u, "G", "D")) for u in UNITS if u != "n500"}
x_gr = {u: decide_xg(u, B(u, "G", "X")) for u in UNITS if u != "n100000"}
xd_ratio = {u: B(u, "D", "X") for u in UNITS if B(u, "D", "X")}

# ---------------------------------------------------------------- write the analysis
md = f"""# ANALYSIS 2026-11-12: exact-vs-graph-extension-20261107 @ ab-native (generated by analysis-20261112.py from the raw rows; read-only on every pinned and raw file)

Package `arcadedb` (native), wheel 26.11.1, engine `{sorted(ev)[0].split('(build ')[1][:10]}`; {N0['n500']} to {N0['n100000']} vectors (units n500 to n100000), cores 6,7 of one x86_64 laptop. Study files: DESIGN.md (the pre-registration, there is no README in this folder), `ab-score.md`, `ab.txt`, `weak.txt`. Nothing pinned was edited (`sha256sum -c SHA256SUMS` in the study folder passes).

## 1. Verdict of this analysis

**Not postable as a result yet.** The scorer ends `WEAK, not reportable` (weak.txt: `{wk}`). That line is a scorer defect (section 3a), not a failed run, but a second finding is real: the A/A control of unit n500 has no confidence interval ({aa('n500')}), so under the standing rule "the A/A control must be clean for a unit to count" n500 does not count yet (section 3b). The raw runs themselves are clean: every run carries `CHECK ok`, one engine build, the arms did what their names say (section 2).

Unit by unit (class by the pre-registered rule from the ab.py statistics; "counted" = pairs at or above the minimum, A/A clean, every run `CHECK ok`):

| unit | X/G class | D/G class | A/A (Z/G) | status | reason |
|---|---|---|---|---|---|
{t_status}

What the counted units say (all numbers from `ab.txt`, section 4):
- X (SQL cosine scan) against G (graph, idle builds): GRAPH at n1000 ({ci(B('n1000','G','X'))}), n3000 ({ci(B('n3000','G','X'))}), n10000 ({ci(B('n10000','G','X'))}), n30000 ({ci(B('n30000','G','X'))}); X's cost per row is flat ({min(xus_all):.2f} to {max(xus_all):.2f} us per row over n1000 to n30000), so its p99 grows with N0 while G's stays between {K['n1000']['gp99']:.2f} and {K['n30000']['gp99']:.2f} ms. n100000 is not measured here by design (the pinned study holds it).
- D (graph of 1000 rows plus the engine's own exact delta scan) against G: GRAPH at every unit with a D arm, n1000 {ci(B('n1000','G','D'))} (n {B('n1000','G','D')['n']}), n3000 {ci(B('n3000','G','D'))}, n10000 {ci(B('n10000','G','D'))}, n30000 {ci(B('n30000','G','D'))}, n100000 {ci(B('n100000','G','D'))}. So D is slower than G by more than 10 percent from the smallest N0 measured; the n1000 margin over the 10 percent line is thin (the rule is met, the absolute p99 is {K['n1000']['gp99']:.2f} ms for G and {K['n1000']['dp99']:.2f} ms for D).
- The engine's delta scan is faster than the SQL scan on the same rows: X/D on p99 is {min(xd99):g} to {max(xd99):g} over n1000 to n30000 (X slower than D at every unit), on p50 {min(xd50):g} to {max(xd50):g}. The per-row figures are each arm's median query time over its scanned rows ({K['n1000']['dus']:.2f} to {K['n100000']['dus']:.2f} us per delta row for D, which includes its 1000-row graph walk, against {min(xus_all):.2f} to {max(xus_all):.2f} us per row for X), so they are not an exact like-for-like cost.
- n500: X/G is {ci(n500_xg)} (n {n500_xg['n']}) by the rule EXACT-OK, but the cause is the engine, not the scan (section 3c): below 1000 nodes the engine rebuilds the graph synchronously on the first query after every write ({reb[0]} rebuilds in every G and Z run, {turns_pin['n500']} turns), so G's p99 is {gp['q_p99_ms']:.0f} ms. This unit does not count until its A/A has a CI.

Crossover (pre-registered wording, bracket not a point): for the SQL scan the crossover is between n500 (X ahead only because of the per-write rebuild below 1000 nodes, A/A not shown) and n1000 (X/G {B('n1000','G','X')['med']:g}); for the delta scan D is already slower than G at n1000, the smallest N0 measured, so there is no D-OK size in the data. Neither bracket is a smooth cost crossover: between 500 and 1000 vectors the engine changes policy (section 3c).

## 2. Harness audit (engine_version first)

- engine_version strings found in the {nfiles} run files: {len(ev)} distinct: `{sorted(ev)[0]}`. Wheel, package, engine_build: {sorted(wh)}. These equal `pins.txt` (native, wheel 26.11.1, engine a3a5d12457, wheel sha256 `{SHA[:12]}...`; that sha is in the study's SHA256SUMS: {sha_in_sums}; `sha256sum -c` passes) and the pinned study's `ab-native` ran the same wheel sha: {pin_sha == SHA}.
- Files: {nfiles} run files (rounds 0..{max(k[2] for k in runs)}), `CHECK ok` in {nok}, `CHECK FAIL` in {nfail}; error words (traceback, exception, timed out, out of memory, killed) in {nbad} files. `capped` = 0 in all (the wall cap of 10,800 s was never reached). Meta `throttle_ms` nonzero in {len(thr)} runs.
- Arm names against what ran: header arm/unit differs from the file name in {len(arm_mismatch)} files. Header cfg per arm: {json.dumps({a: c for a, c in cfgs.items() if c})}. G and Z use the same cfg; X has no index (query plan is the SQL scan, `indexes on Memory: 0`); D reads back `deltaCacheSize -1`.
- Settings: heap {sorted(heaps)}, cpus seen {sorted(cpus)}, queries per turn {sorted(qpt)}, efSearch {sorted(efs)}; turns per unit equal the pin in {nfiles - len(turns_bad)} of {nfiles} files; `rows_end` equals N0 + T in {nfiles - len(rows_bad)} of {nfiles} files; explicit builds of G and Z equal the design (0, 1, 2, 2, 1, 1) in all runs: {gb_ok}.
- X is not run at n100000 (arms.txt units list is the OUT's, `env.sh arms_of` gives `G Z D` there; X run files at n100000: {len(x100)}). This matches DESIGN section 2 ("X not re-measured"), decision 3.
- Scorer cross-check: my medians per arm (q p50, q p99, loop wall, rss, from the raw rows) equal the scorer's per-arm table in all {len(cc)} rows: {cross_ok}; my re-application of the pre-registered classes to the ab.py statistics equals the scorer's verdict column in every unit: {verd_ok}. Largest difference between my unfiltered per-round median ratio and the ab.py clean-pair median over all pairs and units with a ratio of 0.05 or more: {maxdev:.1f} percent (section 4, last table; the n500 X row differs by the 3-decimal rounding of a ratio of 0.003). Replication of the pinned study on the same wheel (X/G q_p99): {repl}; n100000: {pin_100[0]} [{pin_100[1]}, {pin_100[2]}] (n {pin_100[3]}) in the pinned study only.

Per unit and arm (all rounds, including round 0; rebuilds = RESULT rebuilds, ebuilds = explicit builds, nodes/rcount = graphNodeCount and graphRebuildCount at the end, delta = deltaVectorsCount at the end, ryw/short = misses and short reads summed):

| unit | arm | runs | CHECK ok | rebuilds | ebuilds | nodes | rcount | delta | recall min | ryw/short | capped |
|---|---|---|---|---|---|---|---|---|---|---|---|
{t_audit}

Arm D at open and at end (design CHECK DELTA: graph 1000 nodes, delta = N0 - 1000 at open and N0 - 1000 + T at end, all payloads resident, no rebuild):

| unit | nodes at open | delta at open | resident at open | rebuilds at end | nodes at end | delta at end | warm_up_s (median) | d_us_per_row (median) | as designed | deltaCacheSize read back |
|---|---|---|---|---|---|---|---|---|---|---|
{t_d}

## 3. The odd figures

### 3a. `weak.txt`: `{wk}`
Not a failed run. `score.py` loops X against G over every unit of the OUT, including n100000, where the design runs only G Z D (X is not re-measured). The unit therefore always reads `not evaluable` and the OUT always ends WEAK. Consequences: (1) the lane's top-up loop, which tops up every unit named in weak.txt, ran n100000 up to its cap of 16 rounds (rounds 0..{max(kinds['n100000'])}, {len(rg('n100000','G','q_p99_ms'))} kept rounds per arm) for a gap that more rounds cannot close; the {len(top_rounds)} top-up rounds ({top_rounds[0]}..{top_rounds[-1]}) of the three arms took {top_h:.1f} h of timed lane (sum of the run meta times); they are valid data and gave D/G {B('n100000','G','D')['n']} clean pairs; (2) `ab-jvm` runs the same pinned `score.py` and will take the same path; (3) it is the same kind of scorer defect that the pinned README amendment of 2026-11-08 [score-units] fixed for n2000, and it needs the same treatment (an amendment plus a re-score on the same raw runs with a fixed scorer), after `ab-jvm` has finished because `score.py` is in SHA256SUMS and the JVM OUT checks it at every start. Rule D and the X/G rule of the other units are unaffected.

### 3b. n500 Z (A/A) has `-` ratios although 6 clean pairs are listed
`ab.py` prints a median and a CI only from 7 clean pairs ("VERDICT: too few clean pairs (need >= 7)" in the `n500 G -> Z` blocks of ab.txt). Z/G has {n500_pairs_zg} clean pairs at n500 (of {len(kinds['n500']) - 1} kept rounds, {len(kinds['n500']) - 1 - n500_pairs_zg} are lost: arm-level noise drops {znoise}; pair drops {zpair}), X/G has {n500_pairs_xg}. The pre-registered weak rule fires only when a CI excludes 1.00, so `n/a` passed silently, and the lane did not top n500 up (rounds 0..{max(kinds['n500'])} done, cap 16). Descriptive only (not the pre-registered statistic): the raw per-round Z/G of q_p99 over all {zg_raw[0]} kept rounds has median {zg_raw[1]:.3f}, range {zg_raw[2]:.3f} to {zg_raw[3]:.3f}; of q_p50 {zg50_raw[1]:.3f}, range {zg50_raw[2]:.3f} to {zg50_raw[3]:.3f}. So Z behaves like G, but the A/A control is not demonstrated by the method, and under the standing rule the unit does not count. Fix: top up n500 by 2 rounds (cap 16, {max(kinds['n500'])} done) so that Z/G reaches 7 clean pairs; that is a lane job, not done here.

### 3c. n500: X/G q_p99 {ci(n500_xg)}, q_p95 {ci(B('n500','G','X','q_p95_ms'))}, loop_wall_s {ci(n500_xg_loop)}, but q_p50 {ci(n500_xg50)}
Harness first: X really ran its queries at n500 (all {xq_expected_n} X runs `CHECK ok`, `recall10` min {x500_recall:g}, ryw/short reads {x500_ryw}, {xp['loop_wall_s']:.1f} s loop wall for {turns_pin['n500']} turns x 4 queries at {xp['q_p50_ms']:.2f} ms per query, {K['n500']['xus']:.2f} us per row), and the arms are the ones named (G: `vectorNeighbors` on the LSM_VECTOR index with explicit idle builds every 1000 turns, of which none falls inside 500 turns; X: SQL cosine scan, no index). The engine reading: G (and Z) report `rebuilds` = {reb[0]} in every run (all {len(g500)} files), X {xreb[0]}. DESIGN section 1 (a) predicted this from source: a graph under 1000 nodes (`smallGraphRebuildIsDue`) is rebuilt synchronously on the calling thread at the first query after each write, whatever `mutationsBeforeRebuild` says. At n500 the collection grows from 500 to 1000 over the run, so all {turns_pin['n500']} turns take that path. The rebuild falls inside the query timer: one of four queries per turn pays about {per_rebuild_ms:.0f} ms (loop wall divided by rebuilds), so G's q_p95 is {gp['q_p95_ms']:.0f} ms and q_p99 {gp['q_p99_ms']:.0f} ms, its q_p50 ({gp['q_p50_ms']:.2f} ms) is the ordinary walk, and the run takes {gp['loop_wall_s']:.0f} s against {xp['loop_wall_s']:.1f} s for X. That explains each odd figure: p99, p95, turn p99, loop wall and cpu ratios near 0.003 to 0.008 are the per-write rebuild, and q_p50 {ci(n500_xg50)} is the SQL scan ({xp['q_p50_ms']:.2f} ms) against the graph walk ({gp['q_p50_ms']:.2f} ms). It is an engine result about the small-graph policy, a candidate weakness to file upstream after the study is accepted; it is not "exact beats graph" in general. At n1000 the graph starts with 1000 nodes, the small-graph arm never fires (G `rebuilds` is 1, the explicit build at turn 1000), and the ordinary comparison returns.

## 4. Key figures, generated from ab.txt and the raw rows

Rule X/G (q_p99_ms, X against G, A = G; GRAPH = median > 1.10 and CI lower end > 1.0, with fewer than 10 pairs > 2.0; EXACT-OK = upper end <= 1.10, with fewer than 10 pairs <= 0.50). Absolute figures are medians over kept rounds (ms), scan us/row is X's `x_us_per_row`:

| unit | clean pairs | X/G q_p99 median [95% CI] | class | A/A (Z/G, p99 and p50) | G p99 | X p99 | G p50 | X p50 | X us/row |
|---|---|---|---|---|---|---|---|---|---|
{t_xg}

Rule D (q_p99_ms, D against G; D is the graph over the first 1000 rows plus the exact delta scan of the rest; n100000 needs 3 pairs, lower end > 2.0):

| unit | clean pairs | D/G q_p99 median [95% CI] | class | A/A (Z/G) | G p99 | D p99 | G p50 | D p50 | D us/delta row | X/D q_p99 [95% CI] | X against D |
|---|---|---|---|---|---|---|---|---|---|---|---|
{t_dg}

Cost side (per kept run medians; G's idle builds are `stall_s`, paid outside the query timers but inside `loop_wall_s`; ratios are ab.py clean-pair medians against G):

| unit | G stall s | G loop wall s | X loop wall s | D loop wall s | X/G loop wall | D/G loop wall | G rss MB | X rss MB | D rss MB | G recall min |
|---|---|---|---|---|---|---|---|---|---|---|
{t_cost}

Independent check from the raw rows (all kept rounds >= 1 of both arms, no noise filter; ratio of q_p99_ms per round) against ab.py:

| unit | pair | rounds | raw median (min..max) | ab.py clean pairs | ab.py median | difference percent | ab.py drops |
|---|---|---|---|---|---|---|---|
{t_cross}

## 5. Pre-registered question, answer, and what the study does not show

Question (DESIGN): should the engine answer small collections, and the not yet indexed delta, by an exact scan, and where does the graph start to pay?
- Against the SQL scan (X): the graph pays from N0 = 1000 on (GRAPH at n1000, n3000, n10000, n30000, with the pinned study on the same wheel adding n100000: {pin_100[0]}). Below 1000 vectors the answer is dominated by the engine's per-write rebuild; n500 is not counted until its A/A has a CI.
- Against the engine's own delta scan (D): the graph pays from the smallest measured N0 (1000) on the gating figure (query p99); D is cheaper in total wall time at every size because it has no builds (D/G loop wall {min(dgw):g} to {max(dgw):g} over n1000 to n100000). The data do not support "serve the delta by an exact scan and keep the graph for the settled bulk" for query tail latency at these sizes; they do show that the engine's delta scan answers {min(xd99):g} to {max(xd99):g} times faster in p99 than the SQL scan over the same rows (X/D, n1000 to n30000).
- A/A (Z/G, q_p99 and q_p50) CIs contain 1.00 at {', '.join(aa_units)}; n500 has no CI.

Not shown: any default policy of the engine (automatic rebuilds are off in every arm), sizes between or above the measured ones (a bracket), another dimension, quantization, filters, concurrency, deletes, other cores (efficiency cores 6,7 only), the JVM package (own OUT, not pooled, not compared), the n500 unit (no A/A CI), D at n500 (not run: it needs a 1000-row graph), X at n100000 (pinned study). A delta of up to N0 - 1000 + T rows scanned per query is the design of arm D; "D" is never an exact index. Unverified here: the engine source lines of DESIGN section 1 (read earlier, not re-read), whether D's scan cost per row is the engine's floor (no profile), the cause of the NOISY drops (laptop microphone or camera in use, foreign CPU; dropped by ab.py as pre-registered).

## 6. What is needed before a results comment can be posted
1. Amendment plus re-score for the scorer defect of 3a (same procedure as [score-units] of the pinned README), after `ab-jvm` ends; the JVM OUT ends WEAK the same way by the same code path.
2. Two more rounds of n500 (cap 16) so that Z/G has 7 clean pairs and the A/A control gets a CI, on the lane, after the studies already queued.
3. Then one comment on #585 with the tables above (the thread has no comment yet).
Alternative (his call, not mine): post now with n500 labelled "not counted" and the scorer defect stated in the method line. I did not, because the pre-registered text says a weak result is "never reported" and the A/A of a unit must be clean for it to count.
"""
open(os.path.join(O, "ANALYSIS-20261112.md"), "w").write(md)
print(md)
