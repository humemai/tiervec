#!/usr/bin/env python3
"""filter_report.py (2026-11-08, fix9): reads results/filter.jsonl (rows tagged own-vector-20261107-fix9) and prints markdown. Every figure comes from the rows, none is typed.

  filter_report.py --dataset D [--n 100000] [--out FILE]   the verdicts of the rules T26 to T29 (README, "Filter pushdown rules: T26 to T29") and the table recall, p50, p99, path per index x pattern x selectivity x ef
  filter_report.py --selftest                              synthetic rows through every verdict (no Java, no result file)
  filter_report.py --check suite.sh                        asserts that the arm strings of this script are the ones the filter group of suite.sh passes (no Java, no rows)

Path signal (see FilterBench.java): calls_p50_frac is the median number of predicate calls per query over n; for graph and tier rows fallback_any_share is the share of counted queries whose call count is above the bound of a
walk that never fell back (sum over segments of max(50 ef, rows / 20) + 70, plus the tail rows), so a share above 0 means at least one segment ran its exact scan. A tier row cannot say HOW MANY segments fell back.
A row is VOID when its tier_failures is not 0, or its tier_segments is outside the layout its arm intends (cap 1: one segment; default: 1 to 8). VOID rows are shown and left out of T27 to T29 (T26 counts every row).
All figures are n=1 per cell (one process, one draw of each allow set) until repeated (DECISIONS #240); the report lists the cells where two paths are within 1.3x, which would need repeats.
"""
import argparse
import json
import os
import re
import sys

RESULTS = os.environ.get("OWNVEC_RESULTS", "~/build-scratch/own-vector-20261107/results")
TAG = "own-vector-20261107-fix9"
CAP1 = "maxSegments=1,mergeFan=2,mergeRatePerSec=0"  # keep equal to the cap-1 arm of the filter group of suite.sh (--check asserts it)
# (label, index, ctor, kind): kind graph = walk with an exact-scan fallback; exact = flat scan; ivf = probe lists until enough qualify
ARMS = [
    ("graph (live)", "graph", "", "graph"),
    ("graph (sealed)", "graph", "sealed=true", "graph"),
    ("tier default", "tier", "", "graph"),
    ("tier cap 1", "tier", CAP1, "graph"),
    ("flat exact", "flat", "quant=NONE", "exact"),
    ("ivf", "ivf", "", "ivf"),
]
PATTERNS = ("random", "range", "clustered")
SELS = (0.5, 0.1, 0.01, 0.001)
EF_GRAPH = (50, 100, 200)
NPROBE = (16, 32, 64, 128)
LOW_SEL = 0.011
T26_EXACT = 0.9995
T27_DROP = 0.02
T28_RATIO = 3.0
BEST_RECALL = 0.95
NEAR = 1.3
ENGINE = ((0.2, "exact path (prefilterMaxSelectivity)"), (0.05, "PQ path (prefilterApproximateMaxSelectivity)"))
LABEL = {(a[1], a[2]): a[0] for a in ARMS}
KIND = {a[0]: a[3] for a in ARMS}
ARM = {a[0]: a for a in ARMS}


def efs_of(arm):
    return (0,) if arm[3] == "exact" else NPROBE if arm[3] == "ivf" else EF_GRAPH


def key(index, ctor, pattern, sel, ef):
    return (index, ctor, pattern, round(float(sel), 6), int(ef))


def load(path, dataset, n):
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
            if r.get("cmd") != "filter" or r.get("dataset") != dataset or r.get("n") != n or r.get("harness") != TAG:
                continue
            if r.get("recall10") is None or r.get("p50_us") is None or r.get("pattern") is None:
                continue
            k = key(r["index"], r["ctor"], r["pattern"], r["sel"], r["sweep_val"])
            if k not in best or r.get("ts", "") >= best[k].get("ts", ""):
                best[k] = r
    return best


def get(rows, arm, pattern, sel, ef):
    return rows.get(key(arm[1], arm[2], pattern, sel, ef))


