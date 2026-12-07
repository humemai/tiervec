#!/usr/bin/env python3
"""tier_layout_report.py (2026-11-07, fix7): reads results/recall.jsonl and results/mixed.jsonl (rows tagged own-vector-20261107-fix7), the trace files the mixed rows name, and prints markdown. Every figure comes from the rows.

  tier_layout_report.py --dataset D [--n 100000] [--out FILE]   the verdicts of the rules T17 to T20 (README, "Tier layout rules T17 to T20") and the reading written there in advance
  tier_layout_report.py --check suite.sh                        asserts that the arm strings of this script are the ones the tier-layout group of suite.sh passes (no Java, no rows)
  tier_layout_report.py --selftest                              the arithmetic on synthetic rows and traces (no Java, no results directory)

Equal recall: the p50 of the graph curve at the arm's recall is read by linear interpolation between neighbouring sweep points (n/a outside the measured range, never extrapolated).
VOID rule (T17): a recall row is dropped from every verdict (and shown) when its tier_segmentSizes is not the intended layout exactly (oldest first), its tier_tailSize is not the intended tail, or tier_failures is not 0.
A mixed row is VOID when tier_failures is not 0, loop_adds is not turns x 20, the loop did not start on exactly one segment of n rows with an empty tail, cfg_tailLimit, cfg_maxSegments or cfg_mergeTriggerRatio is not the arm's,
insert_rate is not the dataset's rate, the counters were not read after the settle, the settle timed out, the trace is missing, or (long phase) fewer than 3 merges rebuilt the biggest segment in the loop.
Query p99 during a merge: the loop queries whose [start, start + duration] overlaps (200 us tolerance) a merge interval of the task log (kind 2), p99 = sorted[ceil(0.99 x n) - 1], at least 100 such queries.
Quiet baseline = quiet_pre_p99_us of the same JVM (the method of T13). All figures are n=1 per arm until repeated (DECISIONS #240); the report lists the cells to rerun (T20).
"""
import argparse
import json
import math
import os
import sys
import tempfile

RESULTS = os.environ.get("OWNVEC_RESULTS", "~/build-scratch/own-vector-20261107/results")
TAG = "own-vector-20261107-fix7"
TD = "tailLimit=1000000000,tailAgeMs=0,maxSegments=1000000,mergeRatePerSec=0"  # keep equal to the TD line of the tier-layout group of suite.sh (--check asserts it)
LB = "mergeFan=2,mergeRatePerSec=0,mergeAll=true"                                # keep equal to the LB line of the group
MS = (250, 500, 2000, 10000, 50000)  # m grid of the layouts (n - m, m)
CLAIM_MS = (250, 500, 2000, 10000)   # m <= 10 percent of n: the claim of T17
TAIL_MS = (250, 500, 2000, 10000)    # big segment plus an exact tail of m rows
XS = ("0.02", "0.05", "0.10", "0.25")
TAILS = (500, 2000)
RATE = {"sift128": 400, "dbpedia768": 100}  # inserts per second, as in suite.sh
IPT, HEAVY_TURNS, LONG_TURNS = 20, 300, {"0.25": 5300}
LONG_DEFAULT = 3000
EF_RULE = (50, 100)
T17_RATIO, T17_DRECALL = 1.3, 0.01
T18_QRATIO, T18_INS_US, QMERGE_MIN = 2.0, 50.0, 100
KEEPUP_BUSY = 0.8
TOL_NS = 200_000
MIN_BIG_MERGES = 3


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
                if not r.get("arm"):
                    continue
                key = r["arm"]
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


def ints(txt):
    return [] if txt in (None, "") else [int(x) for x in str(txt).split(";") if x != ""]


def pct99(vals):
    if not vals:
        return None
    s = sorted(vals)
    return s[max(0, math.ceil(0.99 * len(s)) - 1)]


def lay_arms(n):
    """(label, ctor, kind, m, (intended segment sizes text, intended tail))"""
    out = []
    for m in MS:
        out.append((f"({n - m}, {m}) full beam", f"{TD},sealEvery={n - m}", "full", m, (f"{n - m};{m}", 0)))
        out.append((f"({n - m}, {m}) split beam", f"{TD},sealEvery={n - m},splitBeam=true", "split", m, (f"{n - m};{m}", 0)))
    for m in TAIL_MS:
        out.append((f"{n - m} + exact tail {m}", f"{TD},sealEvery={n - m},noFinalSeal=true", "tail", m, (str(n - m), m)))
    return out


