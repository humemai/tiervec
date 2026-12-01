"""The tables of #283 from the run files of CompactorMerges: the in-degree of the rows of INSERT and REBUILD merges, which rows a self search
at ef 10 loses, and the bars of the rule (https://github.com/humemai/tiervec/issues/283#issuecomment-7282163654).

    uv run --no-project python results/283/report.py results/283 > results/283/analysis.txt

Each folder under the argument that holds runs/*.txt is one shape. The INSERT control is release.tier-insert.c20.txt, REBUILD is
release.tier-rebuild.c20.txt; every other tiervec arm in the folder is judged against them by the bars of step 2.
"""

import re
import sys
from pathlib import Path

BUCKETS = [(0, 2), (3, 4), (5, 8), (9, 16), (17, 24), (25, 32), (33, 10**9)]
LATE = range(6, 11)  # checkpoints 6 to 10
LOW = 4  # in-degree at most 4 is low


def kv(line):
    return dict(re.findall(r"(\w+)=(\S+)", line))


def load(path):
    gens, indeg, selfhist, lost, repair, recip = {}, {}, {}, [], {}, {}
    status = None
    for line in path.read_text().splitlines():
        if line.startswith("REPAIR "):
            d = {k: int(v) for k, v in kv(line).items()}
            repair[d["g"]] = d
        elif line.startswith("RECIP "):
            d = {k: int(v) for k, v in kv(line).items()}
            recip[d["g"]] = d
        elif line.startswith("GEN "):
            d = kv(line)
            gens[int(d["g"])] = d
        elif line.startswith(("INDEG ", "SELFHIST ")):
            d = kv(line)
            h = [int(x) for x in d["hist"].split(",")]
            (indeg if line.startswith("INDEG") else selfhist)[(int(d["g"]), int(d["from"]))] = h
        elif line.startswith("SELFLOST "):
            lost.append({k: int(v) for k, v in kv(line).items()})
        elif line.startswith("SUMMARY "):
            status = kv(line)["status"]
    return {"gens": gens, "indeg": indeg, "selfhist": selfhist, "lost": lost, "repair": repair, "recip": recip, "status": status, "name": path.name}


def bucket(d):
    for i, (lo, hi) in enumerate(BUCKETS):
        if lo <= d <= hi:
            return i
    raise ValueError(d)


def merged_hist(hists, g):
    """the histogram of checkpoint g over all generations that added rows"""
    out = None
    for (gg, _), h in hists.items():
        if gg != g:
            continue
        out = h[:] if out is None else [a + b for a, b in zip(out, h)]
    return out or []


def bucket_counts(h):
    c = [0] * len(BUCKETS)
    for d, n in enumerate(h):
        c[bucket(d)] += n
    return c


def low_share(h):
    n = sum(h)
    return sum(h[: LOW + 1]) / n if n else 0.0


def mean(h):
    n = sum(h)
    return sum(d * x for d, x in enumerate(h)) / n if n else 0.0


def late_rates(run):
    """sampled and lost rows per in-degree bucket, summed over checkpoints 6 to 10"""
    sampled = [0] * len(BUCKETS)
    lostb = [0] * len(BUCKETS)
    for g in LATE:
        for i, x in enumerate(bucket_counts(merged_hist(run["selfhist"], g))):
            sampled[i] += x
    for r in run["lost"]:
        if r["g"] in LATE:
            lostb[bucket(r["indeg"])] += 1
    return sampled, lostb


def late_lost(run):
    return sum(int(run["gens"][g]["selfLost"]) for g in LATE)


