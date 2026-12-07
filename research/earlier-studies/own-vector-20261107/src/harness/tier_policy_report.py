#!/usr/bin/env python3
"""tier_policy_report.py (2026-11-07, fix5): reads results/recall.jsonl and results/mixed.jsonl (rows tagged own-vector-20261107-fix5) and prints markdown. Every figure comes from the rows, none is typed.

  tier_policy_report.py --dataset D [--n 100000] [--out FILE]   the verdicts of the rules T9 to T12 (README, "Tier policy rules T9 to T12") and the reading written there in advance
  tier_policy_report.py --check suite.sh                        asserts that the arm strings of this script are the ones the tier-policy group of suite.sh passes (no Java, no rows)

Equal recall: the p50 of the graph curve at the tier's recall is read by linear interpolation between neighbouring sweep points (n/a outside the measured range, never extrapolated).
A recall row is VOID when its tier_segments is outside the count its arm intended, its tier_tailSize is not the intended tail, or tier_failures is not 0; a mixed row is VOID when
tier_failures is not 0, loop_adds is not turns x inserts_per_turn, or (caps 2 to 4) the loop did not start on exactly CAP segments. VOID rows are shown and left out of every verdict.
All figures are n=1 per arm (one process) until repeated (DECISIONS #240); the report says which cells would be rerun.
"""
import argparse
import json
import os
import sys

RESULTS = os.environ.get("OWNVEC_RESULTS", "~/build-scratch/own-vector-20261107/results")
TAG = "own-vector-20261107-fix5"
TD = "tailLimit=1000000000,tailAgeMs=0,maxSegments=1000000,mergeRatePerSec=0"  # keep equal to the TD line of the tier-policy group of suite.sh (--check asserts it)
CAPS = (1, 2, 3, 4, 8)
TAILS = (250, 500, 1000, 2000)
KERNELS = ("fp32", "sq8")
SPLIT_S = (4, 8)
EF_RULE = (50, 100)
T9_RATIO, T9_DRECALL = 1.3, 0.01
T10_QRATIO, T10_INS_US, WA_LINE = 2.0, 50.0, 3.0
MIXED_PHASES = ((500, 1), (300, 20))  # (turns, inserts per turn)


def cap_ctor(cap):
    return f"maxSegments={cap},mergeFan=2,mergeRatePerSec=0"


def s2_ctor(n):
    return f"{TD},sealEvery={n // 2}"


def tail_ctor(n, t, k):
    return f"{TD},sealEvery={(n - t) // 2},noFinalSeal=true,tailKernel={k}"


def split_ctor(n, s, split):
    return f"{TD},sealEvery={n // s}" + (",splitBeam=true" if split else "")


def load(path, cmd, dataset, n):
    best = {}
    if not os.path.exists(path):
        return best
    with open(path, encoding="utf-8") as fh:
        for line in fh:
            line = line.strip()
            if not line.startswith("{"):
                continue
            try:
                r = json.loads(line)
            except ValueError:
                continue
            if r.get("cmd") != cmd or r.get("dataset") != dataset or r.get("n") != n or r.get("harness") != TAG:
                continue
            if cmd == "recall":
                if r.get("recall10") is None or r.get("p50_us") is None or r.get("sweep_val", "") == "":
                    continue
                key = (r["index"], r["ctor"], int(float(r["sweep_val"])))
            else:
                key = (r["ctor"], r.get("turns"), r.get("inserts_per_turn", 1))
            if key not in best or r.get("ts", "") >= best[key].get("ts", ""):
                best[key] = r
    return best


def arm(rows, index, ctor):
    return {k[2]: r for k, r in rows.items() if k[0] == index and k[1] == ctor}


def curve(a):
    return sorted((r["recall10"], r["p50_us"]) for r in a.values())


def at_recall(pts, target):
    for (r0, p0), (r1, p1) in zip(pts, pts[1:]):
        if r0 <= target <= r1 and r1 > r0:
            return p0 + (p1 - p0) * (target - r0) / (r1 - r0)
    return None


def f(x, d=1):
    return "n/a" if x is None else f"{x:.{d}f}"


def ratio(a, b):
    return None if a is None or not b else a / b


