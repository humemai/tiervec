#!/usr/bin/env python3
"""tier_p99_report.py (2026-11-07, README "Tier p99 under heavy inserts: rules T13 to T16"): classifier and report of the suite group tier-p99.

  tier_p99_report.py --dataset D [--out FILE] [--results DIR] [--eps-us 200]   report from the rows tagged own-vector-20261107-fix6 (results/mixed.jsonl), their traces and GC logs
  tier_p99_report.py --selftest                                              synthetic rows, trace and GC log with known answers (no files outside a temp dir)
  tier_p99_report.py --check-real ROWS.jsonl [TAG]                          the first p99 row of a real run (queue line ownvec-tier-p99-test): trace counts, GC log parse, clock calibration, task log
  tier_p99_report.py --check suite.sh --dataset D                           arm names and throttle values of suite.sh equal the ones here (the throttles are recomputed from logs/tier-diag-<ds>-report.md)

Every row is the heavy phase (300 x 20 inserts, 4 queries per turn, 1200 timed queries) of one fresh JVM. The quiet baseline is the same JVM's own timed queries before the first insert (quiet_pre, 3000 queries); the claim "the
p99 under the heavy phase is above 2x quiet" is per run (loop p99 / quiet p99 above 2.0), per arm it needs 4 of 5 runs. A slow query is one above 2x the quiet p99 of its own run. Each slow query is labelled by time overlap
with (a) a seal or merge interval from the index's task log, (b) a VM pause from the GC log (a GC pause or any other safepoint; the log clock is the JVM uptime clock, put on the harness System.nanoTime() clock with the harness'
own System.gc() calls, whose start and end the row records), (c) neither. The overlap tolerance is eps (default 200 us each side). The percentile definition is the harness': sorted[ceil(p * n) - 1]."""
import argparse
import bisect
import json
import math
import os
import re
import statistics
import sys
import tempfile

TAG = "own-vector-20261107-fix6"
RESULTS = os.environ.get("OWNVEC_RESULTS", "~/build-scratch/own-vector-20261107/results")
HERE = os.path.dirname(os.path.abspath(__file__))
LOGS = os.path.normpath(os.path.join(HERE, "..", "..", "logs"))
CAP2 = "maxSegments=2,mergeFan=2"
TURNS, IPT, QN = 300, 20, 3000
STATIC_THR = {"sift128": (8400, 4200, 13000), "dbpedia768": (1300, 630, 2500)}  # merge rate 1, merge rate 2, seal rate (README): checked by --check


def arms(ds):
    mr1, mr2, sr1 = STATIC_THR[ds]
    td = "tailLimit=1000000000,tailAgeMs=0,maxSegments=1000000,mergeRatePerSec=0,sealEvery=50000"
    # name, role, ctor, jvm flags, expectations (segments at start, dry, buildThreads, mergeRatePerSec, sealRatePerSec, collector bean prefix, no seal or merge in the loop, no GC in the loop)
    return [
        ("c2t2000", "T13 baseline, cap 2, tail 2000", CAP2, "", {"seg": 2}),
        ("c2t500", "T13 baseline, cap 2, tail 500", CAP2 + ",tailLimit=500", "", {"seg": 2}),
        ("c8t2000", "T13 baseline, cap 8 (default), tail 2000", "", "", {}),
        ("c8t500", "T13 baseline, cap 8 (default), tail 500", "tailLimit=500", "", {}),
        ("nomaint", "T15 no maintenance (forced 2 segments, nothing runs in the loop)", td, "", {"seg": 2, "idle": True}),
        ("dry", "T15 no index activity at all (vectors generated, idx.add not called)", td, "", {"seg": 2, "idle": True, "dry": True}),
        ("bt1", "T15 buildThreads 1", CAP2 + ",tailLimit=500,buildThreads=1", "", {"seg": 2, "bt": 1}),
        ("bt2", "T15 buildThreads 2", CAP2 + ",tailLimit=500,buildThreads=2", "", {"seg": 2, "bt": 2}),
        ("thr1", "T15 mergeRatePerSec %d" % mr1, CAP2 + ",tailLimit=500,mergeRatePerSec=%d" % mr1, "", {"seg": 2, "mr": mr1}),
        ("thr2", "T15 mergeRatePerSec %d" % mr2, CAP2 + ",tailLimit=500,mergeRatePerSec=%d" % mr2, "", {"seg": 2, "mr": mr2}),
        ("sthr", "T15 sealRate %d (cap 2, tail 2000: one seal, no merge)" % sr1, CAP2 + ",sealRate=%d" % sr1, "", {"seg": 2, "sr": sr1}),
        ("gcpar", "T15 ParallelGC", CAP2 + ",tailLimit=500", "-XX:+UseParallelGC", {"seg": 2, "gc": "PS"}),
        ("nogc", "T15 G1 with a 2 GB young generation (-Xmn2g): no GC expected in the loop", CAP2 + ",tailLimit=500", "-Xmn2g", {"seg": 2, "nogc": True}),
    ]


# ------------------------------------------------------------------------------------------------ small helpers
def pct(s, p):
    """the harness' percentile: sorted[ceil(p * n) - 1]"""
    return s[max(0, math.ceil(p * len(s)) - 1)]