def shape_report(title, paths):
    runs = {p.name: load(p) for p in paths}
    ins = runs.get("release.tier-insert.c20.txt")
    reb = runs.get("release.tier-rebuild.c20.txt")
    print(f"## {title}\n")
    for name, run in runs.items():
        bad = sum(int(d["bad"]) for d in run["gens"].values())
        unreached = max(int(d["unreached"]) for d in run["gens"].values())
        print(f"{name}: status={run['status']} checkpoints={len(run['gens'])} bad={bad} unreachedMax={unreached}")
    print()
    print("Per checkpoint: selfLost, live rows with in-degree <= 4 (share), mean in-degree, the same for rows added by merges (from >= 1)")
    for name, run in runs.items():
        print(f"\n{name}")
        print("g  selfLost  low4Share  meanIn  addedRows  addedLow4Share  addedMeanIn  baseRows  baseLow4Share  baseMeanIn  recallEf10  recallEf20  recallEf100  searchFullPerQuery  mergeFull")
        for g, d in sorted(run["gens"].items()):
            all_h = merged_hist(run["indeg"], g)
            add_h = None
            for (gg, f), h in run["indeg"].items():
                if gg == g and f >= 1:
                    add_h = h[:] if add_h is None else [a + b for a, b in zip(add_h, h)]
            add_h = add_h or [0]
            base_h = run["indeg"].get((g, 0), [0])
            print(f"{g:<2} {d['selfLost']:>8}  {low_share(all_h):.5f}    {mean(all_h):6.2f}  {sum(add_h):>9}  {low_share(add_h):.5f}         {mean(add_h):6.2f}"
                  f"       {sum(base_h):>8}  {low_share(base_h):.5f}        {mean(base_h):6.2f}      {d['recall']}     {d['recallEf20']}     {d['recallEf100']}"
                  f"      {d['searchFullPerQuery']:>10}  {d.get('mergeFull', '-')}")
    print()
    print("Lost rows of checkpoints 6 to 10: per in-degree bucket, sampled rows, lost rows, lost rate")
    for name, run in runs.items():
        sampled, lostb = late_rates(run)
        print(f"\n{name}  late selfLost={late_lost(run)} (SELFLOST lines {sum(lostb)})")
        for (lo, hi), s, x in zip(BUCKETS, sampled, lostb):
            print(f"  in-degree {lo}-{hi if hi < 10**9 else 'up'}: sampled={s} lost={x} rate={x / s if s else float('nan'):.5f}")
        lr = [r for r in run["lost"] if r["g"] in LATE]
        if lr:
            n = len(lr)
            print(f"  lost rows added by a merge (from >= 1): {sum(r['from'] >= 1 for r in lr)} of {n}; level 0: {sum(r['level'] == 0 for r in lr)}; found at ef 20: {sum(r['ef20'] for r in lr)}; at ef 100: {sum(r['ef100'] for r in lr)}")
        pop = sum(sampled)
        added = sum(sum(h) for (g, f), h in run["selfhist"].items() if g in LATE and f >= 1)
        print(f"  self-searched rows added by a merge: {added} of {pop}")
    if ins and reb:
        print("\nStep 1, explained by low in-degree (rule on #283)")
        si, li = late_rates(ins)
        sr, _ = late_rates(reb)
        n_r = sum(sr)
        exp = sum((li[i] / si[i] if si[i] else 0.0) * sr[i] for i in range(len(BUCKETS)))
        lost_i, lost_r = late_lost(ins), late_lost(reb)
        half = lost_r + 0.5 * (lost_i - lost_r)
        low_s, low_l = sum(si[:2]), sum(li[:2])
        hi_s, hi_l = sum(si[2:]), sum(li[2:])
        r_low = low_l / low_s if low_s else float("nan")
        r_hi = hi_l / hi_s if hi_s else float("nan")
        print(f"  INSERT lost {lost_i}, REBUILD lost {lost_r}, excess {lost_i - lost_r}")
        print(f"  expected INSERT lost at REBUILD's in-degree shares: {exp:.1f} (REBUILD sampled {n_r}); bar: at most {half:.1f}: {'holds' if exp <= half else 'fails'}")
        print(f"  INSERT lost rate, in-degree <= 4: {r_low:.5f} ({low_l}/{low_s}); above 4: {r_hi:.5f} ({hi_l}/{hi_s}); ratio {r_low / r_hi if r_hi else float('nan'):.2f}; bar 3: {'holds' if r_hi and r_low >= 3 * r_hi else 'fails'}")
    if ins and reb:
        for name, run in runs.items():
            if name in (ins["name"], reb["name"]) or "tier-" not in name:
                continue
            print(f"\nStep 2 bars, {name} against the INSERT control and REBUILD")
            mv = sum(int(run["gens"][g]["selfLost"]) for g in LATE) / len(LATE)
            mi = late_lost(ins) / len(LATE)
            mr = late_lost(reb) / len(LATE)
            print(f"  1 self search: late mean {mv:.1f}, INSERT {mi:.1f}, REBUILD {mr:.1f}, bound {mr + 0.5 * (mi - mr):.1f}: {'holds' if mv <= mr + 0.5 * (mi - mr) else 'fails'}")
            worst = min(float(run["gens"][g][key]) - float(ins["gens"][g][key]) for g in run["gens"] for key in ("recall", "recallEf20", "recallEf100"))
            print(f"  2 recall: largest drop below INSERT at any checkpoint and ef {-worst:.5f}, bound 0.005: {'holds' if worst >= -0.005 else 'fails'}")
            wv = sum(int(run["gens"][g]["mergeFull"]) for g in run["gens"] if g > 0)
            wi = sum(int(ins["gens"][g]["mergeFull"]) for g in ins["gens"] if g > 0)
            print(f"  3 merge work: {wv} / INSERT {wi} = {wv / wi:.3f}, bound 1.25: {'holds' if wv <= 1.25 * wi else 'fails'}")
            sv = sum(float(run["gens"][g]["searchFullPerQuery"]) for g in LATE) / len(LATE)
            si2 = sum(float(ins["gens"][g]["searchFullPerQuery"]) for g in LATE) / len(LATE)
            print(f"  4 search work: {sv:.1f} / INSERT {si2:.1f} = {sv / si2:.3f}, bound 1.1: {'holds' if sv <= 1.1 * si2 else 'fails'}")
            ok = run["status"] == "OK" and all(int(d["unreached"]) == 0 and int(d["bad"]) == 0 for d in run["gens"].values())
            print(f"  5 no unreached row, no bad answer, status OK: {'holds' if ok else 'fails'}")
    for name, run in runs.items():
        if not run["repair"]:
            continue
        print(f"\nRepair of the tombstones on layer 0, per merge (S29 counters): {name}")
        tg = any("target" in r for r in run["repair"].values())
        rp = any("replaced" in r for r in run["repair"].values())  # the fields replaced= and dropped= came with S31
        print("g   lists      before     dead       candidates  kept       orphans  livePerListBefore  candidatesPerList  keptPerList"
              + ("  target     targetPerList" if tg else "") + ("  replaced   dropped" if rp else ""))
        for g, r in sorted(run["repair"].items()):
            n = r["lists"]
            print(f"{g:<3} {n:<10} {r['before']:<10} {r['dead']:<10} {r['candidates']:<11} {r['kept']:<10} {r['orphans']:<8} "
                  f"{(r['before'] - r['dead']) / n if n else 0:<18.2f} {r['candidates'] / n if n else 0:<18.2f} {r['kept'] / n if n else 0:<12.2f}"
                  .rstrip() + (f"  {r.get('target', 0):<10} {r.get('target', 0) / n if n else 0:.2f}" if tg else "")
                  + (f"  {r.get('replaced', 0):<10} {r.get('dropped', 0)}" if rp else ""))
    for name, run in runs.items():
        if not run["recip"]:
            continue
        print(f"\nLayer-0 edges whose reverse edge exists, per checkpoint (S31 counter): {name}")
        print("g   edges       reciprocal  share")
        for g, r in sorted(run["recip"].items()):
            print(f"{g:<3} {r['edges']:<11} {r['reciprocal']:<11} {r['reciprocal'] / r['edges'] if r['edges'] else 0:.4f}")
    print()


def share_at_least(h, lo):
    n = sum(h)
    return sum(h[lo:]) / n if n else 0.0


