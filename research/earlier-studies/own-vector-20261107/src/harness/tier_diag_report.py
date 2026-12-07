#!/usr/bin/env python3
"""tier_diag_report.py (2026-11-07, fix3): reads the recall rows of results/recall.jsonl and prints markdown. Every figure comes from the rows, none is typed.

  tier_diag_report.py --dataset D [--n 100000] [--out FILE]              the verdicts of the rules T6 to T8 (README, "Tier diagnosis rules") from the rows tagged own-vector-20261107-fix3
  tier_diag_report.py --dataset D --existing                             the tier rows against the graph tier rows already in the file (any tag, latest row per key): equal ef, equal recall,
                                                                         and the two readings of rule T1 (README amendment)

Equal recall: the p50 of a curve at a recall is read by linear interpolation between the two neighbouring sweep points (none outside the measured recall range). A row whose
tier_segments differs from the segment count its arm intended is marked VOID and left out of the verdicts. All figures are n=1 (one process per arm) until repeated (DECISIONS #240).
"""
import argparse
import json
import os
import sys

RESULTS = os.environ.get("OWNVEC_RESULTS", "~/build-scratch/own-vector-20261107/results")
TAG = "own-vector-20261107-fix3"
TD = "tailLimit=1000000000,tailAgeMs=0,maxSegments=1000000,mergeRatePerSec=0"  # keep equal to the TD line of the tier-diag group of suite.sh
MERGED = "mergeAll=true,mergeRatePerSec=0"
SEGMENT_TARGETS = (1, 2, 4, 8, 16, 50)
TAIL = 2000
EF_RULE = (50, 100)
TARGETS = (0.98, 0.99, 0.995)
T6_RATIO, T6_DRECALL = 1.3, 0.01


def load(path, dataset, n, tag):
    best = {}
    with open(path, encoding="utf-8") as f:
        for line in f:
            line = line.strip()
            if not line.startswith("{"):
                continue
            try:
                r = json.loads(line)
            except ValueError:
                continue
            if r.get("cmd") != "recall" or r.get("dataset") != dataset or r.get("n") != n:
                continue
            if tag and r.get("harness") != tag:
                continue
            if r.get("recall10") is None or r.get("p50_us") is None:
                continue
            key = (r["index"], r["ctor"], int(float(r["sweep_val"]))) if r.get("sweep_val", "") != "" else None
            if key is None:
                continue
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


def regress(xs, ys):
    n = len(xs)
    mx, my = sum(xs) / n, sum(ys) / n
    sxx = sum((x - mx) ** 2 for x in xs)
    sxy = sum((x - mx) * (y - my) for x, y in zip(xs, ys))
    syy = sum((y - my) ** 2 for y in ys)
    if n < 3 or sxx == 0:
        return None
    b = sxy / sxx
    return my - b * mx, b, (sxy * sxy / (sxx * syy) if syy else 1.0)


def existing_report(rows, dataset):
    # the tier group sweeps ef by REBUILDING per value, so its rows carry ctor "ef=<value>" (the graph rows sweep efSearch on one build, ctor empty)
    g, t = arm(rows, "graph", ""), {k[2]: r for k, r in rows.items() if k[0] == "tier" and k[1] == f"ef={k[2]}"}
    gp = curve(g)
    out = [f"### {dataset}: the tier against the graph tier (rows already in the file; the latest row per key; graph = fp32, ctor empty)", ""]
    out += ["| ef | tier recall | graph recall | tier minus graph | literal T1 (abs <= 0.01) | intended T1 (tier >= graph - 0.01) | tier p50 us | graph p50 us | p50 ratio at equal ef |", "|---|---|---|---|---|---|---|---|---|"]
    for ef in sorted(t):
        if ef not in g:
            continue
        d = t[ef]["recall10"] - g[ef]["recall10"]
        out.append(f"| {ef} | {t[ef]['recall10']:.4f} | {g[ef]['recall10']:.4f} | {d:+.4f} | {'pass' if abs(d) <= 0.01 else 'FAIL'} | {'pass' if d >= -0.01 else 'FAIL'} | {t[ef]['p50_us']:.1f} | {g[ef]['p50_us']:.1f} | {t[ef]['p50_us'] / g[ef]['p50_us']:.2f} |")
    out += ["", "Equal recall (graph p50 interpolated at the tier's recall):", "", "| tier ef | recall | tier p50 us | graph p50 us at that recall | ratio |", "|---|---|---|---|---|"]
    for ef in sorted(t):
        gv = at_recall(gp, t[ef]["recall10"])
        out.append(f"| {ef} | {t[ef]['recall10']:.4f} | {t[ef]['p50_us']:.1f} | {f(gv)} | {f(ratio(t[ef]['p50_us'], gv), 2)} |")
    tp = curve(t)
    out += ["", "Both curves at fixed recall targets (each curve interpolated; n/a when the target is outside its measured range):", "", "| recall | tier p50 us | graph p50 us | ratio |", "|---|---|---|---|"]
    for r in TARGETS:
        a, b = at_recall(tp, r), at_recall(gp, r)
        out.append(f"| {r} | {f(a)} | {f(b)} | {f(ratio(a, b), 2)} |")
    return out


