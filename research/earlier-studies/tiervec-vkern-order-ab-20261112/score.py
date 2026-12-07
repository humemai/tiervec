#!/usr/bin/env python3
"""score.py OUTDIR: turns OUTDIR/ab/<fam>.<wl>.<arm>.<k>.{txt,meta} into per-figure rounds jsonl, runs tools/ab.py --noise on each, and writes
OUTDIR/ab-score.md (tables + verdict by the README rule), OUTDIR/ab.txt (every ab.py output), OUTDIR/weak.txt, OUTDIR/fig/*.jsonl.
Study tiervec-vkern-order-ab-20261112 (README.md). Arms: A = tiervec 70d5dee6c3, B = the head of PR 105, Z = A again (the A/A control).
ab.py input: A as "A", the compared arm (B, or Z for the control) as "B": ratio compared/A, < 1 = the compared arm is faster (lower is better for every figure).
Exit code: 0 = reportable, 3 = WEAK (top up the rounds), 4 = INVALID (rerun as another OUT; nothing is reported), 1 = crash.
Standard library only (run it as python3 -I score.py OUTDIR; SCORE_NOISE=none: no noise log, synthetic tests)."""
import json, math, os, re, statistics, subprocess, sys

H = os.path.dirname(os.path.abspath(__file__))
AB = os.path.join(H, "../../tools/ab.py")
NOISE = os.environ.get("SCORE_NOISE") or os.path.expanduser("~/build-scratch/laptop_noise.jsonl")
FAMS = os.environ.get("FAMS", "j25 j21").split()
WLS = os.environ.get("WLS", "micro bench").split()
NEED = int(os.environ.get("SCORE_NEED", "10"))          # clean pairs per figure (the rule: at least 10 per arm for an effect under 1.3x)
BAND = {"micro": (0.98, 1.02), "bench": (0.97, 1.03)}   # equivalence band of the gating figures (README, point 3)
WIDTH = {"micro": 0.04, "bench": 0.08}                  # a gating interval wider than this at the cap is WEAK
RECALL_BAND = (0.995, 1.005)                            # control: recall@10 of B against A
MICRO_ORDER = ["dot768", "l2768", "dotq8768", "dot128", "l2128", "dotq8128"]

O = os.path.abspath(sys.argv[1])
D = os.path.join(O, "ab")
ident = {}
for line in open(os.path.join(O, "ident.env")):
    k, _, v = line.strip().partition("=")
    ident[k] = v


def figs_of(wl, text):
    f = {}
    if wl == "micro":
        for m in re.finditer(r"^MICRO kernel=(\w+) n=(\d+) ns_med=([\d.]+)", text, re.M):
            f[m.group(1) + m.group(2)] = float(m.group(3))
    else:
        m = re.search(r"^\s*BENCH n=20000 dim=\d+ threads=1 build=([\d.]+)s", text, re.M)
        if m:
            f["build_s"] = float(m.group(1))
        for m in re.finditer(r"^\s*BENCH n=20000 ef=(\d+)\s+recall@10=([\d.]+) p50=(\d+) us p99=(\d+) us", text, re.M):
            ef = m.group(1)
            f["recall_ef" + ef], f["p50_ef" + ef], f["p99_ef" + ef] = float(m.group(2)), float(m.group(3)), float(m.group(4))
        for m in re.finditer(r"^\s*BENCH sealed n=20000 ef=(\d+)\s+recall@10=([\d.]+) p50=(\d+) us p99=(\d+) us", text, re.M):
            ef = m.group(1)
            f["srecall_ef" + ef], f["sp50_ef" + ef], f["sp99_ef" + ef] = float(m.group(2)), float(m.group(3)), float(m.group(4))
    return f


def role(wl, key):
    if wl == "micro":
        return "gating" if key.endswith("768") else "info"
    if key == "p50_ef100":
        return "gating"
    return "control" if "recall" in key else "info"