def markdown(root):
    """the tables of README.md, and the figures its text quotes as {{name}}"""
    shapes = [("synthetic-1m", "1M generated"), ("dbpedia-100k", "DBpedia 100k")]
    t1 = ["| Shape | Merge | Lost at checkpoint 0 | Lost at 10 | Mean lost, 6 to 10 | Mean degree at 10 | Rows with in-degree at most 4, at 10 | Rows with in-degree 33 or more, at 10 | Distances per search, 6 to 10 | Merge work, 10 merges |",
          "|---|---|---|---|---|---|---|---|---|---|"]
    t2 = ["| In-degree | " + " | ".join(f"{lab} `INSERT` | {lab} `REBUILD`" for _, lab in shapes) + " |", "|---|" + "---|" * 4]
    t3 = ["| Shape | Lost, `INSERT` | Lost, `REBUILD` | `INSERT` at `REBUILD`'s in-degree shares | Bound (half the excess) | Share of the excess the shares explain | Lost rate, in-degree at most 4 / above | Verdict |",
          "|---|---|---|---|---|---|---|---|"]
    t4 = ["| Shape | Merge | Lost rows, 6 to 10 | Added by a merge | Found at `ef` 20 | Found at `ef` 100 |", "|---|---|---|---|---|---|"]
    vals = {}
    rates = {}
    for folder, lab in shapes:
        runs = {a: load(root / folder / "runs" / f"release.tier-{a}.c20.txt") for a in ("insert", "rebuild")}
        for a, run in runs.items():
            gs = run["gens"]
            h10 = merged_hist(run["indeg"], 10)
            late_search = sum(float(gs[g]["searchFullPerQuery"]) for g in LATE) / len(LATE)
            work = sum(int(gs[g]["mergeFull"]) for g in gs if g > 0)
            vals[f"{folder}.{a}.search"] = late_search
            vals[f"{folder}.{a}.work"] = work
            t1.append(f"| {lab} | `{a.upper()}` | {gs[0]['selfLost']} | {gs[10]['selfLost']} | {late_lost(run) / len(LATE):.1f} | {mean(h10):.2f} | {low_share(h10):.4f} | {share_at_least(h10, 33):.4f} | {late_search:.1f} | {work:,} |")
            sampled, lostb = late_rates(run)
            rates[(folder, a)] = [f"{x / s:.4f} ({x}/{s:,})" if s else "none sampled" for s, x in zip(sampled, lostb)]
            lr = [r for r in run["lost"] if r["g"] in LATE]
            t4.append(f"| {lab} | `{a.upper()}` | {len(lr)} | {sum(r['from'] >= 1 for r in lr)} | {sum(r['ef20'] for r in lr)} | {sum(r['ef100'] for r in lr)} |")
        si, li = late_rates(runs["insert"])
        sr, _ = late_rates(runs["rebuild"])
        exp = sum((li[i] / si[i] if si[i] else 0.0) * sr[i] for i in range(len(BUCKETS)))
        lost_i, lost_r = late_lost(runs["insert"]), late_lost(runs["rebuild"])
        half = lost_r + 0.5 * (lost_i - lost_r)
        expl = (lost_i - exp) / (lost_i - lost_r)
        r_low = sum(li[:2]) / sum(si[:2])
        r_hi = sum(li[2:]) / sum(si[2:])
        vals[f"{folder}.explained"] = expl
        vals[f"{folder}.searchratio"] = vals[f"{folder}.insert.search"] / vals[f"{folder}.rebuild.search"]
        vals[f"{folder}.workratio"] = vals[f"{folder}.insert.work"] / vals[f"{folder}.rebuild.work"]
        t3.append(f"| {lab} | {lost_i} | {lost_r} | {exp:.1f} | {half:.1f} | {max(expl, 0):.2f} | {r_low:.4f} / {r_hi:.4f} ({r_low / r_hi:.1f}x) | {'explained' if exp <= half and r_low >= 3 * r_hi else 'not explained'} |")
    for i, (lo, hi) in enumerate(BUCKETS):
        t2.append(f"| {lo} to {hi} |" if hi < 10**9 else f"| {lo} or more |")
        t2[-1] += " " + " | ".join(rates[(f, a)][i] for f, _ in shapes for a in ("insert", "rebuild")) + " |"
    out = {"T1": "\n".join(t1), "T2": "\n".join(t2), "T3": "\n".join(t3), "T4": "\n".join(t4)}
    for k, v in vals.items():
        out[k] = f"{v:.2f}" if isinstance(v, float) else f"{v:,}"
    return out


# Screen S29 (rule: https://github.com/humemai/tiervec/issues/283#issuecomment-7288873675): the repair of an INSERT merge prunes like an insert.
# Its result files stay in the run folders of results/screen/; step 1 is the folder runs/ of each shape here.
S29_RUNS = {"synthetic-1m": ("46495528488", "cm-synthetic-1000000"), "dbpedia-100k": ("46491977591", "cm-dbpedia-100000")}
S29_ARMS = [("rebuild", "`REBUILD`"), ("insert", "`INSERT`"), ("insert-prune", "`INSERT`, pruning repair")]
# Screen S30 (rule: https://github.com/humemai/tiervec/issues/283#issuecomment-7291288938): the repair of an INSERT merge prunes like an insert
# at the length each list had before the merge and fills it up to that length. Its controls are compared with those of S29.
S30_RUNS = {"synthetic-1m": ("46513541772", "cm-synthetic-1000000"), "dbpedia-100k": ("46508851532", "cm-dbpedia-100000")}
S30_ARMS = [("rebuild", "`REBUILD`"), ("insert", "`INSERT`"), ("insert-keep", "`INSERT`, length-keeping repair")]
SHAPES = [("synthetic-1m", "1M generated"), ("dbpedia-100k", "DBpedia 100k")]


def screen_paths(root, folder, runs=S29_RUNS, arms=S29_ARMS):
    """{arm: path of its result file} of the run of a screen on a shape; an arm whose file is missing is left out"""
    run, prefix = runs[folder]
    out = {}
    for a, _ in arms:
        p = root.parent / "screen" / run / f"{prefix}-release.tier-{a}.c20" / f"release.tier-{a}.c20.txt"
        if p.is_file():
            out[a] = p
    return out


def s29_paths(root, folder):
    return screen_paths(root, folder, S29_RUNS, S29_ARMS)


def arm_figures(run):
    gs = run["gens"]
    h10 = merged_hist(run["indeg"], 10) if 10 in gs else []
    late = all(g in gs for g in LATE)
    return {"lost0": gs[0]["selfLost"] if 0 in gs else "-", "lost10": gs[10]["selfLost"] if 10 in gs else "-",
            "latemean": late_lost(run) / len(LATE) if late else None, "deg10": mean(h10), "low10": low_share(h10), "hi10": share_at_least(h10, 33),
            "search": sum(float(gs[g]["searchFullPerQuery"]) for g in LATE) / len(LATE) if late else None,
            "work": sum(int(gs[g]["mergeFull"]) for g in gs if g > 0)}


def figures_row(lab, arm_lab, f):
    if f["latemean"] is None:
        return f"| {lab} | {arm_lab} | {f['lost0']} | {f['lost10']} | not finished | - | - | - | - | - |"
    return (f"| {lab} | {arm_lab} | {f['lost0']} | {f['lost10']} | {f['latemean']:.1f} | {f['deg10']:.2f} | {f['low10']:.4f} | {f['hi10']:.4f} | "
            f"{f['search']:.1f} | {f['work']:,} |")


def s29_bars(run, ins, reb):
    """the five bars of step 2 for one arm against the controls of the same dispatch: [(text, holds)]"""
    if run is None or ins is None or reb is None or any(not all(g in r["gens"] for g in range(11)) for r in (run, ins, reb)):
        return [("not run", False)] * 5
    mv, mi, mr = (late_lost(r) / len(LATE) for r in (run, ins, reb))
    bound = mr + 0.5 * (mi - mr)
    drop = max(float(ins["gens"][g][k]) - float(run["gens"][g][k]) for g in run["gens"] for k in ("recall", "recallEf20", "recallEf100"))
    wv = sum(int(run["gens"][g]["mergeFull"]) for g in run["gens"] if g > 0)
    wi = sum(int(ins["gens"][g]["mergeFull"]) for g in ins["gens"] if g > 0)
    sv = sum(float(run["gens"][g]["searchFullPerQuery"]) for g in LATE) / len(LATE)
    si = sum(float(ins["gens"][g]["searchFullPerQuery"]) for g in LATE) / len(LATE)
    ok = run["status"] == "OK" and all(int(d["unreached"]) == 0 and int(d["bad"]) == 0 for d in run["gens"].values())
    bad = sum(int(d["bad"]) for d in run["gens"].values())
    unreached = max(int(d["unreached"]) for d in run["gens"].values())
    return [(f"{mv:.1f} (bound {bound:.1f})", mv <= bound),
            (f"{drop:.4f}", drop <= 0.005),
            (f"{wv / wi:.3f}", wv <= 1.25 * wi),
            (f"{sv / si:.3f}", sv <= 1.1 * si),
            (f"`status={run['status']}`, unreached {unreached}, bad {bad}", ok)]