def valid_recall(r, segs, tail):
    if r.get("tier_failures", 0) != 0:
        return False
    if segs is not None and not (r.get("tier_segments") is not None and segs[0] <= r["tier_segments"] <= segs[1]):
        return False
    return tail is None or r.get("tier_tailSize") == tail


def arm_list(n):
    out = [("default config (cap 8, fan 4)", "", (1, 8), 0)]
    out += [(f"cap {c}", cap_ctor(c), (c, c), 0) for c in CAPS]
    out.append(("S=2 forced, tail 0", s2_ctor(n), (2, 2), 0))
    for k in KERNELS:
        out += [(f"S=2 forced, tail {t}, {k}", tail_ctor(n, t, k), (2, 2), t) for t in TAILS]
    for s in SPLIT_S:
        out.append((f"S={s} full beam", split_ctor(n, s, False), (s, s), 0))
        out.append((f"S={s} split beam", split_ctor(n, s, True), (s, s), 0))
    return out


def point(a, g, gp, ef):
    """(valid row or None, recall difference to the graph at equal ef, p50 ratio at equal recall)"""
    r = a.get(ef)
    if r is None or not r["_valid"] or ef not in g:
        return None, None, None
    return r, r["recall10"] - g[ef]["recall10"], ratio(r["p50_us"], at_recall(gp, r["recall10"]))


def t9_line(label, a, g, gp):
    holds, parts = [], []
    for ef in EF_RULE:
        r, d, q = point(a, g, gp, ef)
        if r is None:
            parts.append(f"ef {ef}: no valid row")
            holds.append(None)
            continue
        if q is None:
            parts.append(f"ef {ef}: recall {r['recall10']:.4f} is outside the graph curve, ratio at equal recall n/a (recall difference at equal ef {d:+.4f})")
            holds.append(None)
            continue
        ok = d >= -T9_DRECALL and q <= T9_RATIO
        holds.append(ok)
        parts.append(f"ef {ef}: recall difference {d:+.4f} (not below -{T9_DRECALL}), p50 {r['p50_us']:.1f} us, ratio at equal recall {q:.2f} (limit {T9_RATIO}): {'holds' if ok else 'FAILS'}")
    status = None if any(h is None for h in holds) else all(holds)
    return label, parts, status


def trio(r, pre):
    return "/".join(f(r.get(f"{pre}_p99_{x}_us"), 0) for x in ("quiet", "seal", "merge"))