def mix_arms():
    """(name, kind cap1|x, tail, X or None, phase h|L, turns, ctor)"""
    out = []
    for tl in TAILS:
        out.append((f"cap1-t{tl}-h", "cap1", tl, None, "h", HEAVY_TURNS, f"maxSegments=1,{LB},tailLimit={tl}"))
        for x in XS:
            out.append((f"x{x}-t{tl}-h", "x", tl, x, "h", HEAVY_TURNS, f"maxSegments=2,{LB},mergeTriggerRatio={x},tailLimit={tl}"))
    for tl in (2000, 500):
        for x in XS:
            out.append((f"x{x}-t{tl}-L", "x", tl, x, "L", LONG_TURNS.get(x, LONG_DEFAULT), f"maxSegments=2,{LB},mergeTriggerRatio={x},tailLimit={tl}"))
    return out


def valid_recall(r, want):
    sizes, tail = want
    return r.get("tier_failures", 0) == 0 and r.get("tier_segmentSizes") == sizes and r.get("tier_tailSize") == tail


def point(a, g, gp, ef):
    """(valid row or None, recall difference to the graph at equal ef, p50 ratio at equal recall)"""
    r = a.get(ef)
    if r is None or not r["_valid"] or ef not in g:
        return None, None, None
    return r, r["recall10"] - g[ef]["recall10"], ratio(r["p50_us"], at_recall(gp, r["recall10"]))


def t17_line(a, g, gp):
    """(parts, status) of one layout arm at ef 50 and 100: True holds, False fails, None incomplete"""
    holds, parts = [], []
    for ef in EF_RULE:
        r, d, q = point(a, g, gp, ef)
        if r is None:
            parts.append(f"ef {ef}: no valid row")
            holds.append(None)
        elif q is None:
            parts.append(f"ef {ef}: recall {r['recall10']:.4f} is outside the graph curve, ratio at equal recall n/a (recall difference at equal ef {d:+.4f})")
            holds.append(None)
        else:
            ok = d >= -T17_DRECALL and q <= T17_RATIO
            holds.append(ok)
            parts.append(f"ef {ef}: recall difference {d:+.4f} (not below -{T17_DRECALL}), p50 {r['p50_us']:.1f} us, ratio at equal recall {q:.2f} (limit {T17_RATIO}): {'holds' if ok else 'FAILS'}")
    status = False if any(h is False for h in holds) else None if any(h is None for h in holds) else True
    return parts, status


def read_trace(path):
    out = []
    try:
        with open(path, encoding="utf-8") as fh:
            for line in fh:
                if line.startswith("Q,loop,"):
                    p = line.rstrip("\n").split(",")
                    out.append((int(p[5]), int(p[6])))
    except (OSError, ValueError, IndexError):
        return None
    return out


def split_by_overlap(trace, intervals):
    """durations in us of the loop queries that overlap an interval (start, end) within TOL_NS, and of the rest"""
    hit, rest = [], []
    for t0, dur in trace:
        t1 = t0 + dur
        if any(t0 <= e + TOL_NS and t1 >= s - TOL_NS for s, e in intervals):
            hit.append(dur / 1000.0)
        else:
            rest.append(dur / 1000.0)
    return hit, rest