def order(wl, keys):
    if wl == "micro":
        return [k for k in MICRO_ORDER if k in keys] + sorted(k for k in keys if k not in MICRO_ORDER)
    return sorted(keys, key=lambda k: (role(wl, k) != "gating", role(wl, k) != "control", k.startswith("s"), k.split("_")[0], int(re.sub(r"\D", "", k.split("_")[-1]) or 0)))


RUN = re.compile(r"^(\w+)\.(\w+)\.([ABZ])\.(\d+)\.txt$")
runs, vals = {}, {}
for fn in sorted(os.listdir(D)):
    m = RUN.match(fn)
    if not m:
        continue
    fam, wl, arm, k = m.group(1), m.group(2), m.group(3), int(m.group(4))
    text = open(os.path.join(D, fn), errors="replace").read()
    try:
        meta = json.load(open(os.path.join(D, fn[:-4] + ".meta")))
    except Exception:
        meta = None
    why = None
    if meta is None:
        why = "no meta"
    elif not re.search(r"^CHECK ok vkern-%s$" % wl, text, re.M):
        why = "no CHECK ok"
    else:
        im = re.search(r"^IDENT .* vkern_sha256=([0-9a-f]+)", text, re.M)
        if not im or im.group(1) != (ident["VKERN_SHA_B"] if arm == "B" else ident["VKERN_SHA_A"]):
            why = "identity"
    runs[(fam, wl, arm, k)] = dict(text=text, meta=meta, why=why)
    vals[(fam, wl, arm, k)] = figs_of(wl, text)


def mwu_p(x, y):
    """two-sided Mann-Whitney U, normal approximation with tie correction and continuity correction (information only)"""
    n1, n2 = len(x), len(y)
    if n1 < 2 or n2 < 2:
        return float("nan")
    allv = sorted([(v, 0) for v in x] + [(v, 1) for v in y])
    ranks, i = [0.0] * len(allv), 0
    ties = 0.0
    while i < len(allv):
        j = i
        while j + 1 < len(allv) and allv[j + 1][0] == allv[i][0]:
            j += 1
        for t in range(i, j + 1):
            ranks[t] = (i + j) / 2 + 1
        ties += (j - i + 1) ** 3 - (j - i + 1)
        i = j + 1
    r1 = sum(r for r, (_, g) in zip(ranks, allv) if g == 0)
    u1 = r1 - n1 * (n1 + 1) / 2
    n = n1 + n2
    sigma = math.sqrt(n1 * n2 / 12 * ((n + 1) - ties / (n * (n - 1))))
    if sigma == 0:
        return 1.0
    z = (abs(u1 - n1 * n2 / 2) - 0.5) / sigma
    return math.erfc(max(z, 0.0) / math.sqrt(2))


raw = []


def call_ab(rows, tag):
    os.makedirs(os.path.join(O, "fig"), exist_ok=True)
    p = os.path.join(O, "fig", tag + ".jsonl")
    with open(p, "w") as fh:
        for r in rows:
            fh.write(json.dumps(r) + "\n")
    cmd = [sys.executable, "-I", AB, p] + ([] if NOISE == "none" else ["--noise", NOISE])
    out = subprocess.run(cmd, capture_output=True, text=True).stdout
    raw.append("### " + tag + "\n" + out)
    n = re.search(r"clean pairs (\d+)", out)
    m = re.search(r"median ratio B vs A ([\d.]+)\s+95% CI \[([\d.]+), ([\d.]+)\]", out)
    dropped = {int(x) for x in re.findall(r"dropped round (\d+)", out)} | {int(x) for x in re.findall(r"pair: round (\d+) unpaired", out)}
    return dict(n=int(n.group(1)) if n else 0, med=float(m.group(1)) if m else None, lo=float(m.group(2)) if m else None, hi=float(m.group(3)) if m else None,
                coll="COLLISION:" in out, dropped=dropped)