def step1_ref(root, folder, a):
    return load(root / folder / "runs" / f"release.tier-{a}.c20.txt")


def s29_ref(root, folder, a):
    p = s29_paths(root, folder).get(a)
    return load(p) if p else None


def screen_markdown(root, tag, runs_of, arms, cand, ref_label, ref):
    """the tables of one repair screen for README.md and docs/SCREEN-IDEAS.md, and the figures their text quotes as {{name}}: per arm, the bars
    of step 2 for the arm cand, what the repair did, and the port check of the controls against those of ref_label (ref(root, folder, arm))"""
    key = tag.lower()
    head = ("| Shape | Merge | Lost at checkpoint 0 | Lost at 10 | Mean lost, 6 to 10 | Mean degree at 10 | Rows with in-degree at most 4, at 10 | "
            "Rows with in-degree 33 or more, at 10 | Distances per search, 6 to 10 | Merge work, 10 merges |")
    t1 = [head, "|---|---|---|---|---|---|---|---|---|---|"]
    tb = ["| Shape | 1. Mean lost, 6 to 10 (at most the bound) | 2. Largest recall drop below `INSERT` (at most 0.005) | "
          "3. Merge work, times `INSERT` (at most 1.25) | 4. Distances per search, times `INSERT` (at most 1.1) | 5. Files | Verdict |",
          "|---|---|---|---|---|---|---|"]
    target = tag != "S29"  # the field target= of the REPAIR line came with S30
    tr = ["| Shape | Merge | Lists rewritten, 10 merges | Live entries before, per list | Candidates per list | Entries kept per list | "
          "Rows the orphan pass linked |" + (" Length before the merge, per list |" if target else ""), "|---|---|---|---|---|---|---|" + ("---|" if target else "")]
    tp = [head.replace("| Shape | Merge |", "| Shape | Merge | Run |"), "|---|---|---|---|---|---|---|---|---|---|---|"]
    td = ["| Shape | Merge | " + " | ".join(str(g) for g in range(11)) + " |", "|---|---|" + "---|" * 11]
    vals = {}
    passed_all = True
    files_ok, files_n, files_bad = True, 0, []
    for folder, lab in SHAPES:
        paths = screen_paths(root, folder, runs_of, arms)
        runs = {a: load(p) for a, p in paths.items()}
        for a, _ in arms:
            r = runs.get(a)
            ok = r is not None and r["status"] == "OK" and len(r["gens"]) == 11 and all(int(d["unreached"]) == 0 and int(d["bad"]) == 0 for d in r["gens"].values())
            files_n += r is not None
            if not ok:
                files_ok = False
                files_bad.append(f"{lab} {a}")
        for a, alab in arms:
            if a in runs:
                f = arm_figures(runs[a])
                t1.append(figures_row(lab, alab, f))
                vals[f"{key}.{folder}.{a}.deg10"] = f["deg10"]
                if f["latemean"] is not None:
                    vals[f"{key}.{folder}.{a}.recall"] = sum(float(runs[a]["gens"][g]["recall"]) for g in LATE) / len(LATE)
                gs = runs[a]["gens"]
                td.append(f"| {lab} | {alab} | " + " | ".join(f"{mean(merged_hist(runs[a]['indeg'], g)):.2f}" if g in gs else "-" for g in range(11)) + " |")
            else:
                t1.append(f"| {lab} | {alab} | not run | - | - | - | - | - | - | - |")
                td.append(f"| {lab} | {alab} | " + " | ".join("-" for _ in range(11)) + " |")
        if target and "insert" in runs and "rebuild" in runs:
            fi, fr = arm_figures(runs["insert"]), arm_figures(runs["rebuild"])
            # today's INSERT against REBUILD of the same dispatch: merge work of the 10 merges, distances per search at ef 10 over checkpoints 6 to 10
            vals[f"{key}.{folder}.insertWorkRatio"] = fi["work"] / fr["work"]
            vals[f"{key}.{folder}.insertSearchRatio"] = fi["search"] / fr["search"]
        bars = s29_bars(runs.get(cand), runs.get("insert"), runs.get("rebuild"))
        verdict = all(h for _, h in bars)
        passed_all &= verdict
        tb.append(f"| {lab} | " + " | ".join(t + ("" if h else " (fails)") if t != "not run" else "not run" for t, h in bars)
                  + f" | {'passed' if verdict else 'not passed'} |")
        for a, alab in arms[1:]:
            rep = runs[a]["repair"] if a in runs else {}
            n = sum(r["lists"] for r in rep.values())
            if not n:
                tr.append(f"| {lab} | {alab} | - | - | - | - | - |" + (" - |" if target else ""))
                continue
            live = sum(r["before"] - r["dead"] for r in rep.values())
            cand_n = sum(r["candidates"] for r in rep.values())
            kept = sum(r["kept"] for r in rep.values())
            orph = sum(r["orphans"] for r in rep.values())
            tsum = sum(r.get("target", 0) for r in rep.values())
            tr.append(f"| {lab} | {alab} | {n:,} | {live / n:.2f} | {cand_n / n:.2f} | {kept / n:.2f} | {orph:,} |"
                      + ((f" {tsum / n:.2f} |" if tsum else " - |") if target else ""))
            vals[f"{key}.{folder}.{a}.keptPerList"] = kept / n
            vals[f"{key}.{folder}.{a}.livePerList"] = live / n
            if target and tsum:
                vals[f"{key}.{folder}.{a}.targetPerList"] = tsum / n
                # entries kept minus the lengths from before the merge, over the 10 merges: 0 when every rewritten list ended at its old length
                vals[f"{key}.{folder}.{a}.keptMinusTarget"] = kept - tsum
            # the share of the live rows of the merged graph whose layer-0 list a merge's repair rewrote, over the 10 merges
            vals[f"{key}.{folder}.{a}.listShare"] = n / sum(int(runs[a]["gens"][g]["live"]) for g in rep)
        for a, alab in arms[:2]:
            r1 = ref(root, folder, a)
            if a in runs and r1 is not None:
                f1, f2 = arm_figures(r1), arm_figures(runs[a])
                vals[f"{key}.port.workPct"] = max(vals.get(f"{key}.port.workPct", 0.0), 100 * abs(f2["work"] / f1["work"] - 1))
                vals[f"{key}.port.degDiff"] = max(vals.get(f"{key}.port.degDiff", 0.0), abs(f2["deg10"] - f1["deg10"]))
            if r1 is not None:
                tp.append(figures_row(lab, alab, arm_figures(r1)).replace(f"| {alab} |", f"| {alab} | {ref_label} |", 1))
            if a in runs:
                tp.append(figures_row(lab, alab, arm_figures(runs[a])).replace(f"| {alab} |", f"| {alab} | {tag} |", 1))
            else:
                tp.append(f"| {lab} | {alab} | {tag} | not run | - | - | - | - | - | - | - |")
    out = {f"{tag}T1": "\n".join(t1), f"{tag}BARS": "\n".join(tb), f"{tag}REPAIR": "\n".join(tr), f"{tag}PORT": "\n".join(tp),
           f"{tag}VERDICT": "passed" if passed_all else "not passed"}
    if target:
        out[f"{tag}DEG"] = "\n".join(td)
        out[f"{tag}FILES"] = (f"Every file ended `status=OK` with 11 checkpoints, with no bad answer and no unreached row at any checkpoint ({files_n} files)."
                              if files_ok else "Not every file finished clean: " + ", ".join(files_bad) + ".")
    for k, v in vals.items():
        out[k] = (f"{v:,}" if isinstance(v, int) else f"{v:.4f}" if k.endswith((".recall", ".degDiff")) else f"{v:.3f}" if k.endswith((".listShare", "Ratio"))
                  else f"{v:.2f}")
    return out