def med(x):
    return statistics.median(x) if x else None


def f1(x, d=1):
    return "n/a" if x is None or (isinstance(x, float) and math.isnan(x)) else ("%." + str(d) + "f") % x


def ints(s):
    return [int(x) for x in str(s).split(";") if x != ""] if s is not None else []


def merge_iv(iv):
    out = []
    for s, e in sorted(iv):
        if out and s <= out[-1][1]:
            out[-1][1] = max(out[-1][1], e)
        else:
            out.append([s, e])
    return out


def overlaps(merged, starts, t0, t1, eps):
    """does [t0, t1] touch (within eps) any interval of the merged, sorted, disjoint list"""
    i = bisect.bisect_right(starts, t1 + eps) - 1
    return i >= 0 and merged[i][1] >= t0 - eps


# ------------------------------------------------------------------------------------------------ GC log
STAMP = re.compile(r"^\[(\d+)(ns|ms)\](?:\[[^\]]*\])*\s*(.*)$")
PAUSE = re.compile(r"\bPause\b.*?(\d+(?:\.\d+)?)ms\s*$")
SAFEPT = re.compile(r'Safepoint "([^"]+)".*?Reaching safepoint: (\d+) ns.*?At safepoint: (\d+) ns(?:.*?Total: (\d+) ns)?')
GCOPS = re.compile(r"^(G1|Parallel|PS|GenCollect|Serial|Shenandoah|Z[A-Z]|CollectForMetadata)")


def parse_gclog(path):
    """raw records of the GC log: u (the log time in JVM uptime ns), dur (ns), kind gc (a Pause line of the gc tag), spgc (a safepoint of a collector operation), sp (any other safepoint), name, sys (System.gc())"""
    out = []
    with open(path, encoding="utf-8", errors="replace") as f:
        for line in f:
            m = STAMP.match(line.rstrip("\n"))
            if not m:
                continue
            u = int(m.group(1)) * (1 if m.group(2) == "ns" else 1_000_000)
            txt = m.group(3)
            sp = SAFEPT.search(txt)
            if sp:
                dur = int(sp.group(4)) if sp.group(4) else int(sp.group(2)) + int(sp.group(3))
                out.append({"u": u, "dur": dur, "kind": "spgc" if GCOPS.match(sp.group(1)) else "sp", "name": sp.group(1), "sys": False})
                continue
            pz = PAUSE.search(txt)
            if pz and "Concurrent" not in txt:
                out.append({"u": u, "dur": int(float(pz.group(1)) * 1e6), "kind": "gc", "name": txt, "sys": "System.gc()" in txt})
    return out


def iv_of(p, conv):
    return (p["u"] - p["dur"], p["u"]) if conv == "end" else (p["u"], p["u"] + p["dur"])


def calibrate(marks, raw):
    """harness nanoTime minus JVM uptime ns, from the harness' System.gc() marks (t0, t1) and the Full GC pauses of the log in the same order. The true offset lies in [max(t0 - pause start), min(t1 - pause end)];
    returns (offset ns, window ms, marks used, convention) for the log time read as the pause end (the convention of the JDK log) or as its start, whichever is consistent; window below 0 = inconsistent"""
    sysp = sorted((p for p in raw if p["kind"] == "gc" and p["sys"]), key=lambda p: p["u"])
    k = min(len(marks), len(sysp))
    if k == 0:
        return None
    res = {}
    for conv in ("end", "start"):
        lo, hi = -math.inf, math.inf
        for (t0, t1), p in zip(marks[:k], sysp[:k]):
            s, e = iv_of(p, conv)
            lo, hi = max(lo, t0 - s), min(hi, t1 - e)
        res[conv] = ((lo + hi) / 2.0, (hi - lo) / 1e6, k, conv)
    return res["end"] if res["end"][1] >= 0 or res["start"][1] < 0 else res["start"]


# ------------------------------------------------------------------------------------------------ one run
def load_trace(path):
    ph = {"pre": [], "loop": [], "post": []}
    with open(path, encoding="utf-8") as f:
        for line in f:
            if line.startswith("Q,"):
                p = line.rstrip("\n").split(",")
                ph[p[1]].append((int(p[5]), int(p[6]), int(p[7]), int(p[3]), int(p[4]), int(p[8])))  # t0, dur, alloc bytes, turn, j, activity flag
    return ph


def marks_of(row):
    return [tuple(int(y) for y in x.split(":")) for x in str(row.get("gc_marks_ns") or "").split(";") if x]


