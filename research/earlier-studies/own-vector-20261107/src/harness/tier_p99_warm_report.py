#!/usr/bin/env python3
"""tier_p99_warm_report.py (2026-11-07, README "Tier p99 warm-up control: rule T21"): report of the suite group tier-p99-warm.

  tier_p99_warm_report.py --dataset D [--out FILE] [--results DIR] [--eps-us 200]   rows tagged own-vector-20261107-fix6w (the warmed arms) read against the rows tagged own-vector-20261107-fix6 (the unwarmed arms
                                                                                   of the same dataset), both from results/mixed.jsonl, with their traces and GC logs
  tier_p99_warm_report.py --selftest                                              synthetic summaries with known verdicts (no files outside a temp dir)
  tier_p99_warm_report.py --check suite.sh --dataset D                            suite.sh has the group tier-p99-warm with the four arms, --warmTurns and the fix6w tag; the group tier-p99 is intact

It imports the classifier of tier_p99_report.py unchanged (the same trace, GC log and task log analysis, the same validity checks, the same status rule: an arm is `above` when at least 4 of its 5 valid runs have a ratio of loop
p99 to the run's own quiet p99 above 2.0, `below` when at least 4 are at or below it, else `split`). Differences for the warmed arms: the task log is cut to the tasks that end at or after the start of the timed loop (the
base build's and the warm-up's tasks are before it), the start-segment check is dropped (what the warm-up left is not the base build's two segments), and the warm columns are checked (warm_turns, warm_inserts, warm_queries,
loop_start_size, final_size). The T21 verdict is computed here from the rows with the rule written in the README before any row."""
import argparse
import os
import re
import sys
import tempfile

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))  # python -I leaves the script's directory off the path
import tier_p99_report as P

TAG_W = "own-vector-20261107-fix6w"
WARM_TURNS = 150
PAIRS = [("c2t2000-warm", "c2t2000"), ("c2t500-warm", "c2t500"), ("c8t2000-warm", "c8t2000"), ("c8t500-warm", "c8t500")]  # warmed arm, its unwarmed arm of tier-p99
DECIDING = ("c2t2000-warm", "c2t500-warm")  # the arms T21 is decided on (cap 2: the 7.8x and 10.1x medians of the sift128 p99 report); the cap-8 arms are descriptive
SHARE_LIMIT = 0.40  # T21: the share of slow queries in the first 10 percent of the turns must fall below this (it was 55 to 100 percent in every arm of tier-p99)


def warm_spec(spec, wname):
    ex = {k: v for k, v in spec[4].items() if k != "seg"}  # the segment count at the start of the timed loop is what the warm-up left, not the two segments of the base build
    return (wname, spec[1] + ", after %d untimed warm-up turns" % WARM_TURNS, spec[2], spec[3], ex)


def only_loop_tasks(row):
    """a copy of the row whose task log holds the tasks that end at or after the start of the timed loop"""
    r = dict(row)
    kinds, st, en = P.ints(row.get("tier_taskKinds")), P.ints(row.get("tier_taskStartNs")), P.ints(row.get("tier_taskEndNs"))
    t0 = int(row.get("loop_t0_ns", 0))
    keep = [i for i in range(min(len(kinds), len(st), len(en))) if en[i] >= t0]
    r["tier_taskKinds"] = ";".join(str(kinds[i]) for i in keep)
    r["tier_taskStartNs"] = ";".join(str(st[i]) for i in keep)
    r["tier_taskEndNs"] = ";".join(str(en[i]) for i in keep)
    return r


def warm_problems(row):
    p = []
    for col, want in (("warm_turns", WARM_TURNS), ("warm_inserts", WARM_TURNS * P.IPT), ("warm_queries", WARM_TURNS * 4)):
        if row.get(col) != want:
            p.append("%s %s, expected %d" % (col, row.get(col), want))
    ls, fs = row.get("loop_start_size"), row.get("final_size")
    if not isinstance(ls, (int, float)) or ls <= 0:
        p.append("loop_start_size %s" % (ls,))
    elif isinstance(fs, (int, float)) and fs - ls != P.TURNS * P.IPT:
        p.append("final_size %s minus loop_start_size %s is not the %d inserts of the timed loop" % (fs, ls, P.TURNS * P.IPT))
    return p