def rows_of(fam, wl, key, comp, ks):
    out = []
    for k in ks:
        for arm, name in (("A", "A"), (comp, "B")):
            v = vals[(fam, wl, arm, k)].get(key)
            if v is None or v <= 0:
                continue
            row = {"round": k, "arm": name, "value": v}
            row.update({x: runs[(fam, wl, arm, k)]["meta"][x] for x in ("t0", "t1", "pkg_c", "throttle_ms", "ncores") if x in runs[(fam, wl, arm, k)]["meta"]})
            out.append(row)
    return out


def classify(wl, rl, f):
    """the README rule (point 3 and the claim rule): SLOWER / FASTER only when the interval excludes 1.00, the ranges of the clean runs do not overlap, and the A/A control is clean"""
    lo_b, hi_b = BAND[wl]
    if f["ba"]["n"] < NEED or f["ba"]["med"] is None:
        return "WEAK (fewer than %d clean pairs)" % NEED
    if f["za"]["n"] < NEED or f["za"]["med"] is None:
        return "WEAK (A/A has fewer than %d clean pairs)" % NEED
    if rl == "control":
        return "CONTROL ok" if RECALL_BAND[0] <= f["ba"]["med"] <= RECALL_BAND[1] else "CONTROL MOVED (median %.4f outside %.3f to %.3f)" % (f["ba"]["med"], *RECALL_BAND)
    if f["za"]["lo"] > 1.0 or f["za"]["hi"] < 1.0:
        return "A/A SEPARATED: no claim"
    lo, hi = f["ba"]["lo"], f["ba"]["hi"]
    inband = lo_b <= lo and hi <= hi_b
    if lo > 1.0 and not f["overlap"]:
        return "SLOWER by %.1f to %.1f percent%s" % ((lo - 1) * 100, (hi - 1) * 100, " (inside the +-%.0f%% band)" % ((hi_b - 1) * 100) if inband else "")
    if hi < 1.0 and not f["overlap"]:
        return "FASTER by %.1f to %.1f percent%s" % ((1 - hi) * 100, (1 - lo) * 100, " (inside the +-%.0f%% band)" % ((hi_b - 1) * 100) if inband else "")
    if inband:
        return "EQUIVALENT within +-%.0f percent" % ((hi_b - 1) * 100) + (" (interval excludes 1.00 but the ranges of the runs overlap: not claimed as a change)" if (lo > 1.0 or hi < 1.0) else "")
    return "NOT RESOLVED (interval [%.3f, %.3f] is not inside the band and no change is claimed)" % (lo, hi)


weak, invalid, notes, md = [], [], [], []
res = {}
for fam in FAMS:
    for wl in WLS:
        have = sorted({k for (f, w, a, k) in runs if f == fam and w == wl})
        ok = [k for k in have if all((fam, wl, a, k) in runs and runs[(fam, wl, a, k)]["why"] is None for a in "ABZ")]
        void = {k: [a + ": " + (runs[(fam, wl, a, k)]["why"] if (fam, wl, a, k) in runs else "missing") for a in "ABZ" if (fam, wl, a, k) not in runs or runs[(fam, wl, a, k)]["why"]] for k in have if k not in ok}
        if void:
            notes.append("%s %s: void round(s) %s (an arm without CHECK ok, identity or meta; kept on disk, not scored)" % (fam, wl, "; ".join("%d (%s)" % (k, ", ".join(v)) for k, v in sorted(void.items()))))
        ks = [k for k in ok if k >= 1]
        keys = set()
        for k in ks:
            for a in "ABZ":
                keys |= set(vals[(fam, wl, a, k)])
        if not ks:
            weak.append("%s %s: no valid round at all" % (fam, wl))
            continue
        for key in order(wl, keys):
            f = dict(role=role(wl, key))
            f["ba"], f["za"] = call_ab(rows_of(fam, wl, key, "B", ks), "%s.%s.%s.BA" % (fam, wl, key)), call_ab(rows_of(fam, wl, key, "Z", ks), "%s.%s.%s.ZA" % (fam, wl, key))
            clean = [k for k in ks if k not in f["ba"]["dropped"] and key in vals[(fam, wl, "A", k)] and key in vals[(fam, wl, "B", k)]]
            a = [vals[(fam, wl, "A", k)][key] for k in clean]
            b = [vals[(fam, wl, "B", k)][key] for k in clean]
            f["a"], f["b"], f["clean"] = a, b, clean
            f["overlap"] = bool(a and b and max(a) >= min(b) and max(b) >= min(a))
            f["mwu"] = mwu_p(a, b)
            f["cls"] = classify(wl, f["role"], f)
            res[(fam, wl, key)] = f
            if f["role"] == "gating":
                tag = "%s %s %s" % (fam, wl, key)
                if f["ba"]["coll"] or f["za"]["coll"]:
                    weak.append(tag + ": COLLISION (another timed job overlapped a round; rerun alone as another OUT)")
                if f["ba"]["n"] < NEED or f["za"]["n"] < NEED:
                    weak.append("%s: %d clean pairs on B/A, %d on Z/A (need %d)" % (tag, f["ba"]["n"], f["za"]["n"], NEED))
                elif f["ba"]["hi"] - f["ba"]["lo"] > WIDTH[wl]:
                    weak.append("%s: the B/A interval [%.3f, %.3f] is wider than %.2f" % (tag, f["ba"]["lo"], f["ba"]["hi"], WIDTH[wl]))
                if f["za"]["med"] is not None and not (BAND[wl][0] <= f["za"]["med"] <= BAND[wl][1]):
                    invalid.append("%s: the A/A control median %.3f is outside the band %.2f to %.2f" % (tag, f["za"]["med"], *BAND[wl]))