def analyse(row, tr, raw, eps_ns):
    pre = sorted(x[1] for x in tr["pre"])
    post = sorted(x[1] for x in tr["post"])
    loop = tr["loop"]
    ld = sorted(x[1] for x in loop)
    q50, q99 = pct(pre, 0.5), pct(pre, 0.99)
    thr = 2.0 * q99
    kinds, st, en = ints(row.get("tier_taskKinds")), ints(row.get("tier_taskStartNs")), ints(row.get("tier_taskEndNs"))
    tasks = list(zip(kinds, st, en))
    tm = merge_iv([(s, e) for _, s, e in tasks])
    ts = [x[0] for x in tm]
    cal = calibrate(marks_of(row), raw) if raw is not None else None
    cal_ok = cal is not None and cal[1] >= 0
    gm, gs, om, os_ = [], [], [], []
    if cal_ok:
        for p in raw:
            s, e = iv_of(p, cal[3])
            iv = [s + cal[0], e + cal[0]]
            if p["kind"] in ("gc", "spgc"):
                gm.append(iv)
            else:
                om.append(iv)
        gm, om = merge_iv(gm), merge_iv(om)
    gs, os_ = [x[0] for x in gm], [x[0] for x in om]
    cls = {"a": 0, "b": 0, "ab": 0, "c": 0}
    n_a = slow_a = n_b = slow_b = 0
    gcs = oths = 0
    clean = []
    slow_turns = []
    for (t0, d, _al, turn, _j, _act) in loop:
        t1 = t0 + d
        a = overlaps(tm, ts, t0, t1, eps_ns) if tm else False
        g = overlaps(gm, gs, t0, t1, eps_ns) if gm else False
        o = overlaps(om, os_, t0, t1, eps_ns) if om else False
        b = g or o
        n_a += a
        n_b += b
        if not a and not b:
            clean.append((turn, d))
        if d > thr:
            slow_a += a
            slow_b += b
            gcs += g
            oths += (o and not g)
            cls["ab" if a and b else "a" if a else "b" if b else "c"] += 1
            slow_turns.append(turn)
    nl = len(loop)
    n_slow = sum(cls.values())
    # first queries after a swap: the up to 5 loop queries that start first after a task end (within 10 ms), their median / quiet p50, one value per swap
    first = []
    lt0 = [x[0] for x in loop]
    for _k, _s, e in tasks:
        i = bisect.bisect_left(lt0, e)
        w = [loop[x][1] for x in range(i, min(i + 5, nl)) if loop[x][0] - e <= 10_000_000]
        if len(w) >= 1:
            first.append(statistics.median(w) / q50)
    cs = sorted(d for _t, d in clean)
    third = max(1, TURNS // 3)
    cl3 = [[d for t, d in clean if lo <= t < lo + third] for lo in (0, third, 2 * third)]
    qa = sorted(x[2] for x in loop)
    return {
        "quiet_p50": q50, "quiet_p99": q99, "quiet_p999": pct(pre, 0.999), "post_p99": pct(post, 0.99),
        "p99": pct(ld, 0.99), "p999": pct(ld, 0.999), "max": ld[-1], "ratio": pct(ld, 0.99) / q99, "n_slow": n_slow, "frac_slow": n_slow / nl if nl else 0.0, "cls": cls,
        "a_any": slow_a, "b_any": slow_b, "b_gc": gcs, "b_oth": oths, "n_a": n_a, "n_b": n_b, "n": nl, "slow_not_a": n_slow - slow_a, "slow_not_b": n_slow - slow_b,
        "clean_n": len(cs), "clean_p99_ratio": (pct(cs, 0.99) / q99) if len(cs) >= 100 else None,
        "clean_thirds": [(statistics.median(x) / q50) if x else None for x in cl3], "first_after_swap": first,
        "slow_first10": (sum(1 for t in slow_turns if t < TURNS // 10) / len(slow_turns)) if slow_turns else None,
        "j0_p99": pct(sorted(x[1] for x in loop if x[4] == 0), 0.99) / q99 if any(x[4] == 0 for x in loop) else None,
        "jn_p99": pct(sorted(x[1] for x in loop if x[4] != 0), 0.99) / q99 if any(x[4] != 0 for x in loop) else None,
        "cal": cal, "cal_ok": cal_ok, "tasks": len(tasks), "task_max_ms": max([(e - s) / 1e6 for _k, s, e in tasks if s >= int(row.get("loop_t0_ns", 0)) - 10**9] or [0.0]),
        "alloc_p50": qa[len(qa) // 2] if qa else None,
    }


# ------------------------------------------------------------------------------------------------ validity
def problems(spec, row, tr):
    ex = spec[4]
    p = []
    if row.get("tier_failures") != 0:
        p.append("tier_failures %s" % row.get("tier_failures"))
    for k, n in (("pre", QN), ("loop", TURNS * 4), ("post", QN)):
        if len(tr[k]) != n:
            p.append("trace %s has %d lines, expected %d" % (k, len(tr[k]), n))
    if row.get("quiet_pre_n") != QN:
        p.append("quiet_pre_n %s" % row.get("quiet_pre_n"))
    if row.get("cpus") != 4:
        p.append("cpus %s (the harness runs on 4 cores, 8-11)" % row.get("cpus"))
    if ex.get("dry"):
        if row.get("dry_inserts") != 1 or row.get("loop_adds") != 0:
            p.append("dry arm but dry_inserts %s, loop_adds %s" % (row.get("dry_inserts"), row.get("loop_adds")))
    else:
        if row.get("loop_adds") != TURNS * IPT:
            p.append("loop_adds %s, expected %d" % (row.get("loop_adds"), TURNS * IPT))
        if row.get("fresh_hit_rate") != 1.0:
            p.append("fresh_hit_rate %s" % row.get("fresh_hit_rate"))
    if "seg" in ex and row.get("tier_start_segments") != ex["seg"]:
        p.append("tier_start_segments %s, expected %s" % (row.get("tier_start_segments"), ex["seg"]))
    if ex.get("idle") and (row.get("loop_seals") != 0 or row.get("loop_merges") != 0):
        p.append("maintenance ran in an idle arm (seals %s, merges %s)" % (row.get("loop_seals"), row.get("loop_merges")))
    for key, col in (("bt", "cfg_buildThreads"), ("mr", "cfg_mergeRatePerSec"), ("sr", "cfg_sealRatePerSec")):
        if key in ex and row.get(col) != ex[key]:
            p.append("%s is %s, expected %s (written is not in force)" % (col, row.get(col), ex[key]))
    if "gc" in ex and not str(row.get("gc_beans", "")).startswith(ex["gc"]):
        p.append("gc_beans %s does not start with %s" % (row.get("gc_beans"), ex["gc"]))
    if ex.get("nogc") and row.get("gc_count_loop") != 0:
        p.append("a GC ran in the loop (gc_count_loop %s): not a no-GC run" % row.get("gc_count_loop"))
    if not row.get("gclog_path") or not os.path.exists(row.get("gclog_path", "")):
        p.append("no GC log")
    return p


def load_rows(ds, tag, results):
    best = {}
    path = os.path.join(results, "mixed.jsonl")
    if os.path.exists(path):
        for line in open(path, encoding="utf-8"):
            if not line.startswith("{"):
                continue
            try:
                r = json.loads(line)
            except ValueError:
                continue
            if r.get("cmd") == "mixed" and r.get("harness") == tag and r.get("dataset") == ds and r.get("p99_mode") == 1:
                best[(r.get("arm"), r.get("rep"))] = r  # the latest row of a (arm, rep) wins
    return best


# ------------------------------------------------------------------------------------------------ report
def status(ratios):
    n = len(ratios)
    if n < 5:
        return "short"
    up = sum(1 for r in ratios if r > 2.0)
    return "above" if up >= 4 else "below" if n - up >= 4 else "split"


def summarise(runs):
    ok = [r for r in runs if not r["bad"]]
    ratios = [r["a"]["ratio"] for r in ok]
    pool = {"a": 0, "b": 0, "ab": 0, "c": 0}
    for r in ok:
        for k in pool:
            pool[k] += r["a"]["cls"][k]
    ns = sum(pool.values())

    def tot(k):
        return sum(r["a"][k] for r in ok)

    rr_a = rr_b = None
    n_all, n_a, n_b = tot("n"), tot("n_a"), tot("n_b")
    if ns and n_a and n_all - n_a and tot("slow_not_a") > 0:
        rr_a = (tot("a_any") / n_a) / (tot("slow_not_a") / (n_all - n_a))
    if ns and n_b and n_all - n_b and tot("slow_not_b") > 0:
        rr_b = (tot("b_any") / n_b) / (tot("slow_not_b") / (n_all - n_b))
    fas = [x for r in ok for x in r["a"]["first_after_swap"]]
    return {"n": len(runs), "valid": len(ok), "ratios": ratios, "status": status(ratios), "agree_up": sum(1 for x in ratios if x > 2.0), "pool": pool, "slow": ns,
            "share_a": (pool["a"] + pool["ab"]) / ns if ns else None, "share_b": (pool["b"] + pool["ab"]) / ns if ns else None, "share_c": pool["c"] / ns if ns else None,
            "rr_a": rr_a, "rr_b": rr_b, "fas": med(fas), "n_swaps": len(fas), "rows": ok}


def column(rows, f):
    return [f(r) for r in rows]


def reading(S):
    out = []
    base = [S.get("c2t2000"), S.get("c2t500")]
    if any(b is None or b["status"] == "short" for b in base):
        return ["not decidable yet: a cap-2 baseline arm has fewer than 5 valid runs (T13 needs 5)."]
    up = [b for b in base if b["status"] == "above"]
    if not up:
        return ["T13 does not hold at cap 2 on this dataset (fewer than 4 of 5 runs above 2.0x in both baseline arms): the T10 figure was the bar being too strict or one draw; T10 is re-read with these statistics (in-run quiet p99, p99.9, max, fraction above 2x), no fix."]
    if S.get("dry") and S["dry"]["status"] == "above":
        return ["HE: the dry arm (no index activity at all) is also above 2.0x in at least 4 of 5 runs: the loop and the harness produce the excess, not the tier; the T10 bar is re-read against the dry arm's ratio, no tier fix."]
    if S.get("nomaint") and S["nomaint"]["status"] == "above":
        out.append("state or loop, not maintenance: the nomaint arm (no seal or merge in the loop) is above 2.0x in at least 4 of 5 runs: HD (the tail grown between seals), HF (warm-up of the tail path) or HE; read the post-quiet column and the first-10-percent column.")
        return out
    pooled = {k: sum(b["pool"][k] for b in up) for k in ("a", "b", "ab", "c")}
    ns = sum(pooled.values())
    if ns == 0:
        return ["no slow query in the arms that are above 2.0x: the claim and the classes disagree, inspect the traces."]
    sa, sb, sc = (pooled["a"] + pooled["ab"]) / ns, (pooled["b"] + pooled["ab"]) / ns, pooled["c"] / ns
    out.append("pooled slow queries of the baseline arms above 2.0x: %d; overlap a (seal or merge) %.0f%%, b (VM pause) %.0f%%, c (neither) %.0f%%." % (ns, 100 * sa, 100 * sb, 100 * sc))
    if sc >= 0.5:
        out.append("(c) neither dominates: the bar was too strict or the cause is not maintenance, T10 is re-read with the new statistics; HD, HE and HF decide from the columns.")
    elif sb >= 0.5:
        ng = S.get("nogc")
        if ng and ng["status"] == "below":
            out.append("(b) dominates and the nogc arm is at or below 2.0x: the next change is the allocation that drives the young collections (the allocation columns and the 20 percent rule of the README name it).")
        else:
            out.append("(b) overlaps most slow queries but the nogc arm does not remove the excess (or has no 5 valid runs): the GC overlaps without being the cause, or the pause is a non-GC safepoint; read b_gc against b_oth.")
    elif sa >= 0.5:
        cands = [(n, S[n]) for n in ("bt1", "bt2", "thr1", "thr2", "sthr") if S.get(n) and S[n]["status"] == "below"]
        if cands:
            best = min(cands, key=lambda c: med([r["a"]["task_max_ms"] for r in c[1]["rows"]]) or 0.0)
            out.append("(a) dominates: arms at or below 2.0x: %s; proposed default: %s (the one with the smallest longest task time)." % (", ".join(n for n, _ in cands), best[0]))
        else:
            out.append("(a) dominates but no throttle or thread arm reaches 2.0x in 4 of 5 runs: a combination is a new experiment.")
    else:
        out.append("no class reaches 50 percent: mixed evidence, rerun with 10+ runs.")
    return out


def rerun_list(S):
    r = []
    for n, s in S.items():
        if s["valid"] and (s["status"] in ("split", "short") or (s["ratios"] and 1.5 <= med(s["ratios"]) <= 2.5)):
            r.append("%s (status %s, median ratio %s)" % (n, s["status"], f1(med(s["ratios"]), 2)))
    return r


def report(ds, results, eps_ns, out_path):
    rows = load_rows(ds, TAG, results)
    specs = arms(ds)
    lines = ["## Tier p99 under heavy inserts, %s n=100000 (rows tagged %s; 5 fresh JVMs per arm; descriptive)" % (ds, TAG), ""]
    S, runs_by, vt = {}, {}, []
    for spec in specs:
        runs = []
        for (arm, rep), row in sorted(((k, v) for k, v in rows.items() if k[0] == spec[0]), key=lambda kv: kv[0][1]):
            try:
                tr = load_trace(row["trace_path"])
                raw = parse_gclog(row["gclog_path"]) if row.get("gclog_path") and os.path.exists(row["gclog_path"]) else None
                a = analyse(row, tr, raw, eps_ns)
                bad = problems(spec, row, tr) + ([] if a["cal_ok"] else ["GC log clock calibration failed (%s)" % (a["cal"],)])
            except (OSError, KeyError, ValueError, IndexError) as e:
                a, bad = None, ["unreadable: %r" % (e,)]
            if a is not None:
                runs.append({"rep": rep, "row": row, "a": a, "bad": bad})
            vt.append("| %s | %s | %s |" % (spec[0], rep, "yes" if not bad else "VOID: " + "; ".join(bad)))
        runs_by[spec[0]] = runs
        if runs:
            S[spec[0]] = summarise(runs)
    lines += ["### Validity (a run is VOID, shown and left out of every verdict, when one of its checks fails)", "", "| arm | rep | valid |", "|---|---|---|"] + vt + [""]
    lines += ["### T13: loop p99 against the run's own quiet p99 (ratio per run; the claim 'above 2.0x' needs 4 of 5 runs)", "",
              "| arm | what | valid runs | ratio per run | median ratio | runs above 2.0x | status | quiet p99 us (median) | loop p99 us | p99.9 us | max us | share of loop queries above 2x quiet p99 | post-quiet p99 / quiet p99 |", "|---|---|---|---|---|---|---|---|---|---|---|---|---|"]
    for spec in specs:
        s = S.get(spec[0])
        if not s:
            lines.append("| %s | %s | 0 | not run | | | | | | | | | |" % (spec[0], spec[1]))
            continue
        ok = s["rows"]
        lines.append("| %s | %s | %d of %d | %s | %s | %d | %s | %s | %s | %s | %s | %s | %s |" % (
            spec[0], spec[1], s["valid"], s["n"], " ".join(f1(x, 2) for x in s["ratios"]), f1(med(s["ratios"]), 2), s["agree_up"], s["status"],
            f1(med(column(ok, lambda r: r["a"]["quiet_p99"])) and med(column(ok, lambda r: r["a"]["quiet_p99"])) / 1e3), f1(med(column(ok, lambda r: r["a"]["p99"])) and med(column(ok, lambda r: r["a"]["p99"])) / 1e3),
            f1(med(column(ok, lambda r: r["a"]["p999"])) and med(column(ok, lambda r: r["a"]["p999"])) / 1e3), f1(med(column(ok, lambda r: r["a"]["max"])) and med(column(ok, lambda r: r["a"]["max"])) / 1e3),
            f1(med(column(ok, lambda r: r["a"]["frac_slow"])) and 100 * med(column(ok, lambda r: r["a"]["frac_slow"])), 1) + "%", f1(med(column(ok, lambda r: r["a"]["post_p99"] / r["a"]["quiet_p99"])), 2)))
    lines += ["", "### T14: attribution of the slow queries (pooled over the valid runs of an arm; a seal or merge overlaps a large share of ALL loop queries, so the relative risk is the evidence, not the share)", "",
              "| arm | slow queries | a only | b only | a and b | c (neither) | share a | share b (gc / other safepoint) | share c | relative risk a | relative risk b | loop queries overlapping a (share) | first queries after a swap / quiet p50 (swaps) | clean-query p99 / quiet p99 | slow in the first 10% of turns | j=0 p99 / others p99 |", "|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|"]
    for spec in specs:
        s = S.get(spec[0])
        if not s or not s["valid"]:
            continue
        ok = s["rows"]
        p = s["pool"]
        gcs, oth = sum(r["a"]["b_gc"] for r in ok), sum(r["a"]["b_oth"] for r in ok)
        lines.append("| %s | %d | %d | %d | %d | %d | %s | %s (%d / %d) | %s | %s | %s | %s | %s (%d) | %s | %s | %s / %s |" % (
            spec[0], s["slow"], p["a"], p["b"], p["ab"], p["c"], f1(s["share_a"] and 100 * s["share_a"], 0) + "%", f1(s["share_b"] and 100 * s["share_b"], 0) + "%", gcs, oth, f1(s["share_c"] and 100 * s["share_c"], 0) + "%",
            f1(s["rr_a"], 1), f1(s["rr_b"], 1), f1(100 * sum(r["a"]["n_a"] for r in ok) / max(1, sum(r["a"]["n"] for r in ok)), 0) + "%", f1(s["fas"], 2), s["n_swaps"],
            f1(med([r["a"]["clean_p99_ratio"] for r in ok if r["a"]["clean_p99_ratio"] is not None]), 2), f1(med([r["a"]["slow_first10"] for r in ok if r["a"]["slow_first10"] is not None]) and 100 * med([r["a"]["slow_first10"] for r in ok if r["a"]["slow_first10"] is not None]), 0) + "%",
            f1(med([r["a"]["j0_p99"] for r in ok if r["a"]["j0_p99"] is not None]), 2), f1(med([r["a"]["jn_p99"] for r in ok if r["a"]["jn_p99"] is not None]), 2)))
    lines += ["", "### T15: what the controls say (same 5-run protocol; columns are medians over the valid runs)", "",
              "| arm | status | median ratio | buildThreads in force | mergeRatePerSec in force | sealRatePerSec in force | longest task ms | tasks in the run | cores busy in the loop | GC count in the loop | GC ms in the loop | JIT ms in the loop | query alloc p50 B | loop alloc MB | collector |", "|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|"]
    for spec in specs:
        s = S.get(spec[0])
        if not s or not s["valid"]:
            continue
        ok = s["rows"]

        def m(k):
            return med([r["row"].get(k) for r in ok if isinstance(r["row"].get(k), (int, float))])
        lines.append("| %s | %s | %s | %s | %s | %s | %s | %s | %s | %s | %s | %s | %s | %s | %s |" % (
            spec[0], s["status"], f1(med(s["ratios"]), 2), m("cfg_buildThreads"), m("cfg_mergeRatePerSec"), m("cfg_sealRatePerSec"), f1(med([r["a"]["task_max_ms"] for r in ok]), 0), f1(med([r["a"]["tasks"] for r in ok]), 0),
            f1(m("loop_cores_busy"), 2), m("gc_count_loop"), m("gc_ms_loop"), m("jit_ms_loop"), f1(med([r["a"]["alloc_p50"] for r in ok]), 0), f1(m("loop_alloc_mb"), 1), ok[0]["row"].get("gc_beans")))
    lines += ["", "### T16: the reading, computed from the rows with the rules written in the README before any row", ""] + ["- " + x for x in reading(S)]
    rl = rerun_list(S)
    lines += ["- cells to rerun with 10 or more runs (split, short, or a median ratio between 1.5 and 2.5): " + ("; ".join(rl) if rl else "none"), "- n=5 per arm, descriptive; the clock calibration window (ms) per run is in the validity table when it failed.", ""]
    text = "\n".join(lines) + "\n"
    if out_path:
        with open(out_path, "w", encoding="utf-8") as f:
            f.write(text)
    else:
        sys.stdout.write(text)
    return 0


# ------------------------------------------------------------------------------------------------ checks
def selftest():
    off = 500_000_000
    ms = 1_000_000
    d = tempfile.mkdtemp(prefix="p99selftest-")
    # GC log (uptime clock = harness clock - off): three System.gc() pauses and one young pause in the loop, one safepoint of a collector operation for it, one other safepoint
    lh = 20_000_000_000
    marks = [(1_000_000_000 + 10_000_000 * i, 1_000_000_000 + 10_000_000 * i + 25 * ms) for i in range(3)]
    lines = []
    for i, (t0, t1) in enumerate(marks):
        lines.append("[%dns][gc] GC(%d) Pause Full (System.gc()) 50M->20M(256M) 20.000ms" % (t1 - 3 * ms - off, i))
    gp0 = lh + 1_599_900_000 - off  # start of the loop pause in the log (uptime) clock
    lines.append("[%dns][gc,start] GC(5) Pause Young (Normal) (G1 Evacuation Pause)" % (gp0,))
    lines.append("[%dns][gc] GC(5) Pause Young (Normal) (G1 Evacuation Pause) 45M->12M(256M) 12.000ms" % (gp0 + 12 * ms,))
    lines.append('[%dns][safepoint] Safepoint "G1CollectForAllocation", Time since last: 1 ns, Reaching safepoint: 50000 ns, At safepoint: 11950000 ns, Total: 12000000 ns' % (gp0 + 12 * ms,))
    lines.append("[%dms][gc] GC(6) Concurrent Mark Cycle 5.000ms" % (3,))
    lines.append("[17ms][gc] GC(7) Pause Remark 20M->20M(256M) 1.000ms")
    glog = os.path.join(d, "gc.log")
    open(glog, "w").write("\n".join(lines) + "\n")
    raw = parse_gclog(glog)
    ok = []

    def check(name, cond, detail=""):
        ok.append(cond)
        print(("PASS " if cond else "FAIL ") + name + ("" if cond else " " + str(detail)))
    check("S1 parse: 3 system pauses, 1 young pause, 1 collector safepoint, 1 remark pause, no concurrent line", len(raw) == 6 and sum(1 for p in raw if p["sys"]) == 3 and sum(1 for p in raw if p["kind"] == "spgc") == 1, [(p["kind"], p["name"][:20]) for p in raw])
    check("S2 ms-unit stamp becomes ns", any(p["u"] == 17 * ms for p in raw))
    cal = calibrate(marks, raw)
    check("S3 calibration finds the offset within 3 ms with the end convention", cal is not None and cal[3] == "end" and cal[1] >= 0 and abs(cal[0] - off) < 3 * ms, cal)
    # trace: pre 3000 quiet queries; loop 1200 queries every 4 ms from l0h: 20 slow in a task, 3 slow in the GC pause, 5 slow in neither
    pre = [(i, 300_000 + (i % 50) * 1000, 100, -1, -1, -1) for i in range(QN)]
    loop = []
    for i in range(TURNS * 4):
        dur = 300_000 + (i % 50) * 1000
        if 100 <= i < 120:
            dur = 1_500_000
        if 400 <= i < 403:
            dur = 3_500_000
        if 900 <= i < 905:
            dur = 2_000_000
        loop.append((lh + i * 4 * ms, dur, 200, i // 4, i % 4, 0))
    tr = {"pre": [(t, d, a, tu, j, ac) for (t, d, a, tu, j, ac) in pre], "loop": loop, "post": list(pre)}
    row = {"tier_taskKinds": "1;2", "tier_taskStartNs": "%d;%d" % (lh + 400 * ms, lh + 500 * ms), "tier_taskEndNs": "%d;%d" % (lh + 480 * ms, lh + 520 * ms), "gc_marks_ns": ";".join("%d:%d" % m for m in marks), "loop_t0_ns": lh}
    a = analyse(row, tr, raw, 200_000)
    check("S4 quiet p99 is the 30th worst of 3000", abs(a["quiet_p99"] - pct(sorted(x[1] for x in pre), 0.99)) < 1 and a["quiet_p99"] < 400_000, a["quiet_p99"])
    check("S5 28 slow queries: a only 20, b only 3, neither 5", a["cls"] == {"a": 20, "b": 3, "ab": 0, "c": 5} and a["n_slow"] == 28, a["cls"])
    check("S6 loop p99 ratio above 2 (28 slow of 1200 is more than 1 percent)", a["ratio"] > 2.0, a["ratio"])
    check("S7 gc overlap is a collector pause (b_gc 3), no other safepoint", a["b_gc"] == 3 and a["b_oth"] == 0, (a["b_gc"], a["b_oth"]))
    check("S8 relative risk of a: 27 queries overlap a task (21 and 6 within eps of the two tasks, 20 of them slow), 8 of the other 1173 are slow", a["n_a"] == 27 and a["slow_not_a"] == 8, (a["n_a"], a["slow_not_a"]))
    check("S9 first queries after the swaps are counted (the second task end falls after the first query)", len(a["first_after_swap"]) == 2, a["first_after_swap"])
    check("S10 status rule: 4 of 5 above, 4 of 5 below, 3 of 5 split, 4 runs short", status([2.1] * 4 + [1.0]) == "above" and status([1.0] * 4 + [3.0]) == "below" and status([3.0] * 3 + [1.0] * 2) == "split" and status([3.0] * 4) == "short")
    check("S11 percentile equals the harness: ceil(0.99 * 1200) - 1 = 1187", pct(list(range(1200)), 0.99) == 1187 and pct(list(range(3000)), 0.99) == 2969)
    S = {"c2t2000": {"status": "above", "pool": {"a": 20, "b": 3, "ab": 0, "c": 5}, "rows": [], "valid": 5}, "c2t500": {"status": "above", "pool": {"a": 20, "b": 3, "ab": 0, "c": 5}, "rows": [], "valid": 5}}
    check("S12 reading with no control arms names (a) as the dominant class", any("(a) dominates" in x for x in reading(S)), reading(S))
    print("SELFTEST %s %d of %d" % ("OK" if all(ok) else "FAILED", sum(ok), len(ok)))
    return 0 if all(ok) else 1


def check_real(path, tag):
    last = None
    for line in open(path, encoding="utf-8"):
        if line.startswith("{"):
            r = json.loads(line)
            if last is None and r.get("cmd") == "mixed" and r.get("p99_mode") == 1 and (tag is None or r.get("harness") == tag):
                last = r  # the first p99 row: a second Bench.main in one JVM would shift the System.gc() pairing
    ok = []

    def check(name, cond, detail=""):
        ok.append(bool(cond))
        print(("PASS " if cond else "FAIL ") + name + ("" if cond else " " + str(detail)))
    check("R1 a p99 row exists", last is not None)
    if last is None:
        return 1
    tr = load_trace(last["trace_path"])
    n = last["quiet_pre_n"]
    check("R2 trace has quiet_pre_n pre, 1200 loop and quiet_post_n post lines", len(tr["pre"]) == n and len(tr["loop"]) == last["turns"] * 4 and len(tr["post"]) == last["quiet_post_n"], (len(tr["pre"]), len(tr["loop"]), len(tr["post"])))
    check("R3 loop trace lies inside loop_t0_ns and loop_t1_ns", all(last["loop_t0_ns"] <= x[0] <= last["loop_t1_ns"] for x in tr["loop"]))
    raw = parse_gclog(last["gclog_path"]) if last.get("gclog_path") and os.path.exists(last["gclog_path"]) else None
    check("R4 the GC log exists and holds a Full GC pause of System.gc()", raw is not None and any(p["sys"] for p in raw), last.get("gclog_path"))
    check("R5 the GC log holds safepoint records", raw is not None and any(p["kind"] in ("sp", "spgc") for p in raw))
    cal = calibrate(marks_of(last), raw or [])
    check("R6 the harness' System.gc() marks and the log agree on a clock offset (window >= 0, at most 10 ms)", cal is not None and 0 <= cal[1] <= 10.0, cal)
    a = analyse(last, tr, raw, 200_000)
    check("R7 the task log of the loop is not empty and every task starts before it ends", a["tasks"] >= 1 and all(s < e for s, e in zip(ints(last["tier_taskStartNs"]), ints(last["tier_taskEndNs"]))))
    check("R8 p99.9 and max are ordered", last["q_p999_us"] >= last["q_p99_us"] and last["q_max_us"] >= last["q_p999_us"])
    check("R9 the Config in force is in the row (cfg_maxSegments, cfg_buildThreads)", "cfg_maxSegments" in last and "cfg_buildThreads" in last)
    print("CHECK-REAL %s %d of %d" % ("OK" if all(ok) else "FAILED", sum(ok), len(ok)))
    return 0 if all(ok) else 1


def check_suite(path, ds):
    txt = open(path, encoding="utf-8").read()
    ok = []
    for spec in arms(ds):
        name = spec[0]
        ok.append(re.search(r"^\s*p99arm %s " % re.escape(name), txt, re.M) is not None)
        if not ok[-1]:
            print("suite.sh has no p99arm line for " + name)
    m = re.search(r"%s\) MR1=(\d+); MR2=(\d+); SR1=(\d+);;" % ds, txt)
    ok.append(m is not None and tuple(int(x) for x in m.groups()) == STATIC_THR[ds])
    diag = open(os.path.join(LOGS, "tier-diag-%s-report.md" % ds), encoding="utf-8").read()
    g = re.search(r"sealed vectors (\d+), merged vectors (\d+),.*?seal ms (\d+), merge ms (\d+)", diag)
    tm = int(g.group(2)) / int(g.group(4)) * 1000.0
    ts = int(g.group(1)) / int(g.group(3)) * 1000.0
    want = (float("%.2g" % (0.5 * tm)), float("%.2g" % (0.25 * tm)), float("%.2g" % (0.5 * ts)))
    print("merge speed %.0f vectors/s, seal speed %.0f vectors/s from the diag report; throttles %s; suite.sh/report %s" % (tm, ts, want, STATIC_THR[ds]))
    ok.append(tuple(int(x) for x in want) == STATIC_THR[ds])
    print("CHECK %s" % ("OK" if all(ok) else "FAILED"))
    return 0 if all(ok) else 1


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--dataset")
    ap.add_argument("--out")
    ap.add_argument("--results", default=RESULTS)
    ap.add_argument("--eps-us", type=float, default=200.0)
    ap.add_argument("--selftest", action="store_true")
    ap.add_argument("--check-real", nargs="+")
    ap.add_argument("--check")
    a = ap.parse_args()
    if a.selftest:
        return selftest()
    if a.check_real:
        return check_real(a.check_real[0], a.check_real[1] if len(a.check_real) > 1 else None)
    if a.check:
        return check_suite(a.check, a.dataset)
    if not a.dataset:
        ap.error("--dataset is required")
    return report(a.dataset, a.results, int(a.eps_us * 1000), a.out)


if __name__ == "__main__":
    sys.exit(main())
