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
    gens, indeg, selfhist, lost = {}, {}, {}, []
    status = None
    for line in path.read_text().splitlines():
        if line.startswith("GEN "):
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
    return {"gens": gens, "indeg": indeg, "selfhist": selfhist, "lost": lost, "status": status, "name": path.name}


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


def shape_report(folder):
    runs = {p.name: load(p) for p in sorted((folder / "runs").glob("*.txt"))}
    ins = runs.get("release.tier-insert.c20.txt")
    reb = runs.get("release.tier-rebuild.c20.txt")
    print(f"## {folder.name}\n")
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


def main():
    root = Path(sys.argv[1])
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
        shape_report(folder)


if __name__ == "__main__":
    main()