def s29_markdown(root):
    """the S29 tables of README.md and docs/SCREEN-IDEAS.md, and the figures their text quotes as {{name}}"""
    return screen_markdown(root, "S29", S29_RUNS, S29_ARMS, "insert-prune", "step 1", step1_ref)


def s30_markdown(root):
    """the S30 tables of README.md and docs/SCREEN-IDEAS.md, and the figures their text quotes as {{name}}"""
    return screen_markdown(root, "S30", S30_RUNS, S30_ARMS, "insert-keep", "S29", s29_ref)


# Screen S31 of #318 (rule: https://github.com/humemai/tiervec/issues/318#issuecomment-7301140156): the patch repair of an INSERT merge keeps the
# live entries of each list and replaces each deleted entry v by at most one row, the first live entry of v by distance from v; the arm
# insert-patch-near picks the live entry of v nearest to the row instead and is reported, not judged. Bar 2 is judged against REBUILD minus 0.005
# (https://github.com/humemai/tiervec/issues/318#issuecomment-7301038549); the controls are compared with those of S29 and S30.
S31_RUNS = {"synthetic-1m": ("46581050812", "cm-synthetic-1000000"), "dbpedia-100k": ("46578747271", "cm-dbpedia-100000")}
S31_ARMS = [("rebuild", "`REBUILD`"), ("insert", "`INSERT`"), ("insert-patch", "`INSERT`, patch repair"),
            ("insert-patch-near", "`INSERT`, patch repair, nearest to the row")]
S31_CAND, S31_NEAR = "insert-patch", "insert-patch-near"
BANDS = [(0, 4), (5, 8), (9, 16), (17, 24), (25, 32), (33, 10**9)]  # the in-degree bands of table 2 of #318
HIGH = range(2, 6)  # the bands from 9 in-links up, where #318 predicts older rows lost at most 1.3 times as often as under REBUILD
EFS = (("recall", 10), ("recallEf20", 20), ("recallEf100", 100))


def band(d):
    for i, (lo, hi) in enumerate(BANDS):
        if lo <= d <= hi:
            return i
    raise ValueError(d)


def band_label(i):
    lo, hi = BANDS[i]
    return f"{lo} to {hi}" if hi < 10**9 else f"{lo} or more"


def age_rates(run):
    """the self searches of checkpoints 6 to 10 per in-degree band, for the rows the last merge added (new, age 0) and the older rows:
    {"new" or "old": (sampled per band, lost per band)}; age is the checkpoint minus the generation that added the row"""
    out = {k: ([0] * len(BANDS), [0] * len(BANDS)) for k in ("new", "old")}
    for (g, f), h in run["selfhist"].items():
        if g in LATE:
            for d, n in enumerate(h):
                out["new" if f == g else "old"][0][band(d)] += n
    for r in run["lost"]:
        if r["g"] in LATE:
            out["new" if r["from"] == r["g"] else "old"][1][band(r["indeg"])] += 1
    return out


def new_mean_in(run):
    """the mean layer-0 in-degree of the rows the last merge added, pooled over checkpoints 6 to 10"""
    h = None
    for (g, f), x in run["indeg"].items():
        if g in LATE and f == g:
            h = x[:] if h is None else [a + b for a, b in zip(h, x)]
    return mean(h or [])


def late_recall(run, key):
    return sum(float(run["gens"][g][key]) for g in LATE) / len(LATE)


def complete(run):
    return run is not None and all(g in run["gens"] for g in range(11))


def clean(run):
    return (run is not None and run["status"] == "OK" and len(run["gens"]) == 11
            and all(int(d["unreached"]) == 0 and int(d["bad"]) == 0 for d in run["gens"].values()))


def s31_bars(runs):
    """the five bars of S31 for the arm insert-patch against the controls of the same dispatch: [(text, holds)]; bar 5 reads every file"""
    run, ins, reb = runs.get(S31_CAND), runs.get("insert"), runs.get("rebuild")
    if not all(complete(r) for r in (run, ins, reb)):
        return [("not run", False)] * 5
    mv, mi, mr = (late_lost(r) / len(LATE) for r in (run, ins, reb))
    bound = mr + 0.5 * (mi - mr)
    diffs = [late_recall(run, k) - late_recall(reb, k) for k, _ in EFS]
    wv = sum(int(run["gens"][g]["mergeFull"]) for g in run["gens"] if g > 0)
    wi = sum(int(ins["gens"][g]["mergeFull"]) for g in ins["gens"] if g > 0)
    sv = sum(float(run["gens"][g]["searchFullPerQuery"]) for g in LATE) / len(LATE)
    si = sum(float(ins["gens"][g]["searchFullPerQuery"]) for g in LATE) / len(LATE)
    files = [runs.get(a) for a, _ in S31_ARMS]
    ok = all(clean(r) for r in files)
    bad = sum(int(d["bad"]) for r in files if r for d in r["gens"].values())
    unreached = max(int(d["unreached"]) for r in files if r for d in r["gens"].values())
    nok = sum(clean(r) for r in files)
    return [(f"{mv:.1f} (bound {bound:.1f})", mv <= bound),
            (" / ".join(f"{d:+.4f}" for d in diffs), all(d >= -0.005 for d in diffs)),
            (f"{wv / wi:.3f}", wv <= 1.25 * wi),
            (f"{sv / si:.3f}", sv <= 1.1 * si),
            (f"{nok} of {len(files)} files `status=OK`, unreached {unreached}, bad {bad}", ok)]