def f(x, d=1):
    return "n/a" if x is None else f"{x:.{d}f}"


def valid(label, r):
    if r.get("tier_failures") not in (0, None):
        return False
    if label == "tier cap 1":
        return r.get("tier_segments") == 1
    if label == "tier default":
        return r.get("tier_segments") is not None and 1 <= r["tier_segments"] <= 8
    return True


def path(label, r):
    if r["pattern"] in ("none",):
        return "unfiltered"
    kind = KIND[label]
    c50 = r.get("calls_p50_frac")
    fs = r.get("fallback_any_share")
    if kind == "exact":
        return "scan (every id tested)"
    if kind == "ivf":
        return "probe, " + (f"{100 * c50:.1f}% of ids scanned" if c50 is not None else "scan share n/a")
    if fs is None:
        return "n/a"
    if fs >= 0.9:
        return "scan"
    if fs <= 0.1:
        return "walk"
    return f"mixed ({100 * fs:.0f}% of queries scanned)"


def is_scan(label, r):
    kind = KIND[label]
    if kind == "exact":
        return True
    if kind == "ivf":
        return (r.get("calls_p50_frac") or 0.0) >= 0.9
    return (r.get("fallback_any_share") or 0.0) >= 0.5


def cells(rows):
    for arm in ARMS:
        for pat in ("none", "all") + PATTERNS:
            for sel in ((1.0,) if pat in ("none", "all") else SELS):
                for ef in efs_of(arm):
                    r = get(rows, arm, pat, sel, ef)
                    if r is not None:
                        yield arm, pat, sel, ef, r


def t26(rows):
    bad, exact_bad, fb_bad, n_exact, n_fb, n_all = [], [], [], 0, 0, 0
    for (index, ctor, pat, sel, ef), r in sorted(rows.items(), key=lambda kv: str(kv[0])):
        label = LABEL.get((index, ctor))
        if label is None:
            continue
        n_all += 1
        if r.get("violations") or r.get("duplicates") or r.get("exceptions"):
            bad.append(f"{label} {pat} s={sel} ef={ef}: violations {r.get('violations')}, duplicates {r.get('duplicates')}, exceptions {r.get('exceptions')} {r.get('first_exception', '')}")
        if pat == "none":
            continue
        if KIND[label] == "exact":
            n_exact += 1
            if r["recall10"] < T26_EXACT:
                exact_bad.append(f"{label} {pat} s={sel}: recall {r['recall10']:.4f}")
        elif label in ("graph (live)", "graph (sealed)") and (r.get("fallback_any_share") or 0.0) >= 0.999:
            n_fb += 1
            if r["recall10"] < T26_EXACT:
                fb_bad.append(f"{label} {pat} s={sel} ef={ef}: every query ran the exact scan, recall {r['recall10']:.4f}")
    if n_all == 0:
        return "n/a", ["- no rows"]
    ok = not (bad or exact_bad or fb_bad)
    out = [f"- rows read: {n_all}; rows with an id outside the allowed set, a duplicate or an exception: {len(bad)}",
           f"- exact path (flat scan), recall at least {T26_EXACT} in every filtered cell: {n_exact - len(exact_bad)} of {n_exact}",
           f"- graph and sealed graph cells where every counted query ran the exact scan, recall at least {T26_EXACT}: {n_fb - len(fb_bad)} of {n_fb}"]
    out += [f"  - {x}" for x in bad + exact_bad + fb_bad]
    return ("holds" if ok else "FAILS"), out