def run_arm(spec, rows, eps_ns, warm):
    """(runs, validity lines) of one arm; the same pipeline as tier_p99_report.report"""
    runs, vt = [], []
    for (_arm, rep), row in sorted(((k, v) for k, v in rows.items() if k[0] == spec[0]), key=lambda kv: kv[0][1]):
        try:
            tr = P.load_trace(row["trace_path"])
            raw = P.parse_gclog(row["gclog_path"]) if row.get("gclog_path") and os.path.exists(row["gclog_path"]) else None
            a = P.analyse(only_loop_tasks(row) if warm else row, tr, raw, eps_ns)
            bad = P.problems(spec, row, tr) + (warm_problems(row) if warm else []) + ([] if a["cal_ok"] else ["GC log clock calibration failed (%s)" % (a["cal"],)])
        except (OSError, KeyError, ValueError, IndexError) as e:
            a, bad = None, ["unreadable: %r" % (e,)]
        if a is not None:
            runs.append({"rep": rep, "row": row, "a": a, "bad": bad})
        vt.append("| %s | %s | %s |" % (spec[0], rep, "yes" if not bad else "VOID: " + "; ".join(bad)))
    return runs, vt


def share10(S):
    """median over the valid runs of the per-run share of slow queries in the first 10 percent of the turns (the column of the T14 table of tier-p99); None when no run has a slow query"""
    v = [r["a"]["slow_first10"] for r in S["rows"] if r["a"]["slow_first10"] is not None]
    return P.med(v) if v else None


def verdict(SW, SU):
    """(state, lines): state is holds, refuted, na (T21 does not apply: a matching unwarmed cap-2 arm is not `above`) or none (not decidable)"""
    for w in DECIDING:
        u = SU.get(w[:-5])
        if u is None or u["valid"] < 5 or u["status"] != "above":
            return "na", ["T21 does not apply to this dataset: the unwarmed arm %s is not `above` with 5 valid runs in the tier-p99 report (status %s), so there is no inflation to explain." % (w[:-5], "missing" if u is None else u["status"])]
    for w in DECIDING:
        s = SW.get(w)
        if s is None or s["valid"] < 5:
            return "none", ["not decidable yet: %s has fewer than 5 valid runs (T21 needs 5 in each of %s)." % (w, " and ".join(DECIDING))]
    lines, ok, weak = [], True, []
    for w in DECIDING:
        s = SW[w]
        sh = share10(s)
        r_ok = s["status"] == "below"
        s_ok = sh is None or sh < SHARE_LIMIT
        lines.append("%s: status %s (%d of %d valid runs above 2.0x, ratios %s), slow in the first 10%% of turns %s (limit below %.0f%%; no slow query counts as met): ratio %s, share %s." % (
            w, s["status"], s["agree_up"], s["valid"], " ".join(P.f1(x, 2) for x in s["ratios"]), "n/a" if sh is None else "%.0f%%" % (100 * sh), 100 * SHARE_LIMIT, "met" if r_ok else "NOT met", "met" if s_ok else "NOT met"))
        ok = ok and r_ok and s_ok
        if s["status"] == "split":
            weak.append(w)
    if ok:
        lines.append("T21 HOLDS: the heavy-phase p99 inflation of the cap-2 arms is a warm-up effect (HF). T10 (the tier bar q p99 <= 2.0 x quiet p99) is re-read as passing at steady state; the proposed policy stays decided by T9 and the layout study.")
    else:
        lines.append("T21 is REFUTED by its pre-registered rule: the inflation is not removed by %d warm-up turns. HD, the tail grown between seals, is the lead, and T10 is a real failure at heavy insert rates. Read next: the arm c2t2000-warm, the column 'clean-query median / quiet p50 by third of the loop' (rising from the first to the third third means the cost grows with the tail), the column 'slow in the first 10%% of turns' (still at or above 40%% means the cost recurs at the start of each heavy phase) and 'post-quiet p99 / quiet p99'." % WARM_TURNS)
        if weak:
            lines.append("weak refutation: %s is split (not 4 of 5 either way); rerun it with 10 or more runs before the refutation is relied on." % ", ".join(weak))
    return ("holds" if ok else "refuted"), lines


def mcol(runs, f, d=1, scale=1.0, suffix=""):
    v = [f(r) for r in runs]
    v = [x for x in v if x is not None]
    return P.f1(P.med(v) * scale, d) + suffix if v else "n/a"