def report(rec, mix, dataset, n):
    g = arm(rec, "graph", "")
    gp = curve(g)
    arms = arm_list(n)
    out = [f"## Tier policy, {dataset} n={n} (rows tagged {TAG}; n=1 per arm)", ""]
    out += ["| arm | ef | recall10 | p50 us | p99 us | segments | segment sizes | tail | p50 ratio to graph at equal ef | graph p50 us at equal recall | ratio at equal recall | valid |", "|---|---|---|---|---|---|---|---|---|---|---|---|"]
    for ef in sorted(g):
        r = g[ef]
        out.append(f"| graph tier | {ef} | {r['recall10']:.4f} | {r['p50_us']:.1f} | {r['p99_us']:.1f} | | | | 1.00 | | | |")
    rowsof = {}
    for label, ctor, segs, tail in arms:
        a = arm(rec, "tier", ctor)
        rowsof[label] = a
        for ef in sorted(a):
            r = a[ef]
            r["_valid"] = valid_recall(r, segs, tail)
            gv = at_recall(gp, r["recall10"])
            out.append(f"| {label} | {ef} | {r['recall10']:.4f} | {r['p50_us']:.1f} | {r['p99_us']:.1f} | {r.get('tier_segments')} | {r.get('tier_segmentSizes')} | {r.get('tier_tailSize')} | "
                       f"{f(ratio(r['p50_us'], g[ef]['p50_us'] if ef in g else None), 2)} | {f(gv)} | {f(ratio(r['p50_us'], gv), 2)} | {'yes' if r['_valid'] else 'VOID'} |")
    missing = [lab for lab, _, _, _ in arms if not rowsof[lab]]
    if not g:
        out.append("")
        out.append("- NO graph rows: the equal-recall columns and T9 cannot be read")
    if missing:
        out += ["", "- arms with no row: " + "; ".join(missing)]

    out += ["", "### Build cost of each policy arm (from the first row of the arm; counters of the base build of n vectors)", "",
            "| arm | segments | seals | merges | merged vectors | merge write amp | total write amp | merge ms | longest merge ms | longest seal ms | back-pressure waits | build_s |", "|---|---|---|---|---|---|---|---|---|---|---|---|"]
    for label, _, _, _ in arms[: 1 + len(CAPS)]:
        a = rowsof[label]
        if a:
            r = a[sorted(a)[0]]
            out.append(f"| {label} | {r.get('tier_segments')} | {r.get('tier_seals')} | {r.get('tier_merges')} | {r.get('tier_mergedVectors')} | {f(r.get('tier_mergeWriteAmp'), 2)} | {f(r.get('tier_totalWriteAmp'), 2)} | "
                       f"{r.get('tier_mergeMillis')} | {r.get('tier_maxMergeMillis')} | {r.get('tier_maxSealMillis')} | {r.get('tier_backpressureWaits')} | {f(r.get('build_s'), 1)} |")

    out += ["", "### T9 and Q1: the cap on the segment count, p50 at equal recall against the graph tier (ef 50 and 100)", ""]
    status9, largest = {}, None
    for c in CAPS:
        label, parts, st = t9_line(f"cap {c}", rowsof[f"cap {c}"], g, gp)
        status9[c] = st
        out.append(f"- cap {c}: " + ("; ".join(parts)) + f" => {'HOLDS' if st else 'incomplete' if st is None else 'does not hold'}")
        if st:
            largest = c
    out.append(f"- Q1: largest cap that holds at both ef: {largest if largest is not None else 'none'}")
    out.append(f"- T9 (cap 2): {'HOLDS' if status9[2] else 'INCOMPLETE (a point is void, missing or outside the graph curve)' if status9[2] is None else 'FAILS'}")

    out += ["", "### T10: the mixed workload (fresh_hit_rate, q_p99 against the tier's own quiet p99 at ef 100 of the same cap, ins_p99; write amplification and back-pressure reported, no bar)", "",
            "| cap | tailLimit | turns x inserts | fresh | q p50 us | q p99 us | quiet p99 us (ef 100) | q p99 / quiet | ins p99 us | q p99 quiet/seal/merge us | ins p99 quiet/seal/merge us | loop seals | loop merges | merge write amp | total write amp | back-pressure waits | longest merge ms | valid |",
            "|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|"]
    status10 = {}
    wa_rows = {}
    for cap in (2, 4, 8):
        quiet = rowsof["default config (cap 8, fan 4)" if cap == 8 else f"cap {cap}"].get(100)
        qp99 = quiet["p99_us"] if quiet is not None and quiet["_valid"] else None
        verdicts = []
        for tl in (2000, 500):
            for turns, ipt in MIXED_PHASES:
                ctor = ",".join(x for x in ([] if cap == 8 else [f"maxSegments={cap},mergeFan=2"]) + ([] if tl == 2000 else [f"tailLimit={tl}"]))
                r = mix.get((ctor, turns, ipt))
                if r is None:
                    out.append(f"| {cap} | {tl} | {turns} x {ipt} | MISSING | | | | | | | | | | | | | | |")
                    verdicts.append(None)
                    continue
                ok = r.get("tier_failures", 0) == 0 and r.get("loop_adds") == turns * ipt and (cap == 8 or r.get("tier_start_segments") == cap)
                ratio_q = ratio(r["q_p99_us"], qp99)
                out.append(f"| {cap} | {tl} | {turns} x {ipt} | {r['fresh_hit_rate']:.3f} | {r['q_p50_us']:.1f} | {r['q_p99_us']:.1f} | {f(qp99)} | {f(ratio_q, 2)} | {r['ins_p99_us']:.1f} | {trio(r, 'q')} | {trio(r, 'ins')} | "
                           f"{r.get('loop_seals')} | {r.get('loop_merges')} | {f(r.get('loop_mergeWriteAmp'), 2)} | {f(r.get('loop_totalWriteAmp'), 2)} | {r.get('loop_backpressureWaits')} | {r.get('tier_maxMergeMillis')} | {'yes' if ok else 'VOID'} |")
                if not ok:
                    verdicts.append(None)
                    continue
                if ipt > 1:
                    wa_rows.setdefault(cap, []).append((tl, r.get("loop_mergeWriteAmp"), r.get("loop_totalWriteAmp")))
                verdicts.append(r["fresh_hit_rate"] == 1.0 and ratio_q is not None and ratio_q <= T10_QRATIO and r["ins_p99_us"] <= T10_INS_US)
        status10[cap] = None if any(v is None for v in verdicts) else all(verdicts)
    out.append("")
    for cap in (2, 4, 8):
        out.append(f"- T10 (cap {cap}): {'HOLDS in all 4 rows' if status10[cap] else 'INCOMPLETE (a row is void or missing, or the quiet p99 is missing)' if status10[cap] is None else 'FAILS in at least one row'}"
                   f" (bars: fresh 1.000, q p99 <= {T10_QRATIO} x quiet p99, ins p99 <= {T10_INS_US:.0f} us)")
    if wa_rows.get(2):
        out.append("- write amplification at cap 2, heavier phase (descriptive; the reading below uses about " + f"{WA_LINE:.0f}): " + "; ".join(f"tailLimit {tl}: merge {f(m, 2)}, total {f(t, 2)}" for tl, m, t in wa_rows[2]))

    out += ["", "### T11: the cost of the exact tail (S=2 forced, tail T against tail 0; descriptive)", "",
            "| kernel | tail | ef | p50 us | p50 us with tail 0 | difference us | ns per tail vector | recall | recall with tail 0 | valid |", "|---|---|---|---|---|---|---|---|---|---|"]
    base = rowsof["S=2 forced, tail 0"]
    per = {}
    for k in KERNELS:
        for t in TAILS:
            a = rowsof[f"S=2 forced, tail {t}, {k}"]
            for ef in EF_RULE:
                if ef in a and ef in base:
                    d = a[ef]["p50_us"] - base[ef]["p50_us"]
                    ok = a[ef]["_valid"] and base[ef]["_valid"]
                    out.append(f"| {k} | {t} | {ef} | {a[ef]['p50_us']:.1f} | {base[ef]['p50_us']:.1f} | {d:+.1f} | {d / t * 1000:.1f} | {a[ef]['recall10']:.4f} | {base[ef]['recall10']:.4f} | {'yes' if ok else 'VOID'} |")
                    if ok:
                        per.setdefault((ef, t), {})[k] = d / t * 1000
                else:
                    out.append(f"| {k} | {t} | {ef} | MISSING | | | | | | |")
    out.append("")
    for (ef, t), v in sorted(per.items()):
        if len(v) == 2:
            out.append(f"- ef {ef}, tail {t}: fp32 {v['fp32']:.1f} ns per vector, sq8 {v['sq8']:.1f} ns per vector (sq8 / fp32 {v['sq8'] / v['fp32']:.2f})" if v["fp32"] else f"- ef {ef}, tail {t}: fp32 difference is zero")
    out.append(f"- a tail size is picked only after T9 and T10 hold at cap 2 (T9: {'holds' if status9[2] else 'not yet'}, T10: {'holds' if status10[2] else 'not yet'}); nothing is picked here")

    out += ["", "### T12: the beam split by segment size against the full beam in every segment (report only, no bar)", "",
            "| S | beam | ef | recall10 | p50 us | graph p50 us at equal recall | ratio at equal recall | valid |", "|---|---|---|---|---|---|---|---|"]
    for s in SPLIT_S:
        for mode, label in (("full", f"S={s} full beam"), ("split", f"S={s} split beam")):
            a = rowsof[label]
            for ef in sorted(a):
                r = a[ef]
                gv = at_recall(gp, r["recall10"])
                out.append(f"| {s} | {mode} | {ef} | {r['recall10']:.4f} | {r['p50_us']:.1f} | {f(gv)} | {f(ratio(r['p50_us'], gv), 2)} | {'yes' if r['_valid'] else 'VOID'} |")
    out.append("")
    for s in SPLIT_S:
        full, split = rowsof[f"S={s} full beam"], rowsof[f"S={s} split beam"]
        for ef in EF_RULE:
            if ef in full and ef in split:
                out.append(f"- S={s}, ef {ef}: split / full p50 {split[ef]['p50_us'] / full[ef]['p50_us']:.2f}, recall {split[ef]['recall10']:.4f} against {full[ef]['recall10']:.4f} (difference {split[ef]['recall10'] - full[ef]['recall10']:+.4f})")

    out += ["", "### Reading (written in the README before any row)", ""]
    wa2 = [m for _, m, _ in wa_rows.get(2, []) if m is not None]
    ins_broken = False
    for tl in (2000, 500):
        for turns, ipt in MIXED_PHASES:
            r = mix.get(("maxSegments=2,mergeFan=2" + ("" if tl == 2000 else f",tailLimit={tl}"), turns, ipt))
            if r is not None and r["ins_p99_us"] > T10_INS_US:
                ins_broken = True
    if status9[2] and status10[2] and not (wa2 and max(wa2) > WA_LINE):
        out.append("- T9 and T10 hold at cap 2 on this dataset: the proposed default policy is cap 2 (maxSegments=2, mergeFan=2), and the tier is feasible at the latency of the plain graph, n=1 here; the other dataset must say the same before it is a proposal")
    elif (wa2 and max(wa2) > WA_LINE) or ins_broken or status10[2] is False:
        out.append(f"- cap 2 is not enough on this dataset (write amplification above about {WA_LINE:.0f}, or ins p99 / q p99 / freshness out of bar): the next option is cap 3 or 4 with splitBeam (T12 rows, T9 per cap above)")
    elif status9[2] is False:
        out.append(f"- T9 fails at cap 2 on this dataset: Q1 above names the cap that holds ({largest if largest is not None else 'none'}); the policy question stays open")
    else:
        out.append("- incomplete: T9 or T10 at cap 2 has a void or missing cell, no reading yet")
    out.append("- n=1 everywhere: before any claim of 1.3x or more, rerun 5+ times: the cap 1 to 4 recall arms at ef 50 and 100 (T9), the cap-2 mixed rows (T10) and, if a tail size is picked, its tail arm")
    return out