def t27(rows):
    out = ["| arm | pattern | ef | unfiltered recall | recall at s=0.5 | recall at s=0.1 | drop at 0.5 | drop at 0.1 | holds |", "|---|---|---|---|---|---|---|---|---|"]
    st = []
    for arm in ARMS:
        if arm[3] != "graph":
            continue
        for pat in PATTERNS:
            for ef in EF_GRAPH:
                b, r5, r1 = get(rows, arm, "none", 1.0, ef), get(rows, arm, pat, 0.5, ef), get(rows, arm, pat, 0.1, ef)
                if b is None or r5 is None or r1 is None:
                    continue
                d5, d1 = b["recall10"] - r5["recall10"], b["recall10"] - r1["recall10"]
                ok = valid(arm[0], b) and valid(arm[0], r5) and valid(arm[0], r1)
                holds = d5 <= T27_DROP and d1 <= T27_DROP
                if ok:
                    st.append(holds)
                out.append(f"| {arm[0]} | {pat} | {ef} | {b['recall10']:.4f} | {r5['recall10']:.4f} | {r1['recall10']:.4f} | {d5:+.4f} | {d1:+.4f} | {('holds' if holds else 'FAILS') if ok else 'VOID'} |")
    status = "n/a" if not st else "holds" if all(st) else "FAILS"
    out += ["", "Low selectivity (descriptive, no bar): what the walk or its fallback does and what it costs against the exact scan in the same cell", "",
            "| arm | pattern | s | ef | path | recall10 | p50 us | flat exact p50 us, same cell | p50 over flat |", "|---|---|---|---|---|---|---|---|---|"]
    for arm in ARMS:
        if arm[3] != "graph":
            continue
        for pat in PATTERNS:
            for sel in SELS:
                if sel >= 0.1:
                    continue
                fl = get(rows, ARM["flat exact"], pat, sel, 0)
                for ef in EF_GRAPH:
                    r = get(rows, arm, pat, sel, ef)
                    if r is None:
                        continue
                    fp = fl["p50_us"] if fl else None
                    out.append(f"| {arm[0]} | {pat} | {sel} | {ef} | {path(arm[0], r)} | {r['recall10']:.4f} | {r['p50_us']:.1f} | {f(fp)} | {f(r['p50_us'] / fp if fp else None, 2)} |")
    return status, out


def t28(rows, n):
    out = ["| arm | pattern | ef | unfiltered p50 us | p50 us at s=0.01 | ratio | path | exact scan p50 us (when the index scanned) | holds |", "|---|---|---|---|---|---|---|---|---|"]
    st = []
    for arm in ARMS:
        if arm[3] != "graph":
            continue
        for pat in PATTERNS:
            for ef in EF_GRAPH:
                b, r = get(rows, arm, "none", 1.0, ef), get(rows, arm, pat, 0.01, ef)
                if b is None or r is None:
                    continue
                ratio = r["p50_us"] / b["p50_us"] if b["p50_us"] else None
                scan = is_scan(arm[0], r)
                holds = (ratio is not None and ratio <= T28_RATIO) or scan
                ok = valid(arm[0], b) and valid(arm[0], r)
                if ok:
                    st.append(holds)
                out.append(f"| {arm[0]} | {pat} | {ef} | {b['p50_us']:.1f} | {r['p50_us']:.1f} | {f(ratio, 2)} | {path(arm[0], r)} | {f(r['p50_us']) if scan else ''} | {('holds' if holds else 'FAILS') if ok else 'VOID'} |")
    status = "n/a" if not st else "holds" if all(st) else "FAILS"
    out += ["", "Break-even model (computed from the rows, not measured): scanning only the allowed ids costs the flat exact scan's time per id; the unfiltered graph search at the same ef costs its p50;"
            " enumerating the allowed set wins below A* = graph p50 / (flat exact p50 / n) ids, s* = A* / n. The notes' break-even (build-cost note) is about 4000 ids on sift128 and 4900 on dbpedia768.", ""]
    fl = get(rows, ARM["flat exact"], "none", 1.0, 0)
    if fl is None:
        out.append("- no flat exact baseline row: the model cannot be computed")
    else:
        per = fl["p50_us"] * 1000.0 / n
        out.append(f"- flat exact unfiltered p50 {fl['p50_us']:.1f} us over n = {n}: {per:.1f} ns per id")
        for arm in ARMS:
            if arm[3] != "graph":
                continue
            for ef in EF_GRAPH:
                b = get(rows, arm, "none", 1.0, ef)
                if b is None:
                    continue
                a_star = b["p50_us"] * 1000.0 / per
                out.append(f"- {arm[0]}, ef {ef}: unfiltered p50 {b['p50_us']:.1f} us, A* = {a_star:.0f} ids, s* = {a_star / n:.4f}")
    return status, out