def thirds(runs):
    out = []
    for k in range(3):
        v = [r["a"]["clean_thirds"][k] for r in runs if r["a"]["clean_thirds"][k] is not None]
        out.append(P.f1(P.med(v), 2) if v else "n/a")
    return " / ".join(out)


def report(ds, results, eps_ns, out_path):
    rows_w = P.load_rows(ds, TAG_W, results)
    rows_u = P.load_rows(ds, P.TAG, results)
    base = {s[0]: s for s in P.arms(ds)}
    order, SW, SU, vt_w, vt_u, runs_by = [], {}, {}, [], [], {}
    for wname, uname in PAIRS:
        for name, spec, rows, warm, S, vt in ((uname, base[uname], rows_u, False, SU, vt_u), (wname, warm_spec(base[uname], wname), rows_w, True, SW, vt_w)):
            runs, v = run_arm(spec, rows, eps_ns, warm)
            vt += v
            runs_by[name] = (spec, runs)
            if runs:
                S[name] = P.summarise(runs)
            order.append(name)
    lines = ["## Tier p99 warm-up control (T21), %s n=100000 (warmed rows tagged %s, %d warm-up turns, 5 fresh JVMs per arm; unwarmed rows tagged %s from the same results file; descriptive)" % (ds, TAG_W, WARM_TURNS, P.TAG), ""]
    lines += ["### Validity (a run is VOID, shown and left out of every verdict, when one of its checks fails; the warmed arms add the warm columns and drop the start-segment check)", "", "| arm | rep | valid |", "|---|---|---|"] + vt_u + vt_w + [""]
    lines += ["### T13 with and without the warm-up (ratio per run = loop p99 over the quiet_pre p99 of the same JVM, measured before the warm-up; `below` needs 4 of 5 runs at or under 2.0x)", "",
              "| arm | what | valid runs | ratio per run | median ratio | runs above 2.0x | status | quiet p99 us (median) | loop p99 us | p99.9 us | max us | share of loop queries above 2x quiet p99 | post-quiet p99 / quiet p99 | JIT ms in the loop | vectors at loop start (median) |", "|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|"]
    for name in order:
        spec, runs = runs_by[name]
        S = SW.get(name) or SU.get(name)
        if not S:
            lines.append("| %s | %s | 0 | not run | | | | | | | | | | | |" % (name, spec[1]))
            continue
        ok = S["rows"]
        lines.append("| %s | %s | %d of %d | %s | %s | %d | %s | %s | %s | %s | %s | %s | %s | %s | %s |" % (
            name, spec[1], S["valid"], S["n"], " ".join(P.f1(x, 2) for x in S["ratios"]), P.f1(P.med(S["ratios"]), 2), S["agree_up"], S["status"],
            mcol(ok, lambda r: r["a"]["quiet_p99"], 1, 1e-3), mcol(ok, lambda r: r["a"]["p99"], 1, 1e-3), mcol(ok, lambda r: r["a"]["p999"], 1, 1e-3), mcol(ok, lambda r: r["a"]["max"], 1, 1e-3),
            mcol(ok, lambda r: r["a"]["frac_slow"], 1, 100.0, "%"), mcol(ok, lambda r: r["a"]["post_p99"] / r["a"]["quiet_p99"], 2),
            mcol(ok, lambda r: r["row"].get("jit_ms_loop") if isinstance(r["row"].get("jit_ms_loop"), (int, float)) else None, 0),
            mcol(ok, lambda r: r["row"].get("loop_start_size") if isinstance(r["row"].get("loop_start_size"), (int, float)) else None, 0)))
    lines += ["", "### Where the slow queries sit (pooled over the valid runs; a slow query is above 2x the quiet p99 of its run)", "",
              "| arm | slow queries | slow in the first 10% of turns (median of per-run shares) | clean-query median / quiet p50 by third of the loop | clean-query p99 / quiet p99 | j=0 p99 / others p99 | share a (seal or merge) | share b (GC or safepoint) | share c (neither) |", "|---|---|---|---|---|---|---|---|---|"]
    for name in order:
        S = SW.get(name) or SU.get(name)
        if not S or not S["valid"]:
            continue
        ok = S["rows"]
        sh = share10(S)
        lines.append("| %s | %d | %s | %s | %s | %s / %s | %s | %s | %s |" % (
            name, S["slow"], "n/a" if sh is None else "%.0f%%" % (100 * sh), thirds(ok), mcol([r for r in ok if r["a"]["clean_p99_ratio"] is not None], lambda r: r["a"]["clean_p99_ratio"], 2),
            mcol(ok, lambda r: r["a"]["j0_p99"], 2), mcol(ok, lambda r: r["a"]["jn_p99"], 2),
            P.f1(S["share_a"] and 100 * S["share_a"], 0) + "%", P.f1(S["share_b"] and 100 * S["share_b"], 0) + "%", P.f1(S["share_c"] and 100 * S["share_c"], 0) + "%"))
    st, vl = verdict(SW, SU)
    lines += ["", "### T21: the reading, computed from the rows with the rule written in the README before any row", "", "- verdict: %s" % st] + ["- " + x for x in vl]
    rl = P.rerun_list(SW)
    lines += ["- cells to rerun with 10 or more runs (a warmed arm that is split or short, or has a median ratio between 1.5 and 2.5; the cap-8 arms are descriptive but c8t2000 was split unwarmed): " + ("; ".join(rl) if rl else "none"),
              "- the timed loop of a warmed arm starts from %d more vectors than an unwarmed one (%d warm turns x %d inserts); n=5 per arm, descriptive." % (WARM_TURNS * P.IPT, WARM_TURNS, P.IPT), ""]
    text = "\n".join(lines) + "\n"
    if out_path:
        with open(out_path + ".new", "w", encoding="utf-8") as f:  # a new inode, then rename: nothing reads the report half written
            f.write(text)
        os.replace(out_path + ".new", out_path)
    else:
        sys.stdout.write(text)
    return 0