def s31_markdown(root):
    """the S31 tables of README.md and docs/SCREEN-IDEAS.md, and the figures their text quotes as {{name}}"""
    tag, key = "S31", "s31"
    head = ("| Shape | Merge | Lost at checkpoint 0 | Lost at 10 | Mean lost, 6 to 10 | Mean degree at 10 | Rows with in-degree at most 4, at 10 | "
            "Rows with in-degree 33 or more, at 10 | Distances per search, 6 to 10 | Merge work, 10 merges |")
    t1 = [head, "|---|---|---|---|---|---|---|---|---|---|"]
    tb = ["| Shape | 1. Mean lost, 6 to 10 (at most the bound) | 2. Mean recall@10, 6 to 10, minus `REBUILD` at `ef` 10 / 20 / 100 (at least -0.005) | "
          "3. Merge work, times `INSERT` (at most 1.25) | 4. Distances per search, times `INSERT` (at most 1.1) | 5. Files | Verdict |",
          "|---|---|---|---|---|---|---|"]
    tr = ["| Shape | Merge | Lists rewritten, 10 merges | Live entries before, per list | Deleted entries, per list | Candidates per list | "
          "Entries kept per list | Deleted entries replaced | Slots dropped | Rows the orphan pass linked |", "|---|---|---|---|---|---|---|---|---|---|"]
    td = ["| Shape | Merge | " + " | ".join(str(g) for g in range(11)) + " |", "|---|---|" + "---|" * 11]
    tq = ["| Shape | Merge | " + " | ".join(str(g) for g in range(11)) + " |", "|---|---|" + "---|" * 11]
    tp = [head.replace("| Shape | Merge |", "| Shape | Merge | Run |"), "|---|---|---|---|---|---|---|---|---|---|---|"]
    tpred = ["| Shape | Merge | Mean degree at 10, minus `REBUILD` (within 2.0) | Older rows, lost rate / `REBUILD`, in-degree "
             + ", ".join(band_label(i) for i in HIGH) + " (at most 1.3 each) | Mean in-degree of the rows of the last merge, minus `REBUILD` (within 1.0) | "
             "Merge work, times `INSERT` (0.3 to 0.6) | Distances per search, times `INSERT` (below 1) and `REBUILD` (at most 1.05) |",
             "|---|---|---|---|---|---|---|"]
    tage = ["| Shape | Rows | In-degree | " + " | ".join(lab for _, lab in S31_ARMS) + " |", "|---|---|---|" + "---|" * len(S31_ARMS)]
    vals = {}
    passed_all = True
    files_ok, files_n, files_bad = True, 0, []
    shape_runs = {}
    for folder, lab in SHAPES:
        paths = screen_paths(root, folder, S31_RUNS, S31_ARMS)
        runs = {a: load(p) for a, p in paths.items()}
        shape_runs[folder] = runs
        for a, _ in S31_ARMS:
            r = runs.get(a)
            files_n += r is not None
            if not clean(r):
                files_ok = False
                files_bad.append(f"{lab} {a}")
        for a, alab in S31_ARMS:
            r = runs.get(a)
            if r is None:
                t1.append(f"| {lab} | {alab} | not run | - | - | - | - | - | - | - |")
                td.append(f"| {lab} | {alab} | " + " | ".join("-" for _ in range(11)) + " |")
                tq.append(f"| {lab} | {alab} | " + " | ".join("-" for _ in range(11)) + " |")
                continue
            f = arm_figures(r)
            t1.append(figures_row(lab, alab, f))
            vals[f"{key}.{folder}.{a}.deg10"] = f["deg10"]
            if f["latemean"] is not None:
                vals[f"{key}.{folder}.{a}.latemean"] = f["latemean"]
                for k, e in EFS:
                    vals[f"{key}.{folder}.{a}.recall{e}"] = late_recall(r, k)
            gs = r["gens"]
            td.append(f"| {lab} | {alab} | " + " | ".join(f"{mean(merged_hist(r['indeg'], g)):.2f}" if g in gs else "-" for g in range(11)) + " |")
            rc = r["recip"]
            tq.append(f"| {lab} | {alab} | " + " | ".join(f"{rc[g]['reciprocal'] / rc[g]['edges']:.3f}" if g in rc and rc[g]["edges"] else "-"
                                                        for g in range(11)) + " |")
            if 10 in rc and rc[10]["edges"]:
                vals[f"{key}.{folder}.{a}.recip10"] = rc[10]["reciprocal"] / rc[10]["edges"]
            if 0 in rc and rc[0]["edges"]:
                vals[f"{key}.{folder}.{a}.recip0"] = rc[0]["reciprocal"] / rc[0]["edges"]
        bars = s31_bars(runs)
        verdict = all(h for _, h in bars)
        passed_all &= verdict
        for i, (t, h) in enumerate(bars):
            vals[f"{key}.{folder}.bar{i + 1}"] = "holds" if h else "not run" if t == "not run" else "missed"
        tb.append(f"| {lab} | " + " | ".join(t + ("" if h else " (fails)") if t != "not run" else "not run" for t, h in bars)
                  + f" | {'passed' if verdict else 'not passed'} |")
        for a, alab in S31_ARMS[1:]:
            rep = runs[a]["repair"] if a in runs else {}
            n = sum(r["lists"] for r in rep.values())
            if not n:
                tr.append(f"| {lab} | {alab} | - | - | - | - | - | - | - | - |")
                continue
            live = sum(r["before"] - r["dead"] for r in rep.values())
            dead = sum(r["dead"] for r in rep.values())
            cand_n = sum(r["candidates"] for r in rep.values())
            kept = sum(r["kept"] for r in rep.values())
            orph = sum(r["orphans"] for r in rep.values())
            repl = sum(r.get("replaced", 0) for r in rep.values())
            drop = sum(r.get("dropped", 0) for r in rep.values())
            patch = a != "insert"
            tr.append(f"| {lab} | {alab} | {n:,} | {live / n:.2f} | {dead / n:.2f} | {cand_n / n:.2f} | {kept / n:.2f} | "
                      + (f"{repl:,} ({repl / dead:.4f}) | {drop:,} ({drop / dead:.4f}) |" if patch else "- | - |") + f" {orph:,} |")
            vals[f"{key}.{folder}.{a}.keptPerList"] = kept / n
            vals[f"{key}.{folder}.{a}.livePerList"] = live / n
            vals[f"{key}.{folder}.{a}.listShare"] = n / sum(int(runs[a]["gens"][g]["live"]) for g in rep)
            if patch:
                vals[f"{key}.{folder}.{a}.replacedShare"] = repl / dead
                vals[f"{key}.{folder}.{a}.droppedShare"] = drop / dead
        reb, ins = runs.get("rebuild"), runs.get("insert")
        rates = {a: age_rates(runs[a]) for a in runs}
        for kind, klab in (("new", "of the last merge"), ("old", "older")):
            for i in range(len(BANDS)):
                cells = []
                for a, _ in S31_ARMS:
                    if a not in rates:
                        cells.append("not run")
                        continue
                    s, x = rates[a][kind][0][i], rates[a][kind][1][i]
                    cells.append(f"{x / s:.4f} ({x}/{s:,})" if s else "none sampled")
                tage.append(f"| {lab} | {klab} | {band_label(i)} | " + " | ".join(cells) + " |")
        for a, alab in S31_ARMS[2:]:
            r = runs.get(a)
            if not (complete(r) and complete(reb) and complete(ins)):
                tpred.append(f"| {lab} | {alab} | not run | - | - | - | - |")
                continue
            fa, fr, fi = arm_figures(r), arm_figures(reb), arm_figures(ins)
            ddeg = fa["deg10"] - fr["deg10"]
            ratios = []
            for i in HIGH:
                sa, xa = rates[a]["old"][0][i], rates[a]["old"][1][i]
                sr, xr = rates["rebuild"]["old"][0][i], rates["rebuild"]["old"][1][i]
                ratios.append((xa / sa) / (xr / sr) if sa and sr and xr else float("nan"))
            dnew = new_mean_in(r) - new_mean_in(reb)
            wratio = fa["work"] / fi["work"]
            sri, srr = fa["search"] / fi["search"], fa["search"] / fr["search"]
            vals[f"{key}.{folder}.{a}.degDiff"] = ddeg
            vals[f"{key}.{folder}.{a}.newInDiff"] = dnew
            vals[f"{key}.{folder}.{a}.workRatio"] = wratio
            vals[f"{key}.{folder}.{a}.searchInsRatio"] = sri
            vals[f"{key}.{folder}.{a}.searchRebRatio"] = srr
            vals[f"{key}.{folder}.{a}.oldRatioMax"] = max(ratios)
            vals[f"{key}.{folder}.{a}.oldRatioMin"] = min(ratios)
            vals[f"{key}.{folder}.{a}.newIn"] = new_mean_in(r)
            vals[f"{key}.{folder}.rebuild.newIn"] = new_mean_in(reb)
            vals[f"{key}.{folder}.insert.newIn"] = new_mean_in(ins)
            mark = lambda ok: "" if ok else " (outside)"
            tpred.append(f"| {lab} | {alab} | {ddeg:+.2f}{mark(abs(ddeg) <= 2.0)} | "
                         + ", ".join(f"{x:.2f}" for x in ratios) + mark(all(x <= 1.3 for x in ratios)) + " | "
                         f"{dnew:+.2f}{mark(abs(dnew) <= 1.0)} | {wratio:.3f}{mark(0.3 <= wratio <= 0.6)} | "
                         f"{sri:.3f} and {srr:.3f}{mark(sri < 1 and srr <= 1.05)} |")
        if complete(ins) and complete(reb):
            vals[f"{key}.{folder}.insert.workRatioReb"] = arm_figures(ins)["work"] / arm_figures(reb)["work"]
        for a, alab in S31_ARMS[:2]:
            for ref_label, ref_runs, ref_arms in (("S29", S29_RUNS, S29_ARMS), ("S30", S30_RUNS, S30_ARMS)):
                p = screen_paths(root, folder, ref_runs, ref_arms).get(a)
                r1 = load(p) if p else None
                if r1 is None:
                    continue
                tp.append(figures_row(lab, alab, arm_figures(r1)).replace(f"| {alab} |", f"| {alab} | {ref_label} |", 1))
                if a in runs:
                    f1, f2 = arm_figures(r1), arm_figures(runs[a])
                    k = f"{key}.port{ref_label}"
                    vals[f"{k}.workPct"] = max(vals.get(f"{k}.workPct", 0.0), 100 * abs(f2["work"] / f1["work"] - 1))
                    vals[f"{k}.degDiff"] = max(vals.get(f"{k}.degDiff", 0.0), abs(f2["deg10"] - f1["deg10"]))
            if a in runs:
                tp.append(figures_row(lab, alab, arm_figures(runs[a])).replace(f"| {alab} |", f"| {alab} | {tag} |", 1))
            else:
                tp.append(f"| {lab} | {alab} | {tag} | not run | - | - | - | - | - | - | - |")
    # what kills the idea (#318), read from the same figures
    tk = ["| Condition (#318) | Read | Applies |", "|---|---|---|"]
    degs = {f: vals.get(f"{key}.{f}.{S31_CAND}.degDiff") for f, _ in SHAPES}
    bar1 = {f: vals.get(f"{key}.{f}.bar1") for f, _ in SHAPES}
    have = all(v is not None for v in degs.values())
    k1 = have and all(abs(v) <= 2.0 for v in degs.values()) and all(b == "missed" for b in bar1.values())
    k2 = have and any(abs(v) > 2.0 for v in degs.values())
    nears = {f: (vals.get(f"{key}.{f}.{S31_NEAR}.latemean"), vals.get(f"{key}.{f}.{S31_CAND}.latemean")) for f, _ in SHAPES}
    have3 = all(n is not None and c is not None for n, c in nears.values())
    k3 = have3 and all(n <= c for n, c in nears.values())
    deg_txt = ", ".join(f"{lab} {degs[f]:+.2f}" if degs[f] is not None else f"{lab} not run" for f, lab in SHAPES)
    tk.append(f"| The degree stays within 2.0 of `REBUILD` and bar 1 is still missed on both shapes | degree at 10 minus `REBUILD`: {deg_txt}; "
              f"bar 1: " + ", ".join(f"{lab} {bar1[f] or 'not run'}" for f, lab in SHAPES) + f" | {'yes' if k1 else 'no'} |")
    tk.append(f"| The degree drifts more than 2.0 from `REBUILD` by checkpoint 10 | {deg_txt} | {'yes' if k2 else 'no'} |")
    tk.append("| `tier-insert-patch-near` does as well as `tier-insert-patch` (its mean lost, 6 to 10, at most that of `tier-insert-patch` on both shapes) | "
              + ", ".join(f"{lab} {n:.1f} against {c:.1f}" if n is not None and c is not None else f"{lab} not run" for (f, lab), (n, c)
                          in zip(SHAPES, nears.values())) + f" | {'yes' if k3 else 'no'} |")
    vals[f"{key}.kill1"] = "yes" if k1 else "no"
    vals[f"{key}.kill2"] = "yes" if k2 else "no"
    vals[f"{key}.kill3"] = "yes" if k3 else "no"
    out = {f"{tag}T1": "\n".join(t1), f"{tag}BARS": "\n".join(tb), f"{tag}REPAIR": "\n".join(tr), f"{tag}PORT": "\n".join(tp),
           f"{tag}DEG": "\n".join(td), f"{tag}RECIP": "\n".join(tq), f"{tag}PRED": "\n".join(tpred), f"{tag}AGE": "\n".join(tage),
           f"{tag}KILL": "\n".join(tk), f"{tag}VERDICT": "passed" if passed_all else "not passed", f"{tag}GENRUN": S31_RUNS["synthetic-1m"][0],
           f"{tag}FILES": (f"Every file ended `status=OK` with 11 checkpoints, with no bad answer and no unreached row at any checkpoint ({files_n} files)."
                           if files_ok else "Not every file finished clean (a missing file counts): " + ", ".join(files_bad) + ".")}
    for k, v in vals.items():
        out[k] = (v if isinstance(v, str) else f"{v:,}" if isinstance(v, int)
                  else f"{v:+.2f}" if k.endswith(("Diff",)) and ".port" not in k
                  else f"{v:.4f}" if k.endswith((".degDiff", "Share")) or ".recall" in k
                  else f"{v:.3f}" if k.endswith(("Ratio", "RatioReb", ".recip10", ".recip0", ".listShare"))
                  else f"{v:.1f}" if k.endswith(".latemean") else f"{v:.2f}")
    return out