def t29(rows):
    out = ["| pattern | s | best arm (recall at least 0.95) | ef or nprobe | recall10 | p50 us | path | runner-up (arm, p50 us) | within 1.3x |", "|---|---|---|---|---|---|---|---|---|"]
    scan_best = {p: [] for p in PATTERNS}
    walk_best = {p: [] for p in PATTERNS}
    near = []
    for pat in PATTERNS:
        for sel in SELS:
            cand = []
            for arm, p, s, ef, r in cells(rows):
                if p != pat or abs(s - sel) > 1e-9 or r["recall10"] < BEST_RECALL or not valid(arm[0], r):
                    continue
                cand.append((r["p50_us"], arm[0], ef, r))
            cand.sort(key=lambda x: x[0])
            if not cand:
                out.append(f"| {pat} | {sel} | none reaches 0.95 | | | | | | |")
                continue
            p50, label, ef, r = cand[0]
            other = next(((c[1], c[0]) for c in cand[1:] if c[1] != label), None)
            close = other is not None and other[1] / p50 <= NEAR
            if close:
                near.append(f"{pat} s={sel}: {label} {p50:.1f} us against {other[0]} {other[1]:.1f} us")
            (scan_best if is_scan(label, r) else walk_best)[pat].append(sel)
            out.append(f"| {pat} | {sel} | {label} | {ef} | {r['recall10']:.4f} | {p50:.1f} | {path(label, r)} | {f'{other[0]}, {other[1]:.1f}' if other else ''} | {'yes' if close else 'no'} |")
    out += ["", "Crossover per pattern (the largest s where the best path is a scan, and the smallest s above it where the best path is a walk), against the engine's two thresholds "
            + "; ".join(f"{t} ({w})" for t, w in ENGINE) + ":", ""]
    for pat in PATTERNS:
        sc, wk = sorted(scan_best[pat]), sorted(walk_best[pat])
        if not sc and not wk:
            out.append(f"- {pat}: no cell reaches recall {BEST_RECALL}")
        elif not sc:
            out.append(f"- {pat}: the best path is a graph walk in every cell of the grid (s {min(wk)} to {max(wk)}); no crossover inside it")
        elif not wk:
            out.append(f"- {pat}: the best path is a scan in every cell of the grid (s {min(sc)} to {max(sc)}); no crossover inside it")
        else:
            above = [s for s in wk if s > max(sc)]
            out.append(f"- {pat}: scan is best up to s = {max(sc)}" + (f", a walk from s = {min(above)}" if above else "") + ("" if not [s for s in wk if s < max(sc)] else " (walk also best at a smaller s: not monotone)"))
    return near, out