def diag_report(rows, dataset, n):
    g = arm(rows, "graph", "")
    gp = curve(g)
    out = [f"## Tier diagnosis, {dataset} n={n} (rows tagged {TAG}; n=1 per arm)", ""]
    arms = [("natural (default config, one build)", "tier", "", None, None), ("natural then mergeNow (T6)", "tier", MERGED, 1, 0)]
    for s in SEGMENT_TARGETS:
        arms.append((f"T7 S={s}", "tier", f"{TD},sealEvery={n // s}", s, 0))
    arms.append((f"T8 S=1 plus tail {TAIL}", "tier", f"{TD},sealEvery={n - TAIL},noFinalSeal=true", 1, TAIL))
    out += ["| arm | ef | recall10 | p50 us | p99 us | segments | segment sizes | tail | p50 ratio to graph at equal ef | graph p50 us at equal recall | ratio at equal recall | valid |", "|---|---|---|---|---|---|---|---|---|---|---|---|"]
    rowsof = {}
    for g_ef in sorted(g):
        r = g[g_ef]
        out.append(f"| graph tier | {g_ef} | {r['recall10']:.4f} | {r['p50_us']:.1f} | {r['p99_us']:.1f} | | | | 1.00 | | | |")
    gs = arm(rows, "graph", "sealed=true")
    for g_ef in sorted(gs):
        r = gs[g_ef]
        out.append(f"| graph tier, sealed form (control) | {g_ef} | {r['recall10']:.4f} | {r['p50_us']:.1f} | {r['p99_us']:.1f} | | | | {f(ratio(r['p50_us'], g[g_ef]['p50_us'] if g_ef in g else None), 2)} | | | |")
    for label, index, ctor, want_s, want_tail in arms:
        a = arm(rows, index, ctor)
        rowsof[label] = a
        for ef in sorted(a):
            r = a[ef]
            segs, tail = r.get("tier_segments"), r.get("tier_tailSize")
            ok = (want_s is None or segs == want_s) and (want_tail is None or tail == want_tail) and r.get("tier_failures", 0) == 0
            gv = at_recall(gp, r["recall10"])
            out.append(f"| {label} | {ef} | {r['recall10']:.4f} | {r['p50_us']:.1f} | {r['p99_us']:.1f} | {segs} | {r.get('tier_segmentSizes')} | {tail} | {f(ratio(r['p50_us'], g[ef]['p50_us'] if ef in g else None), 2)} | {f(gv)} | {f(ratio(r['p50_us'], gv), 2)} | {'yes' if ok else 'VOID'} |")
            r["_valid"] = ok
    out += ["", "### T6: the tier after a forced merge into one segment, against the graph tier", ""]
    m = rowsof["natural then mergeNow (T6)"]
    holds = []
    for ef in EF_RULE:
        if ef not in m or ef not in g or not m[ef]["_valid"]:
            out.append(f"- ef {ef}: no valid row (merged: {ef in m}, graph: {ef in g})")
            holds.append(False)
            continue
        q, d = m[ef]["p50_us"] / g[ef]["p50_us"], m[ef]["recall10"] - g[ef]["recall10"]
        ok = q <= T6_RATIO and abs(d) <= T6_DRECALL
        holds.append(ok)
        out.append(f"- ef {ef}: p50 ratio {q:.2f} (limit {T6_RATIO}), recall difference {d:+.4f} (limit {T6_DRECALL}): {'holds' if ok else 'FAILS'}")
        if ef in gs:
            out.append(f"  - control, against the sealed form of the graph: p50 ratio {m[ef]['p50_us'] / gs[ef]['p50_us']:.2f}, recall difference {m[ef]['recall10'] - gs[ef]['recall10']:+.4f}")
    out.append(f"- T6 overall: {'HOLDS at both ef' if all(holds) else 'does not hold (or incomplete)'}")
    out += ["", "### T7: p50 against the segment count (S = segments reported by the row)", ""]
    for ef in EF_RULE:
        pts = []
        for s in SEGMENT_TARGETS:
            a = rowsof[f"T7 S={s}"]
            if ef in a and a[ef]["_valid"]:
                pts.append((s, a[ef]["p50_us"], a[ef]["recall10"]))
        if not pts:
            out.append(f"- ef {ef}: no valid row")
            continue
        out.append(f"- ef {ef}: " + "; ".join(f"S={s}: p50 {p:.1f} us, recall {r:.4f}" for s, p, r in pts))
        fit = regress([float(s) for s, _, _ in pts], [p for _, p, _ in pts])
        if fit:
            out.append(f"  - least squares p50 = {fit[0]:.1f} + {fit[1]:.2f} x S us, R^2 {fit[2]:.3f}")
        base = pts[0][1] if pts[0][0] == 1 else None
        if base:
            within = [s for s, p, _ in pts if p <= T6_RATIO * base]
            out.append(f"  - largest S with p50 <= {T6_RATIO} x p50(S=1) = {T6_RATIO * base:.1f} us: {max(within)}")
        if ef in g:
            out.append(f"  - graph tier p50 at equal ef: {g[ef]['p50_us']:.1f} us")
    out += ["", f"### T8: the cost of the exact tail (S=1, tail 0 against tail {TAIL})", ""]
    a0, a2 = rowsof["T7 S=1"], rowsof[f"T8 S=1 plus tail {TAIL}"]
    for ef in EF_RULE:
        if ef in a0 and ef in a2 and a0[ef]["_valid"] and a2[ef]["_valid"]:
            d = a2[ef]["p50_us"] - a0[ef]["p50_us"]
            out.append(f"- ef {ef}: p50 {a0[ef]['p50_us']:.1f} us with tail 0, {a2[ef]['p50_us']:.1f} us with tail {TAIL}: difference {d:+.1f} us ({d / TAIL * 1000:.1f} ns per tail vector)")
        else:
            out.append(f"- ef {ef}: no valid pair")
    nat = rowsof["natural (default config, one build)"]
    ef0 = sorted(nat)[0] if nat else None
    out += ["", "### The natural layout (H1: how many segments the default 100k build leaves)", ""]
    if ef0 is not None:
        r = nat[ef0]
        out.append(f"- segments {r.get('tier_segments')}, sizes {r.get('tier_segmentSizes')}, seals {r.get('tier_seals')}, merges {r.get('tier_merges')}, sealed vectors {r.get('tier_sealedVectors')}, merged vectors {r.get('tier_mergedVectors')}, backpressure waits {r.get('tier_backpressureWaits')}, seal ms {r.get('tier_sealMillis')}, merge ms {r.get('tier_mergeMillis')}")
    else:
        out.append("- no natural row")
    return out


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--dataset", required=True)
    ap.add_argument("--n", type=int, default=100000)
    ap.add_argument("--existing", action="store_true")
    ap.add_argument("--results", default=os.path.join(RESULTS, "recall.jsonl"))
    ap.add_argument("--out")
    a = ap.parse_args()
    rows = load(a.results, a.dataset, a.n, None if a.existing else TAG)
    if not rows:
        print(f"tier_diag_report: no recall rows for {a.dataset} n={a.n}" + ("" if a.existing else f" with harness {TAG}") + f" in {a.results}", file=sys.stderr)
        return 1
    text = "\n".join(existing_report(rows, a.dataset) if a.existing else diag_report(rows, a.dataset, a.n)) + "\n"
    if a.out:
        with open(a.out, "w", encoding="utf-8") as fh:
            fh.write(text)
    sys.stdout.write(text)
    return 0


if __name__ == "__main__":
    sys.exit(main())