def main():
    root = Path(sys.argv[1])
    if len(sys.argv) > 3 and sys.argv[2] == "--fill-s31":
        text = Path(sys.argv[3]).read_text()
        for k, v in s31_markdown(root).items():
            text = text.replace("{{" + k + "}}", v)
        assert "{{" not in text, text[text.index("{{"):][:60]
        print(text, end="")
        return
    if len(sys.argv) > 2 and sys.argv[2] == "--s31":
        print("# #318, screen S31: the patch repair of an INSERT merge (each deleted entry replaced by at most one row, the live entries kept),")
        print("# its diagnostic variant (the replacement nearest to the row), against INSERT and REBUILD of the same dispatch")
        print(f"# made by results/283/report.py results/283 --s31; runs {', '.join(r for r, _ in S31_RUNS.values())} in results/screen/\n")
        for folder, lab in SHAPES:
            shape_report(f"{folder} (S31, run {S31_RUNS[folder][0]})", list(screen_paths(root, folder, S31_RUNS, S31_ARMS).values()))
            runs = {a: load(p) for a, p in screen_paths(root, folder, S31_RUNS, S31_ARMS).items()}
            print(f"S31 bars, {folder}: insert-patch against INSERT and REBUILD of the same dispatch")
            for i, (t, h) in enumerate(s31_bars(runs)):
                print(f"  {i + 1}: {t}: {'holds' if h else 'fails'}")
            for a in runs:
                print(f"  {a}: mean recall 6 to 10 at ef 10/20/100: " + " / ".join(f"{late_recall(runs[a], k):.4f}" for k, _ in EFS)
                      + f"; mean in-degree of the rows of the last merge, 6 to 10: {new_mean_in(runs[a]):.2f}")
            print(f"\nS31 self searches of checkpoints 6 to 10 by age and in-degree band (lost/sampled), {folder}")
            for a in runs:
                ra = age_rates(runs[a])
                for kind in ("new", "old"):
                    print(f"  {a} {kind}: " + "; ".join(f"{band_label(i)} {x}/{s}" for i, (s, x) in enumerate(zip(*ra[kind]))))
            print()
        md = s31_markdown(root)
        print("S31 figures quoted in the text")
        for k in sorted(md):
            if "." in k:
                print(f"  {k} = {md[k]}")
        print()
        for k in ("S31PRED", "S31KILL"):
            print(md[k] + "\n")
        return
    if len(sys.argv) > 3 and sys.argv[2] == "--fill-s29":
        text = Path(sys.argv[3]).read_text()
        for k, v in s29_markdown(root).items():
            text = text.replace("{{" + k + "}}", v)
        assert "{{" not in text, text[text.index("{{"):][:60]
        print(text, end="")
        return
    if len(sys.argv) > 3 and sys.argv[2] == "--fill-s30":
        text = Path(sys.argv[3]).read_text()
        for k, v in s30_markdown(root).items():
            text = text.replace("{{" + k + "}}", v)
        assert "{{" not in text, text[text.index("{{"):][:60]
        print(text, end="")
        return
    if len(sys.argv) > 2 and sys.argv[2] == "--s30":
        print("# #283, screen S30: the repair of an INSERT merge prunes like an insert at the length each list had before the merge, filled up to it,")
        print("# against INSERT and REBUILD of the same dispatch")
        print(f"# made by results/283/report.py results/283 --s30; runs {', '.join(r for r, _ in S30_RUNS.values())} in results/screen/\n")
        for folder, _ in SHAPES:
            shape_report(f"{folder} (S30, run {S30_RUNS[folder][0]})", list(screen_paths(root, folder, S30_RUNS, S30_ARMS).values()))
        return
    if len(sys.argv) > 2 and sys.argv[2] == "--s29":
        print("# #283, screen S29: the repair of an INSERT merge prunes like an insert, against INSERT and REBUILD of the same dispatch")
        print(f"# made by results/283/report.py results/283 --s29; runs {', '.join(r for r, _ in S29_RUNS.values())} in results/screen/\n")
        for folder, _ in SHAPES:
            shape_report(f"{folder} (S29, run {S29_RUNS[folder][0]})", list(s29_paths(root, folder).values()))
        return
    if len(sys.argv) > 3 and sys.argv[2] == "--fill":
        # fill the {{name}} marks of a template with the tables and figures above
        text = Path(sys.argv[3]).read_text()
        for k, v in markdown(root).items():
            text = text.replace("{{" + k + "}}", v)
        assert "{{" not in text, text[text.index("{{"):][:60]
        print(text, end="")
        return
    print("# #283: in-degree of INSERT and REBUILD merges, and the rows a self search at ef 10 loses")
    print(f"# made by results/283/report.py; buckets {BUCKETS[:-1]} and 33 up; late = checkpoints {LATE.start} to {LATE.stop - 1}\n")
    for folder in sorted(p for p in root.iterdir() if (p / "runs").is_dir()):
        shape_report(folder.name, sorted((folder / "runs").glob("*.txt")))


if __name__ == "__main__":
    main()