def report(rows, dataset, n):
    out = [f"## Filter pushdown, {dataset} n={n} (rows tagged {TAG}; n=1 per cell)", ""]
    out += ["| arm | pattern | s | allowed | ef or nprobe | recall10 | p50 us | p99 us | calls over n (p50) | path | violations | passes | valid |", "|---|---|---|---|---|---|---|---|---|---|---|---|---|"]
    void = 0
    for arm, pat, sel, ef, r in cells(rows):
        ok = valid(arm[0], r)
        void += 0 if ok else 1
        out.append(f"| {arm[0]} | {pat} | {sel} | {r.get('allowed')} | {ef} | {r['recall10']:.4f} | {r['p50_us']:.1f} | {f(r.get('p99_us'))} | {f(r.get('calls_p50_frac'), 3)} | {path(arm[0], r)} | {r.get('violations')} | {r.get('passes')} | {'yes' if ok else 'VOID'} |")
    missing = [a[0] for a in ARMS if not any(get(rows, a, "none", 1.0, ef) is not None for ef in efs_of(a))]
    if missing:
        out += ["", "- arms with no unfiltered baseline row: " + "; ".join(missing)]
    out += ["", f"VOID rows: {void}", ""]
    s26, l26 = t26(rows)
    out += [f"### T26 correctness: {s26}", ""] + l26 + [""]
    s27, l27 = t27(rows)
    out += [f"### T27 recall of the filtered graph search at s >= 0.1 within {T27_DROP} of the unfiltered recall at the same ef: {s27}", ""] + l27 + [""]
    s28, l28 = t28(rows, n)
    out += [f"### T28 p50 at s = 0.01 at most {T28_RATIO}x the unfiltered p50, or the index switched to its exact scan: {s28}", ""] + l28 + [""]
    near, l29 = t29(rows)
    out += ["### T29 the crossover at which our best path changes (descriptive)", ""] + l29 + [""]
    out += ["Cells where the best path and the runner-up are within 1.3x (a claim in either direction needs 3 or more runs per arm, DECISIONS #240): " + ("none" if not near else ""), ""]
    out += [f"- {x}" for x in near]
    out += ["", "What this does not show: the predicate is a bit-set lookup (cheaper than the engine's RID unpacking and location lookup), so absolute latencies understate the engine's; ids are insertion order, so a range is a time window",
            "only if the dataset order is time order (it is not: dataset rows are in file order); one draw of each allow set per pattern and selectivity (one random permutation, one range start, one centroid); no deletes, no inserts, no tail;",
            "no comparison with the engine's own index; cells timed over one pass (passes column) have a p99 from 1000 samples."]
    return "\n".join(out) + "\n", (s26, s27, s28)


# ---------------------------------------------------------------------------------------------- selftest and check


def fake(arm, pat, sel, ef, n, recall=None, p50=100.0, fs=0.0, viol=0):
    label, index, ctor, kind = arm
    recall = (1.0 if kind == "exact" else 0.99) if recall is None else recall
    r = {"cmd": "filter", "index": index, "ctor": ctor, "dataset": "ds", "n": n, "harness": TAG, "pattern": pat, "sel": sel, "allowed": int(sel * n), "sweep_val": ef, "recall10": recall, "p50_us": p50,
         "p99_us": 2 * p50, "calls_p50_frac": 1.0 if kind == "exact" else 0.05, "fallback_any_share": fs if kind == "graph" else None, "violations": viol, "duplicates": 0, "exceptions": 0,
         "passes": 3, "ts": "2026-11-08T00:00:00Z"}
    if index == "tier":
        r["tier_segments"] = 1 if label == "tier cap 1" else 6
        r["tier_failures"] = 0
    return r


def fake_rows(n):
    rows = {}
    for arm in ARMS:
        for ef in efs_of(arm):
            rows[key(arm[1], arm[2], "none", 1.0, ef)] = fake(arm, "none", 1.0, ef, n, p50=3000.0 if arm[3] == "exact" else 100.0)
            rows[key(arm[1], arm[2], "all", 1.0, ef)] = fake(arm, "all", 1.0, ef, n, p50=3000.0 if arm[3] == "exact" else 110.0)
            for pat in PATTERNS:
                for sel in SELS:
                    if arm[3] == "graph" and ef == 200 and sel > LOW_SEL:
                        continue
                    low = sel < 0.1
                    rec = 1.0 if (arm[3] == "exact" or (low and arm[3] == "graph")) else 0.99
                    p50 = 3000.0 if arm[3] == "exact" else (5000.0 if low and arm[3] == "graph" else (4000.0 if low else 150.0))
                    rows[key(arm[1], arm[2], pat, sel, ef)] = fake(arm, pat, sel, ef, n, recall=rec, p50=p50, fs=1.0 if low else 0.0)
    return rows