# identity and bit checks, from the BITS lines of the micro runs
bits = {}
for fam in FAMS:
    if "micro" not in WLS:
        continue
    cold_a, cold_b, chg = {}, {}, {"A": [0, 0], "B": [0, 0], "Z": [0, 0]}
    for (f, w, a, k), r in sorted(runs.items()):
        if f != fam or w != "micro":
            continue
        for m in re.finditer(r"^BITS kernel=(\w+) n=(\d+) first=(\w+) mid=(\w+) last=(\w+) same=(\w+)", r["text"], re.M):
            chg[a][1] += 1
            chg[a][0] += m.group(6) == "false"
            if r["why"] is None and a == "A":
                cold_a.setdefault((m.group(1), m.group(2)), m.group(3))
            if r["why"] is None and a == "B":
                cold_b.setdefault((m.group(1), m.group(2)), m.group(3))
    differ = sum(1 for c in cold_a if c in cold_b and cold_a[c] != cold_b[c])
    bits[fam] = (chg, differ, len(cold_a))
    if cold_a and differ < 2:
        invalid.append("%s: the data tells the two lane-sum orders apart in only %d of %d cells (first call of A against B): the equality checks of arm B would hold for any order" % (fam, differ, len(cold_a)))
    if chg["B"][0]:
        notes.append("%s: FINDING: arm B changed bits between the first call and later calls in %d of %d cell-runs (the fix does not give one result in every tier)" % (fam, chg["B"][0], chg["B"][1]))