def check_suite(path):
    s = open(path, encoding="utf-8").read()
    need = [f'TD="{TD}"', "EFP=20:50:100:200", "efSearch=20:50:100:200:400:800", '"maxSegments=$CAP,mergeFan=2,mergeRatePerSec=0"', '"$TD,sealEvery=$((N / 2))"',
            '"$TD,sealEvery=$(((N - T) / 2)),noFinalSeal=true,tailKernel=$K"', '"$TD,sealEvery=$((N / S))"', '"$TD,sealEvery=$((N / S)),splitBeam=true"',
            'CT="maxSegments=$CAP,mergeFan=2"', 'CT="${CT:+$CT,}tailLimit=$TL"', "--turns 500", "--turns 300 --insertsPerTurn 20", f"OWNVEC_TAG={TAG}", "tier_policy_report.py"]
    miss = [x for x in need if x not in s]
    for x in miss:
        print("MISSING in " + path + ": " + x, file=sys.stderr)
    # the arm strings of this script, instantiated, must have the shape the suite builds
    assert cap_ctor(2) == "maxSegments=2,mergeFan=2,mergeRatePerSec=0" and s2_ctor(100000) == TD + ",sealEvery=50000" and tail_ctor(100000, 250, "sq8") == TD + ",sealEvery=49875,noFinalSeal=true,tailKernel=sq8"
    assert split_ctor(100000, 8, True) == TD + ",sealEvery=12500,splitBeam=true" and split_ctor(100000, 4, False) == TD + ",sealEvery=25000"
    print("check ok" if not miss else "check FAILED")
    return 1 if miss else 0


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--dataset")
    ap.add_argument("--n", type=int, default=100000)
    ap.add_argument("--results", default=RESULTS)
    ap.add_argument("--out")
    ap.add_argument("--check")
    a = ap.parse_args()
    if a.check:
        return check_suite(a.check)
    if not a.dataset:
        ap.error("--dataset is required")
    rec = load(os.path.join(a.results, "recall.jsonl"), "recall", a.dataset, a.n)
    mix = load(os.path.join(a.results, "mixed.jsonl"), "mixed", a.dataset, a.n)
    if not rec:
        print(f"tier_policy_report: no recall rows for {a.dataset} n={a.n} with harness {TAG} in {a.results}", file=sys.stderr)
        return 1
    text = "\n".join(report(rec, mix, a.dataset, a.n)) + "\n"
    if a.out:
        with open(a.out, "w", encoding="utf-8") as fh:
            fh.write(text)
    sys.stdout.write(text)
    return 0


if __name__ == "__main__":
    sys.exit(main())