def selftest():
    n = 1000
    rows = fake_rows(n)
    text, (s26, s27, s28) = report(rows, "ds", n)
    assert (s26, s27, s28) == ("holds", "holds", "holds"), (s26, s27, s28)
    assert "### T29" in text and "scan is best up to s = 0.01" in text, text[-1500:]
    assert path("graph (live)", {"pattern": "random", "fallback_any_share": 0.0}) == "walk"
    assert path("graph (live)", {"pattern": "random", "fallback_any_share": 1.0}) == "scan"
    assert path("graph (live)", {"pattern": "random", "fallback_any_share": 0.5}).startswith("mixed")
    bad = dict(rows)
    k = key("graph", "", "random", 0.5, 50)
    bad[k] = dict(bad[k], violations=1)
    assert t26(bad)[0] == "FAILS"
    bad = dict(rows)
    k = key("graph", "", "clustered", 0.1, 100)
    bad[k] = dict(bad[k], recall10=0.5)
    assert t27(bad)[0] == "FAILS"
    bad = dict(rows)
    k = key("flat", "quant=NONE", "range", 0.01, 0)
    bad[k] = dict(bad[k], recall10=0.9)
    assert t26(bad)[0] == "FAILS"
    bad = dict(rows)
    k = key("graph", "", "random", 0.01, 100)
    bad[k] = dict(bad[k], p50_us=100000.0, fallback_any_share=0.0)  # slow and not a scan
    assert t28(bad, n)[0] == "FAILS"
    void = dict(rows)
    k = key("tier", CAP1, "random", 0.5, 50)
    void[k] = dict(void[k], tier_segments=3, recall10=0.1)  # a cap-1 row with 3 segments is VOID, left out of T27
    assert t27(void)[0] == "holds"
    print("selftest OK")


def check(suite_path):
    txt = open(suite_path, encoding="utf-8").read()
    m = re.search(r"\n  filter\)\n(.*?)(?=\n  [a-z0-9|-]+\)\n)", txt, re.S)
    assert m, "no filter) group in " + suite_path
    block = m.group(1)
    assert f"OWNVEC_TAG={TAG}" in block, "tag " + TAG + " not exported by the filter group"
    assert "filter_report.py" in block, "the filter group does not call filter_report.py"
    lines = [ln for ln in block.splitlines() if "--index " in ln]
    for label, index, ctor, kind in ARMS:
        hit = [ln for ln in lines if f"--index {index} " in ln + " " and ((ctor in ln) if ctor else ("--ctor" not in ln))]
        assert len(hit) == 1, f"arm {label}: {len(hit)} lines match --index {index} ctor {ctor!r}"
        if kind == "exact":
            assert "--skey none" in hit[0], "flat arm must use --skey none"
        elif kind == "ivf":
            assert "--skey nprobe" in hit[0] and ":".join(str(x) for x in NPROBE) in hit[0], "ivf arm must sweep nprobe " + ":".join(str(x) for x in NPROBE)
        else:
            assert "--skey efSearch" in hit[0] and ":".join(str(x) for x in EF_GRAPH[:2]) in hit[0] and f"--efLow {EF_GRAPH[2]}" in hit[0], f"arm {label}: efs {EF_GRAPH}"
    assert len(lines) == len(ARMS), f"{len(lines)} run lines for {len(ARMS)} arms"
    print("check OK: the filter group of suite.sh passes the arm strings of this script")


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--dataset")
    ap.add_argument("--n", type=int, default=100000)
    ap.add_argument("--out")
    ap.add_argument("--selftest", action="store_true")
    ap.add_argument("--check")
    a = ap.parse_args()
    if a.selftest:
        selftest()
        return 0
    if a.check:
        check(a.check)
        return 0
    if not a.dataset:
        ap.error("--dataset is required")
    rows = load(os.path.join(RESULTS, "filter.jsonl"), a.dataset, a.n)
    if not rows:
        print(f"no rows for {a.dataset} n={a.n} tagged {TAG} in {RESULTS}/filter.jsonl", file=sys.stderr)
        return 2
    text, _ = report(rows, a.dataset, a.n)
    if a.out:
        os.makedirs(os.path.dirname(os.path.abspath(a.out)), exist_ok=True)
        with open(a.out, "w", encoding="utf-8") as fh:
            fh.write(text)
    print(text)
    return 0


if __name__ == "__main__":
    sys.exit(main())