# ------------------------------------------------------------------------------------------------ checks
def fake(ratio, first10):
    return {"rep": 1, "row": {}, "bad": [], "a": {"ratio": ratio, "cls": {"a": 0, "b": 0, "ab": 0, "c": 0}, "n": 1200, "n_a": 0, "n_b": 0, "slow_not_a": 0, "slow_not_b": 0, "a_any": 0, "b_any": 0, "first_after_swap": [], "slow_first10": first10}}


def arm_summary(ratios, first10):
    return P.summarise([fake(r, first10) for r in ratios])


def selftest():
    ok = []

    def check(name, cond, detail=""):
        ok.append(bool(cond))
        print(("PASS " if cond else "FAIL ") + name + ("" if cond else " " + str(detail)))
    su = {"c2t2000": arm_summary([6.0] * 5, 0.7), "c2t500": arm_summary([5.0] * 5, 0.8)}
    good = arm_summary([1.2, 1.5, 1.8, 2.2, 1.4], 0.12)
    check("W1 holds: both cap-2 warmed arms below (4 of 5 at or under 2.0) and the share under 40%", verdict({"c2t2000-warm": good, "c2t500-warm": good}, su)[0] == "holds", verdict({"c2t2000-warm": good, "c2t500-warm": good}, su))
    bad = arm_summary([5.0, 6.0, 7.0, 1.5, 8.0], 0.12)
    check("W2 refuted: a cap-2 warmed arm above 2.0x in 4 of 5 runs", verdict({"c2t2000-warm": bad, "c2t500-warm": good}, su)[0] == "refuted")
    late = arm_summary([1.2] * 5, 0.60)
    check("W3 refuted: ratios fine but 60% of the slow queries still sit in the first 10% of the turns", verdict({"c2t2000-warm": late, "c2t500-warm": good}, su)[0] == "refuted")
    none = arm_summary([1.2] * 5, None)
    check("W4 holds when a warmed arm has no slow query at all (share undefined counts as met)", verdict({"c2t2000-warm": none, "c2t500-warm": good}, su)[0] == "holds")
    split = arm_summary([1.2, 1.4, 3.0, 3.5, 1.5], 0.12)
    st, vl = verdict({"c2t2000-warm": split, "c2t500-warm": good}, su)
    check("W5 split is refuted with a weak-refutation line naming the arm", st == "refuted" and any("weak refutation" in x and "c2t2000-warm" in x for x in vl), vl)
    check("W6 four valid runs is not decidable", verdict({"c2t2000-warm": arm_summary([1.2] * 4, 0.1), "c2t500-warm": good}, su)[0] == "none")
    check("W7 a missing warmed arm is not decidable", verdict({"c2t500-warm": good}, su)[0] == "none")
    check("W8 not applicable when the unwarmed cap-2 arm is not above", verdict({"c2t2000-warm": good, "c2t500-warm": good}, {"c2t2000": arm_summary([1.1] * 5, 0.1), "c2t500": su["c2t500"]})[0] == "na")
    check("W9 not applicable when the unwarmed arms are missing", verdict({"c2t2000-warm": good, "c2t500-warm": good}, {})[0] == "na")
    row = {"tier_taskKinds": "1;2;1", "tier_taskStartNs": "10;200;400", "tier_taskEndNs": "20;250;450", "loop_t0_ns": 300}
    r2 = only_loop_tasks(row)
    check("W10 the task log is cut to the tasks that end at or after the loop start", r2["tier_taskKinds"] == "1" and r2["tier_taskStartNs"] == "400" and r2["tier_taskEndNs"] == "450", r2)
    check("W11 only_loop_tasks does not change the row it was given", row["tier_taskKinds"] == "1;2;1")
    good_row = {"warm_turns": 150, "warm_inserts": 3000, "warm_queries": 600, "loop_start_size": 103000, "final_size": 109000}
    check("W12 a correct warm row has no problem; a wrong size, a wrong count and a missing column each give one", warm_problems(good_row) == [] and len(warm_problems(dict(good_row, final_size=108000))) == 1 and len(warm_problems(dict(good_row, warm_inserts=2980))) == 1 and len(warm_problems({})) == 4, warm_problems({}))
    base = {s[0]: s for s in P.arms("sift128")}
    check("W13 the four warmed arms map to arms of tier-p99 and the warm spec drops only the segment expectation", all(u in base for _w, u in PAIRS) and "seg" not in warm_spec(base["c2t2000"], "c2t2000-warm")[4] and base["c2t2000"][4].get("seg") == 2 and warm_spec(base["c2t500"], "c2t500-warm")[2] == base["c2t500"][2])
    d = tempfile.mkdtemp(prefix="warmselftest-")
    out = os.path.join(d, "r.md")
    code = report("sift128", d, 200_000, out)  # no results file in the temp dir: every arm is 'not run', the verdict is na, and the report is written
    txt = open(out, encoding="utf-8").read()
    check("W14 an empty results directory gives a report with the verdict na and no exception", code == 0 and "- verdict: na" in txt and txt.count("not run") >= 8, txt[-300:])
    print("SELFTEST %s %d of %d" % ("OK" if all(ok) else "FAILED", sum(ok), len(ok)))
    return 0 if all(ok) else 1