verdict = "INVALID" if invalid else "WEAK" if weak else "REPORTABLE"
md.append("# ab.py score: tiervec fixed-order lane sum (PR 105), study tiervec-vkern-order-ab-20261112\n")
md.append("Ratio compared arm / A, < 1 = the compared arm is faster (every figure is lower-is-better; recall rows are controls). B = head of PR 105 (fixed-order sum), Z = A again (A/A control). One machine (the cores are in arms.txt), ABBA over blocks of rounds, round 0 dropped by ab.py, ab.py --noise.")
md.append("\n**STATUS: %s**\n" % verdict)
for fam in FAMS:
    for wl in WLS:
        rows = [(key, f) for (fm, w, key), f in res.items() if fm == fam and w == wl]
        if not rows:
            continue
        md.append("\n## %s %s\n" % (fam, wl))
        md.append("| figure | role | clean pairs | A median | B median | B-A | B/A median [95% CI] | ranges | Z/A median [95% CI] (pairs) | MWU p | verdict |")
        md.append("|---|---|---|---|---|---|---|---|---|---|---|")
        for key, f in rows:
            if not f["a"]:
                md.append("| %s | %s | 0 | | | | | | | | %s |" % (key, f["role"], f["cls"]))
                continue
            ma, mb = statistics.median(f["a"]), statistics.median(f["b"])
            ba, za = f["ba"], f["za"]
            md.append("| %s | %s | %d | %.4g | %.4g | %+.4g (%+.2f%%) | %.3f [%.3f, %.3f] | %s | %s | %.3g | %s |" % (
                key, f["role"], ba["n"], ma, mb, mb - ma, (mb / ma - 1) * 100, ba["med"] or float("nan"), ba["lo"] or float("nan"), ba["hi"] or float("nan"),
                "overlap" if f["overlap"] else "disjoint", ("%.3f [%.3f, %.3f] (%d)" % (za["med"], za["lo"], za["hi"], za["n"])) if za["med"] is not None else "n/a", f["mwu"], f["cls"]))
for fam, (chg, differ, ncold) in bits.items():
    md.append("\n## %s bits (micro BITS lines)\n" % fam)
    md.append("A: %d of %d cell-runs changed bits between the first call and later calls; Z: %d of %d; B: %d of %d. First call of A against B: %d of %d cells differ (the data tells the two orders apart)." % (
        chg["A"][0], chg["A"][1], chg["Z"][0], chg["Z"][1], chg["B"][0], chg["B"][1], differ, ncold))
md.append("\n## Validity\n")
md.extend(["- INVALID: " + x for x in invalid] + ["- WEAK: " + x for x in weak] + ["- note: " + x for x in notes])
if not (invalid or weak or notes):
    md.append("- every gating figure has at least %d clean pairs on B/A and Z/A, no collision, the A/A medians are inside their bands, every run passed its identity check" % NEED)
gate = [(fam, wl, key, f) for (fam, wl, key), f in res.items() if f["role"] == "gating"]
md.append("\n## Generated statement (gating figures; one machine, laptop pair %s; claims only as the README allows)\n" % "6,7")
for fam, wl, key, f in gate:
    if f["a"]:
        ma, mb = statistics.median(f["a"]), statistics.median(f["b"])
        md.append("- %s %s %s: %s; B/A %.3f [%.3f, %.3f], B-A %+.3g (%+.2f%%), %d clean pairs, ranges %s" % (
            fam, wl, key, f["cls"], f["ba"]["med"] or float("nan"), f["ba"]["lo"] or float("nan"), f["ba"]["hi"] or float("nan"), mb - ma, (mb / ma - 1) * 100, f["ba"]["n"], "overlap" if f["overlap"] else "disjoint"))
scored = [f for _, _, _, f in gate if f["ba"]["n"] >= NEED and f["ba"]["lo"] is not None]
if scored:
    harm = [f for f in scored if f["ba"]["lo"] > 1.03]
    md.append("- no-harm margin (DECISIONS #240 point 7, 3 percent): %s; every gating upper end at or below 1.03: %s; largest gating upper end %.3f" % (
        "NO gating lower end above 1.03" if not harm else "HARM: %d gating figure(s) with a lower end above 1.03" % len(harm), "yes" if all(f["ba"]["hi"] <= 1.03 for f in scored) else "no", max(f["ba"]["hi"] for f in scored)))
open(os.path.join(O, "ab-score.md"), "w").write("\n".join(md) + "\n")
open(os.path.join(O, "ab.txt"), "w").write("\n".join(raw) + "\n")
open(os.path.join(O, "weak.txt"), "w").write("\n".join(["INVALID: " + x for x in invalid] + ["WEAK: " + x for x in weak]) + ("\n" if invalid or weak else ""))
print("score.py: %s; %d figure(s), %d invalid, %d weak" % (verdict, len(res), len(invalid), len(weak)))
sys.exit(4 if invalid else 3 if weak else 0)