def mixed_metrics(r, n, rate, kind, tl, x, phase, turns):
    """the figures of one mixed row and the list of reasons it is VOID (empty = valid)"""
    why = []
    inserts = turns * IPT
    if r.get("tier_failures", 0) != 0:
        why.append("tier_failures")
    if r.get("loop_adds") != inserts:
        why.append("loop_adds")
    if r.get("tier_start_segmentSizes") != str(n) or r.get("tier_start_tailSize") != 0:
        why.append("start layout")
    if r.get("cfg_tailLimit") != tl:
        why.append("cfg_tailLimit")
    if kind == "cap1":
        if r.get("cfg_maxSegments") != 1 or r.get("cfg_mergeTriggerRatio") != 0:
            why.append("cfg cap 1")
    elif r.get("cfg_maxSegments") != 2 or r.get("cfg_mergeTriggerRatio") is None or abs(r["cfg_mergeTriggerRatio"] - float(x)) > 1e-12:
        why.append("cfg ratio")
    if r.get("insert_rate") != rate:
        why.append("insert_rate")
    if r.get("loop_stats_after_settle") != 1:
        why.append("stats not after settle")
    if r.get("settle_ms") is None or r.get("settle_ms_max") is None or r["settle_ms"] >= 0.999 * r["settle_ms_max"]:
        why.append("settle timed out")
    trace = read_trace(r.get("trace_path", ""))
    if not trace:
        why.append("trace missing")
        trace = []
    if phase == "L" and (r.get("loop_bigMerges") or 0) < MIN_BIG_MERGES:
        why.append(f"fewer than {MIN_BIG_MERGES} big merges")
    kinds, starts, ends, rows = ints(r.get("tier_taskKinds")), ints(r.get("tier_taskStartNs")), ints(r.get("tier_taskEndNs")), ints(r.get("tier_taskRows"))
    if not (len(kinds) == len(starts) == len(ends) == len(rows)):
        why.append("task log")
        kinds = starts = ends = rows = []
    merges = [(s, e) for k, s, e in zip(kinds, starts, ends) if k == 2]
    big = [(s, e) for k, s, e, w in zip(kinds, starts, ends, rows) if k == 2 and w >= n // 2]
    anyt = list(zip(starts, ends))
    in_merge, _ = split_by_overlap(trace, merges)
    in_big, _ = split_by_overlap(trace, big)
    _, idle = split_by_overlap(trace, anyt)
    loop_t0 = r.get("loop_t0_ns", 0)
    loop_merge_s = [(e - s) / 1e9 for k, s, e in zip(kinds, starts, ends) if k == 2 and s >= loop_t0]
    quiet99 = r.get("quiet_pre_p99_us")
    qm = pct99(in_merge) if len(in_merge) >= QMERGE_MIN else None
    loop_s = r.get("loop_s")
    busy = None
    if loop_s is not None and r.get("settle_ms") is not None:
        busy = ((r.get("loop_sealMillis") or 0) + (r.get("loop_mergeMillis") or 0)) / 1000.0 / (loop_s + r["settle_ms"] / 1000.0)
    merged = r.get("loop_mergedVectors")
    return {
        "why": why, "inserts": inserts, "loop_s": loop_s, "eff_rate": ratio(inserts, loop_s), "fresh": r.get("fresh_hit_rate"), "q_p50": r.get("q_p50_us"), "q_p99": r.get("q_p99_us"),
        "quiet_p50": r.get("quiet_pre_p50_us"), "quiet_p99": quiet99, "p50_ratio": ratio(r.get("q_p50_us"), r.get("quiet_pre_p50_us")), "qmerge": qm, "qmerge_n": len(in_merge),
        "qmerge_ratio": ratio(qm, quiet99), "qbig": pct99(in_big) if len(in_big) >= QMERGE_MIN else None, "qbig_n": len(in_big), "qidle": pct99(idle), "qidle_n": len(idle),
        "ins_p99": r.get("ins_p99_us"), "seals": r.get("loop_seals"), "merges": r.get("loop_merges"), "big_merges": r.get("loop_bigMerges"), "merge_wa": r.get("loop_mergeWriteAmp"),
        "total_wa": r.get("loop_totalWriteAmp"), "per1000": None if merged is None else merged / inserts * 1000.0,
        "mean_merge_s": ratio((r.get("loop_mergeMillis") or 0) / 1000.0, r.get("loop_merges")) if r.get("loop_merges") else None,
        "longest_merge_s": max(loop_merge_s) if loop_merge_s else None, "bp": r.get("loop_backpressureWaits"), "settle_s": None if r.get("settle_ms") is None else r["settle_ms"] / 1000.0,
        "busy": busy, "start": r.get("tier_start_segmentSizes"), "end": r.get("tier_segmentSizes"),
    }


def t18_bars(m):
    """(fresh ok, ins ok, query-in-merge ok or None, keeps up or None)"""
    fresh = m["fresh"] == 1.0
    ins = m["ins_p99"] is not None and m["ins_p99"] <= T18_INS_US
    q = None if m["qmerge_ratio"] is None else m["qmerge_ratio"] <= T18_QRATIO
    keep = None if m["busy"] is None or m["bp"] is None else (m["busy"] <= KEEPUP_BUSY and m["bp"] == 0)
    return fresh, ins, q, keep


def status_of(vals):
    return False if any(v is False for v in vals) else None if any(v is None for v in vals) else True


def word(st, yes="HOLDS", no="FAILS"):
    return yes if st else "INCOMPLETE" if st is None else no


def grid_for(x, n):
    """the smallest grid m of the layouts at or above X x n: the layout state the ratio policy can reach before it merges"""
    for m in MS:
        if m >= float(x) * n:
            return m
    return MS[-1]


def report(rec, mix, dataset, n):
    rate = RATE[dataset]
    g = arm(rec, "graph", "")
    gp = curve(g)
    out = [f"## Tier layout, {dataset} n={n} (rows tagged {TAG}; n=1 per arm; insert rate {rate} per second in the mixed arms)", ""]
    out += ["### Q-A: one big sealed segment plus a small one, p50 at equal recall against the graph tier", "",
            "| arm | ef | recall10 | recall difference at equal ef | p50 us | p99 us | segments | segment sizes | tail | p50 ratio at equal ef | graph p50 us at equal recall | ratio at equal recall | valid |", "|---|---|---|---|---|---|---|---|---|---|---|---|---|"]
    for ef in sorted(g):
        r = g[ef]
        out.append(f"| graph tier | {ef} | {r['recall10']:.4f} | | {r['p50_us']:.1f} | {r['p99_us']:.1f} | | | | 1.00 | | | |")
    rowsof = {}
    for label, ctor, kind, m, want in lay_arms(n):
        a = arm(rec, "tier", ctor)
        rowsof[(kind, m)] = a
        for ef in sorted(a):
            r = a[ef]
            r["_valid"] = valid_recall(r, want)
            gv = at_recall(gp, r["recall10"])
            d = r["recall10"] - g[ef]["recall10"] if ef in g else None
            out.append(f"| {label} | {ef} | {r['recall10']:.4f} | {f(d, 4)} | {r['p50_us']:.1f} | {r['p99_us']:.1f} | {r.get('tier_segments')} | {r.get('tier_segmentSizes')} | {r.get('tier_tailSize')} | "
                       f"{f(ratio(r['p50_us'], g[ef]['p50_us'] if ef in g else None), 2)} | {f(gv)} | {f(ratio(r['p50_us'], gv), 2)} | {'yes' if r['_valid'] else 'VOID'} |")
    if not g:
        out += ["", "- NO graph rows: the equal-recall columns and T17 cannot be read"]
    missing = [lab for lab, ctor, _, _, _ in lay_arms(n) if not arm(rec, "tier", ctor)]
    if missing:
        out += ["", "- arms with no row: " + "; ".join(missing)]

    out += ["", "### T17: split beam on (n - m, m), m up to 10 percent of n (the full beam on the same layout next to it, same arithmetic, no bar)", ""]
    st17 = {}
    for m in MS:
        for beam in ("split", "full"):
            parts, st = t17_line(rowsof.get((beam, m), {}), g, gp)
            st17[(beam, m)] = st
            claim = "claim" if m in CLAIM_MS else "outside the claim (m above 10 percent)"
            out.append(f"- m={m}, {beam} beam ({claim}): " + "; ".join(parts) + f" => {word(st, 'holds', 'does not hold')}")
    claim_st = status_of([st17[("split", m)] for m in CLAIM_MS])
    best = None
    for m in CLAIM_MS:
        if st17[("split", m)]:
            best = m
        else:
            break
    out.append(f"- largest m of the claim grid that holds for the split beam with every smaller m also holding: {best if best is not None else 'none'}")
    out.append(f"- T17 (split beam, m in {', '.join(str(m) for m in CLAIM_MS)}): {word(claim_st)}")

    out += ["", "### The recall the split beam costs (same layout, same ef; descriptive)", "", "| m | ef | recall full | recall split | difference | p50 full us | p50 split us | split / full p50 |", "|---|---|---|---|---|---|---|---|"]
    for m in MS:
        full, split = rowsof.get(("full", m), {}), rowsof.get(("split", m), {})
        for ef in sorted(set(full) & set(split)):
            out.append(f"| {m} | {ef} | {full[ef]['recall10']:.4f} | {split[ef]['recall10']:.4f} | {split[ef]['recall10'] - full[ef]['recall10']:+.4f} | {full[ef]['p50_us']:.1f} | {split[ef]['p50_us']:.1f} | {split[ef]['p50_us'] / full[ef]['p50_us']:.2f} |")

    out += ["", "### The fallback of T19: one big segment plus an exact fp32 tail of m rows instead of a small graph segment (descriptive; cost per tail vector from the p50 against the graph at equal ef)", "",
            "| m | ef | recall10 | p50 us | graph p50 us at equal ef | extra us | ns per tail vector | ratio at equal recall | valid |", "|---|---|---|---|---|---|---|---|---|"]
    for m in TAIL_MS:
        a = rowsof.get(("tail", m), {})
        for ef in sorted(a):
            r = a[ef]
            gv = at_recall(gp, r["recall10"])
            ex = r["p50_us"] - g[ef]["p50_us"] if ef in g else None
            out.append(f"| {m} | {ef} | {r['recall10']:.4f} | {r['p50_us']:.1f} | {f(g[ef]['p50_us'] if ef in g else None)} | {f(ex)} | {f(None if ex is None else ex / m * 1000.0)} | {f(ratio(r['p50_us'], gv), 2)} | {'yes' if r['_valid'] else 'VOID'} |")

    out += ["", f"### Q-B and Q-C: the size-ratio trigger against cap 1 under a paced insert stream ({rate} inserts per second, 20 inserts then 4 queries per turn)", "",
            "| arm | tail | phase | turns | loop s | inserts per s | fresh | q p50 us | quiet p50 us | q p50 / quiet | q p99 us | quiet p99 us | q p99 in a merge us (n) | in merge / quiet | ins p99 us | seals | merges | merges into big | rebuilt per insert | total rewritten per insert | rebuilt per 1000 inserts | mean merge s | longest merge s | back-pressure waits | settle s | worker busy share | start sizes | end sizes | valid |",
            "|" + "---|" * 29]
    metrics = {}
    for name, kind, tl, x, phase, turns, ctor in mix_arms():
        r = mix.get(name)
        if r is None:
            out.append(f"| {name} | {tl} | {phase} | {turns} | MISSING |" + " |" * 24)
            continue
        m = mixed_metrics(r, n, rate, kind, tl, x, phase, turns)
        metrics[name] = m
        out.append(f"| {name} | {tl} | {'heavy' if phase == 'h' else 'long'} | {turns} | {f(m['loop_s'])} | {f(m['eff_rate'], 0)} | {f(m['fresh'], 3)} | {f(m['q_p50'])} | {f(m['quiet_p50'])} | {f(m['p50_ratio'], 2)} | {f(m['q_p99'])} | {f(m['quiet_p99'])} | "
                   f"{f(m['qmerge'])} ({m['qmerge_n']}) | {f(m['qmerge_ratio'], 2)} | {f(m['ins_p99'])} | {m['seals']} | {m['merges']} | {m['big_merges']} | {f(m['merge_wa'], 2)} | {f(m['total_wa'], 2)} | {f(m['per1000'], 0)} | "
                   f"{f(m['mean_merge_s'])} | {f(m['longest_merge_s'])} | {m['bp']} | {f(m['settle_s'])} | {f(m['busy'], 2)} | {m['start']} | {m['end']} | {'yes' if not m['why'] else 'VOID: ' + ', '.join(m['why'])} |")
    out.append("")
    out.append("- q p50 / quiet is the p50 of the loop over the in-JVM quiet p50 at the same ef: an upper bound of the ratio at equal recall (extra segments raise recall at equal ef, T9 rows); the equal-recall reading of the layouts the policy passes through is the Q-A table")

    out += ["", "### T18: maintenance of the size-ratio trigger, long phase, both tails (bars: fresh 1.000, ins p99 <= 50 us, query p99 in a merge <= 2.0 x quiet p99; the claim is X = 0.10; the other X use the same arithmetic)", ""]
    st18, keep = {}, {}
    for x in XS:
        rows18 = []
        for tl in (2000, 500):
            name = f"x{x}-t{tl}-L"
            m = metrics.get(name)
            if m is None or m["why"]:
                rows18.append((name, None, "missing" if m is None else "VOID: " + ", ".join(m["why"])))
                continue
            fr, ins, q, kp = t18_bars(m)
            rows18.append((name, status_of([fr, ins, q]), f"fresh {f(m['fresh'], 3)} {'ok' if fr else 'FAILS'}, ins p99 {f(m['ins_p99'])} us {'ok' if ins else 'FAILS'}, in-merge p99 / quiet p99 {f(m['qmerge_ratio'], 2)} ({m['qmerge_n']} queries) "
                           f"{'incomplete' if q is None else 'ok' if q else 'FAILS'}; keeps up (busy {f(m['busy'], 2)} <= {KEEPUP_BUSY}, back-pressure waits {m['bp']}): {'unknown' if kp is None else 'yes' if kp else 'NO'}"))
            keep.setdefault(x, []).append(kp)
        st18[x] = status_of([s for _, s, _ in rows18])
        for name, st, text in rows18:
            out.append(f"- {name}: {text}" + ("" if st is None and text.startswith(("VOID", "missing")) else f" => {word(st, 'bars hold', 'a bar fails')}"))
        keep[x] = status_of(keep.get(x, [None, None])) if len(keep.get(x, [])) == 2 else None
        out.append(f"- T18 at X = {x}{' (the claim)' if x == '0.10' else ''}: {word(st18[x], 'HOLDS in both tails', 'FAILS in at least one row')}; the worker keeps up at {rate} inserts per second in both tails: {word(keep[x], 'yes', 'NO')}")

    out += ["", "### Write amplification against cap 1 (descriptive; rebuilt vectors per 1000 inserts are the merges on top of the sealed rows; the bar the proposed default must meet is in the README, T18)", "",
            "| arm | tail | phase | rebuilt per 1000 inserts | cap 1 (same tail, heavy phase) per 1000 | extra rebuilt per 1000 inserts against cap 1 | share of cap 1 | merges into big | valid |", "|---|---|---|---|---|---|---|---|---|"]
    for name, kind, tl, x, phase, turns, ctor in mix_arms():
        m = metrics.get(name)
        c1 = metrics.get(f"cap1-t{tl}-h")
        if m is None:
            continue
        c1v = c1["per1000"] if c1 is not None and not c1["why"] else None
        ex = None if m["per1000"] is None or c1v is None else m["per1000"] - c1v
        out.append(f"| {name} | {tl} | {'heavy' if phase == 'h' else 'long'} | {f(m['per1000'], 0)} | {f(c1v, 0)} | {f(ex, 0)} | {f(ratio(m['per1000'], c1v), 3)} | {m['big_merges']} | {'yes' if not m['why'] else 'VOID'} |")

    out += ["", "### T19: the reading, computed from the rows above (written in the README before any row)", ""]
    cands = []
    for x in ("0.02", "0.05", "0.10"):
        mg = grid_for(x, n)
        s17 = st17.get(("split", mg))
        for tl in (2000, 500):
            m = metrics.get(f"x{x}-t{tl}-L")
            if m is None or m["why"]:
                out.append(f"- X = {x}, tail {tl}: no valid long row => not a candidate")
                continue
            fr, ins, q, kp = t18_bars(m)
            bars = status_of([fr, ins, q])
            ok = s17 is True and bars is True and kp is True
            out.append(f"- X = {x}, tail {tl}: T17 at the grid layout m = {mg} (split beam): {word(s17, 'holds', 'does not hold')}; T18 bars of the row: {word(bars, 'hold', 'fail')}; keeps up: {word(kp, 'yes', 'no')} => {'candidate' if ok else 'not a candidate'}")
            if ok:
                cands.append((x, tl))
    if cands:
        out.append(f"- T17 and T18 hold and the worker keeps up at {', '.join('X = ' + x + ' with tail ' + str(tl) for x, tl in cands)}: the proposed default is a size-ratio merge at the largest such X ({cands[-1][0]}, tail {cands[-1][1]}) with a split beam over the unbalanced layout; the tier latency problem is solved by policy on this dataset, n=1, and the other dataset must say the same before it is a proposal")
    elif claim_st is False or any(st17.get(('split', grid_for(x, n))) is False for x in ('0.02', '0.05', '0.10')):
        out.append("- T17 fails where the policy would reach (the small segment still costs too much): the next option is a bigger exact tail instead of a small graph segment, bounded by T11 (the cost per tail vector, measured again in the tail table above)")
    else:
        out.append("- incomplete or T18 fails: no policy is proposed from this dataset; the cap 1 baseline and the table above say what the layout that always holds costs")

    out += ["", "### T20: cells to repeat in 5 or more fresh JVMs before any figure of 1.3x or more is quoted outside the notes", ""]
    cells = []
    for (beam, m), a in sorted(rowsof.items()):
        if m in CLAIM_MS or beam == "tail":
            for ef in EF_RULE:
                r = a.get(ef)
                q = ratio(r["p50_us"], at_recall(gp, r["recall10"])) if r is not None and r["_valid"] else None
                if q is not None and q >= T17_RATIO:
                    cells.append(f"Q-A {beam} m={m} ef {ef}: ratio at equal recall {q:.2f}")
    for x in XS:
        for tl in (2000, 500):
            m = metrics.get(f"x{x}-t{tl}-L")
            if m is not None and not m["why"] and m["qmerge_ratio"] is not None and m["qmerge_ratio"] >= T18_QRATIO / 2:
                cells.append(f"T18 x{x}-t{tl}-L: in-merge p99 / quiet p99 {m['qmerge_ratio']:.2f}")
    out += [f"- {c}" for c in cells] or ["- no cell with a ratio of 1.3 (layouts) or 1.0 (in-merge p99, half of the bar) or more among the valid rows"]
    out += ["- the T17 decision cells (split and full beam, m in the claim grid, ef 50 and 100) and the T18 claim cells (x0.10, both tails, long phase) are repeated whatever the result says, on both datasets, before the proposal is quoted"]
    return out


def check_suite(path):
    s = open(path, encoding="utf-8").read()
    need = [f'TD="{TD}"', f'LB="{LB}"', "EFL=20:50:100:200", "efSearch=20:50:100:200:400:800", '"$TD,sealEvery=$((N - M))"', '"$TD,sealEvery=$((N - M)),splitBeam=true"', '"$TD,sealEvery=$((N - M)),noFinalSeal=true"',
            "for M in " + " ".join(str(m) for m in MS), "for M in " + " ".join(str(m) for m in TAIL_MS), '"maxSegments=1,$LB,tailLimit=$TL"', '"maxSegments=2,$LB,mergeTriggerRatio=$X,tailLimit=$TL"',
            "sift128) RATE=%d;;" % RATE["sift128"], "dbpedia768) RATE=%d;;" % RATE["dbpedia768"], "for X in " + " ".join(XS), 'LT=%d; [ "$X" != 0.25 ] || LT=%d' % (LONG_DEFAULT, LONG_TURNS["0.25"]),
            "--insertsPerTurn %d" % IPT, "--loopStatsAfterSettle 1", "--insertRate \"$RATE\"", 'layarm "cap1-t$TL-h" %d' % HEAVY_TURNS, 'layarm "x$X-t$TL-h" %d' % HEAVY_TURNS, 'layarm "x$X-t$TL-L" "$LT"',
            "for TL in " + " ".join(str(t) for t in TAILS), "for TL in 2000 500", f"OWNVEC_TAG={TAG}", "tier_layout_report.py"]
    miss = [x for x in need if x not in s]
    for x in miss:
        print("MISSING in " + path + ": " + x, file=sys.stderr)
    assert lay_arms(100000)[0][1] == TD + ",sealEvery=99750" and lay_arms(100000)[1][1] == TD + ",sealEvery=99750,splitBeam=true" and lay_arms(100000)[-1][1] == TD + ",sealEvery=90000,noFinalSeal=true"
    names = [a[0] for a in mix_arms()]
    assert len(names) == len(set(names)) == 2 * (1 + len(XS)) + 2 * len(XS)
    assert [a for a in mix_arms() if a[0] == "x0.10-t2000-L"][0][6] == "maxSegments=2,mergeFan=2,mergeRatePerSec=0,mergeAll=true,mergeTriggerRatio=0.10,tailLimit=2000"
    print("check ok" if not miss else "check FAILED")
    return 1 if miss else 0


def selftest():
    n = 100000
    tmp = tempfile.mkdtemp(prefix="tier-layout-selftest-")
    rec, mix = {}, {}

    def gr(ef):
        return 1.0 - 1.0 / (ef + 10.0)

    def gp50(ef):
        return 50.0 + ef

    ts = [0]

    def rrow(ctor, index, ef, recall, p50, **extra):
        ts[0] += 1
        r = {"cmd": "recall", "dataset": "sift128", "n": n, "harness": TAG, "index": index, "ctor": ctor, "sweep_val": str(ef), "recall10": recall, "p50_us": p50, "p99_us": p50 * 1.3, "ts": "t%06d" % ts[0], "tier_failures": 0}
        r.update(extra)
        rec[(index, ctor, ef)] = r

    for ef in (20, 50, 100, 200, 400, 800):
        rrow("", "graph", ef, gr(ef), gp50(ef))
    for label, ctor, kind, m, want in lay_arms(n):
        bad = kind == "split" and m == 10000
        for ef in (20, 50, 100, 200):
            rrow(ctor, "tier", ef, gr(ef) + 0.001, gp50(ef) * (2.0 if bad else 1.1), tier_segmentSizes=("1;1" if kind == "full" and m == 250 and ef == 50 else want[0]), tier_tailSize=want[1], tier_segments=1)
    # mixed rows: a trace of 300 loop queries, 150 inside a merge interval of 1.0e9 to 2.0e9 ns
    for name, kind, tl, x, phase, turns, ctor in mix_arms():
        tp = os.path.join(tmp, name + ".csv")
        dm = 400.0 if x == "0.02" else 250.0
        with open(tp, "w", encoding="utf-8") as fh:
            fh.write("# kind,phase,i,turn,j,t0_ns,dur_ns,alloc_b,act\n")
            for i in range(150):
                fh.write("Q,loop,%d,%d,0,%d,%d,0,2\n" % (i, i // 4, 1_100_000_000 + i * 1_000_000, int(dm * 1000)))
            for i in range(150):
                fh.write("Q,loop,%d,%d,0,%d,100000,0,0\n" % (150 + i, (150 + i) // 4, 3_000_000_000 + i * 1_000_000))
        ts[0] += 1
        big_rows = n + 5000
        mix[name] = {"cmd": "mixed", "dataset": "sift128", "n": n, "harness": TAG, "arm": name, "ts": "t%06d" % ts[0], "tier_failures": 0, "loop_adds": turns * IPT, "tier_start_segmentSizes": str(n), "tier_start_tailSize": 0,
                     "cfg_tailLimit": tl, "cfg_maxSegments": 1 if kind == "cap1" else 2, "cfg_mergeTriggerRatio": 0.0 if kind == "cap1" else float(x), "insert_rate": RATE["sift128"], "loop_stats_after_settle": 1,
                     "settle_ms": 1000.0, "settle_ms_max": 1800000, "trace_path": tp, "loop_bigMerges": 4, "loop_merges": 6, "loop_bigMergedVectors": 4 * big_rows, "loop_mergedVectors": 4 * big_rows + 3000,
                     "loop_mergeWriteAmp": 5.0, "loop_totalWriteAmp": 6.0, "loop_seals": 20, "loop_sealMillis": 2000, "loop_mergeMillis": 8000, "loop_backpressureWaits": 0, "loop_s": 150.0, "fresh_hit_rate": 1.0,
                     "q_p50_us": 200.0, "q_p99_us": 300.0, "quiet_pre_p50_us": 150.0, "quiet_pre_p99_us": 160.0, "ins_p99_us": 20.0, "loop_t0_ns": 500_000_000,
                     "tier_taskKinds": "1;2;1", "tier_taskStartNs": "400000000;1000000000;2500000000", "tier_taskEndNs": "450000000;2000000000;2600000000", "tier_taskRows": "2000;%d;2000" % big_rows,
                     "tier_segmentSizes": "%d;500" % big_rows}
    mix["x0.25-t500-L"]["loop_bigMerges"] = 2  # void: fewer than 3 merges into the big segment
    text = "\n".join(report(rec, mix, "sift128", n))
    assert "m=250, full beam (claim): ef 50: no valid row" in text, "the void rule must drop the row with the wrong sizes"
    assert "m=10000, split beam (claim)" in text and "m=10000, split beam (claim): ef 50: recall difference" in text and "FAILS" in text
    assert "- T17 (split beam, m in 250, 500, 2000, 10000): FAILS" in text
    assert "largest m of the claim grid that holds for the split beam with every smaller m also holding: 2000" in text, text
    assert "- m=2000, split beam (claim):" in text and "=> holds" in text
    assert "VOID: fewer than 3 big merges" in text
    assert "- T18 at X = 0.10 (the claim): HOLDS in both tails" in text, text
    assert "- T18 at X = 0.02: FAILS in at least one row" in text
    assert "X = 0.10, tail 2000: T17 at the grid layout m = 10000 (split beam): does not hold" in text
    assert "next option is a bigger exact tail" in text
    # the in-merge p99: 150 queries of 250 us over a quiet p99 of 160 us
    mm = mixed_metrics(mix["x0.10-t2000-L"], n, 400, "x", 2000, "0.10", "L", 3000)
    assert mm["qmerge_n"] == 150 and abs(mm["qmerge"] - 250.0) < 1e-9 and abs(mm["qmerge_ratio"] - 250.0 / 160.0) < 1e-9 and not mm["why"], mm
    assert abs(mm["busy"] - (10.0 / 151.0)) < 1e-9 and abs(mm["per1000"] - (4 * (n + 5000) + 3000) / 60000.0 * 1000.0) < 1e-6 and abs(mm["longest_merge_s"] - 1.0) < 1e-9, mm
    assert abs(at_recall([(0.9, 10.0), (1.0, 20.0)], 0.95) - 15.0) < 1e-9 and at_recall([(0.9, 10.0), (1.0, 20.0)], 1.1) is None
    assert pct99([float(i) for i in range(1, 101)]) == 99.0
    print("selftest ok")
    return 0


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--dataset")
    ap.add_argument("--n", type=int, default=100000)
    ap.add_argument("--results", default=RESULTS)
    ap.add_argument("--out")
    ap.add_argument("--check")
    ap.add_argument("--selftest", action="store_true")
    a = ap.parse_args()
    if a.selftest:
        return selftest()
    if a.check:
        return check_suite(a.check)
    if not a.dataset or a.dataset not in RATE:
        ap.error("--dataset is required (sift128 or dbpedia768)")
    rec = load(os.path.join(a.results, "recall.jsonl"), "recall", a.dataset, a.n)
    mix = load(os.path.join(a.results, "mixed.jsonl"), "mixed", a.dataset, a.n)
    if not rec:
        print(f"tier_layout_report: no recall rows for {a.dataset} n={a.n} with harness {TAG} in {a.results}", file=sys.stderr)
        return 1
    text = "\n".join(report(rec, mix, a.dataset, a.n)) + "\n"
    if a.out:
        with open(a.out, "w", encoding="utf-8") as fh:
            fh.write(text)
    sys.stdout.write(text)
    return 0


if __name__ == "__main__":
    sys.exit(main())