def check_suite(path, ds):
    txt = open(path, encoding="utf-8").read()
    ok = []
    m = re.search(r"^  tier-p99-warm\)\n(.*?)^  tier-layout\)", txt, re.M | re.S)
    ok.append(m is not None)
    if m is None:
        print("suite.sh has no group tier-p99-warm before tier-layout")
    else:
        g = m.group(1)
        for wname, _u in PAIRS:
            ok.append(re.search(r"^\s*warmarm %s " % re.escape(wname), g, re.M) is not None)
            if not ok[-1]:
                print("suite.sh has no warmarm line for " + wname)
        for need in ("export OWNVEC_TAG=%s\n" % TAG_W, "--warmTurns \"$WARM\"", "WARM=${P99_WARM_TURNS:-%d}" % WARM_TURNS, "REPS=${P99_REPS:-5}", "--p99 1", "--insertsPerTurn 20", "--turns 300", "tier_p99_warm_report.py --dataset \"$ds\""):
            ok.append(need in g)
            if not ok[-1]:
                print("the group tier-p99-warm lacks: " + need.strip())
        ok.append(re.search(r"^\s*p99arm ", g, re.M) is None)  # tier_p99_report.py --check counts the p99arm lines of the group tier-p99
    print("tier-p99 intact (p99arm lines, throttles): ", end="")
    ok.append(P.check_suite(path, ds) == 0)
    print("CHECK-WARM %s" % ("OK" if all(ok) else "FAILED"))
    return 0 if all(ok) else 1


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--dataset")
    ap.add_argument("--out")
    ap.add_argument("--results", default=P.RESULTS)
    ap.add_argument("--eps-us", type=float, default=200.0)
    ap.add_argument("--selftest", action="store_true")
    ap.add_argument("--check")
    a = ap.parse_args()
    if a.selftest:
        return selftest()
    if a.check:
        return check_suite(a.check, a.dataset)
    if not a.dataset:
        ap.error("--dataset is required")
    return report(a.dataset, a.results, int(a.eps_us * 1000), a.out)


if __name__ == "__main__":
    sys.exit(main())
