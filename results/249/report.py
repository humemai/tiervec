#!/usr/bin/env python3
"""Every figure and verdict of results/249 from the result files in runs/ (issue #249; the rules are on the issue).

usage: report.py DIR
    DIR holds runs/<jvector>.<arm>.c<churn>.txt, as the workflow compactor-merges.yml writes them. Files with the lost-row self queries of
    #256 and recall at more search beams (the second run) get one more section per churn; the first run's output is unchanged.
"""

import re
import sys
from pathlib import Path

ORDER = ["release.tier-rebuild", "release.tier-insert", "release.jv-compact", "pr777.jv-compact", "pr777.jv777-compact", "release.jv-rebuild"]
REBUILD_OF = {"tier": "release.tier-rebuild", "jv": "release.jv-rebuild"}


def parse(path):
    run = {"gens": [], "head": {}}
    for line in path.read_text(encoding="utf-8").splitlines():
        word, _, rest = line.partition(" ")
        kv = dict(re.findall(r'(\w+)=("[^"]*"|\S+)', rest))
        if word == "GEN":
            run["gens"].append({k: float(v) for k, v in kv.items()})
        elif word in ("SUMMARY", "ABOUT", "ABOUT-END", "BASE", "DATA", "COMMIT", "JDK", "CPU", "PARAMS"):
            run["head"][word] = kv
    return run


def main(d):
    runs = {}
    for f in sorted((d / "runs").glob("*.txt")):
        m = re.fullmatch(r"(\w+)\.([\w-]+)\.c(\d+)\.txt", f.name)
        if m:
            runs[(m.group(1) + "." + m.group(2), int(m.group(3)))] = parse(f)
    print(f"# {d.name}: {len(runs)} result files")
    for (arm, churn), r in sorted(runs.items()):
        h = r["head"]
        print(f"{arm} c{churn}: status={h['SUMMARY']['status']} commit={h['COMMIT']['sha'][:12]} jdk={h['JDK']['version']} "
              f"jvector={h['ABOUT'].get('jar', 'none')} label={h['ABOUT'].get('label', 'none')} provider={h['ABOUT'].get('provider', 'none')} "
              f"rowsCrc={h['DATA']['rowsCrc']} deadAsks={h['ABOUT-END'].get('deadAsks', '-')}")
    for churn in sorted({c for _, c in runs}):
        crcs = {r["head"]["DATA"]["rowsCrc"] + r["head"]["DATA"]["queriesCrc"] for (_, c), r in runs.items() if c == churn}
        print(f"churn {churn}: the same rows and queries in every file: {len(crcs) == 1}")
    for churn in sorted({c for _, c in runs}):
        print(f"\n## churn {churn}% per generation")
        print("| arm | recall g0 | recall last | max drop | below 0.9 last | self-miss last /1000 | unreached max | missing max | deleted left max "
              "| merge work | merge work per row written | seal work | seal + merge | rows built | merge s (indicative) | bytes per row |")
        print("|" + "---|" * 16)
        summary = {}
        for arm in ORDER:
            r = runs.get((arm, churn))
            if r is None:
                continue
            g = r["gens"]
            m = g[1:]
            merge = sum(x["mergeFull"] + x["mergeSubEq"] for x in m)
            seal = sum(x["sealFull"] + x["sealSubEq"] for x in m)
            written = sum(x["rowsWritten"] for x in m)
            drop = max(g[0]["recall"] - x["recall"] for x in g)
            s = summary[arm] = {
                "r0": g[0]["recall"], "last": g[-1]["recall"], "drop": drop, "merge": merge, "seal": seal, "total": merge + seal,
                "selfMiss": g[-1]["selfMiss"], "unreached": max(x["unreached"] for x in g), "missing": max(x["missing"] for x in g),
                "left": max(x["deletedLeft"] for x in g), "codes": sum(x["mergeCodes"] for x in m),
            }
            print(f"| {arm} | {s['r0']:.4f} | {s['last']:.4f} | {drop:.4f} | {g[-1]['below09']:.0f} | {s['selfMiss']:.0f} | {s['unreached']:.0f} "
                  f"| {s['missing']:.0f} | {s['left']:.0f} | {merge:,.0f} | {merge / written:,.1f} | {seal:,.0f} | {merge + seal:,.0f} "
                  f"| {sum(x['rowsBuilt'] for x in m):,.0f} | {sum(x['mergeSeconds'] for x in m):.1f} | {g[-1]['outBytes'] / g[-1]['rowsWritten']:,.0f} |")
        print("\nmerge work: whole-vector distance computations of the 10 merges (partial products as whole vectors); code scores of the merges:",
              ", ".join(f"{a} {s['codes']:,.0f}" for a, s in summary.items()))
        print("\nmerge work relative to the full rebuild of the same library (no bar; the libraries' own build costs differ):")
        for arm, s in summary.items():
            ref = summary.get(REBUILD_OF["tier" if "tier" in arm else "jv"])
            if ref is not None and ref is not s:
                print(f"- {arm}: {s['merge'] / ref['merge']:.2f}")
        print("\nunreached live rows at checkpoints 0 to 10:")
        for arm in summary:
            print(f"- {arm}: " + " ".join(f"{x['unreached']:.0f}" for x in runs[(arm, churn)]["gens"]))
        print("\nverdicts (bars of the rules):")
        for arm, s in summary.items():
            ref = summary.get(REBUILD_OF["tier" if "tier" in arm else "jv"])
            holds = s["drop"] <= 0.01 and (ref is None or s["last"] >= ref["last"] - 0.01)
            faults = s["missing"] > 0 or s["left"] > 0
            print(f"- {arm}: recall {'holds' if holds else 'drifts'}; lost-row faults: {'yes' if faults else 'none'}")
        for a, b in [("release.tier-insert", "release.jv-compact"), ("release.tier-insert", "pr777.jv777-compact"),
                     ("release.tier-rebuild", "release.jv-compact"), ("release.jv-compact", "release.jv-rebuild")]:
            if a in summary and b in summary:
                for key, what in [("merge", "merge work"), ("total", "seal + merge work")]:
                    ratio = summary[b][key] / summary[a][key]
                    word = f"{a} cheaper" if ratio >= 1.5 else f"{b} cheaper" if ratio <= 1 / 1.5 else "same order"
                    print(f"- {what}, {b} / {a} = {ratio:.2f}: {word}")
                for key, what in [("unreached", "unreached rows"), ("selfMiss", "self-search misses")]:
                    x, y = summary[a][key], summary[b][key]
                    counts = abs(x - y) >= 10 and max(x, y) >= 2 * min(x, y)
                    print(f"- {what}: {a} {x:.0f}, {b} {y:.0f}: {'differs' if counts else 'no difference by the bar'}")
        if all("selfLost" in x for (_, c), r in runs.items() if c == churn for x in r["gens"]):
            second(runs, churn, summary)


def second(runs, churn, summary):
    """the counters the second run adds: lost rows by self query (#256), and recall at more search beams (no bar)"""
    some = next(r for (_, c), r in runs.items() if c == churn)
    params = some["head"]["PARAMS"]
    efs = sorted((m.group(1) for m in map(re.compile(r"recallEf(\d+)").fullmatch, some["gens"][0]) if m), key=int)
    print(f"\n### lost rows by self query (#256), and recall at more beams (churn {churn}%)")
    print(f"\ndata: {some['head']['DATA'].get('source', '?')}, {some['head']['DATA']['base']} rows, dim {some['head']['DATA']['dim']}, "
          f"{some['head']['DATA']['queries']} queries; bar ef {params['ef']}, more beams {', '.join(efs) or 'none'}")
    print("\n| " + " | ".join(["arm", "self queries", "lost, max", "lost, last", "ties, max"] + [f"recall ef {e} {w}" for e in efs for w in ("g0", "last", "max drop")]) + " |")
    print("|" + "---|" * (5 + 3 * len(efs)))
    lost = {}
    for arm in summary:
        g = runs[(arm, churn)]["gens"]
        lost[arm] = max(x["selfLost"] for x in g)
        cells = [f"{g[-1]['selfQueries']:,.0f}", f"{lost[arm]:.0f}", f"{g[-1]['selfLost']:.0f}", f"{max(x['selfTies'] for x in g):.0f}"]
        for e in efs:
            col = f"recallEf{e}"
            cells += [f"{g[0][col]:.4f}", f"{g[-1][col]:.4f}", f"{max(g[0][col] - x[col] for x in g):.4f}"]
        print(f"| {arm} | " + " | ".join(cells) + " |")
    print("\nlost rows by self query at checkpoints 0 to the last:")
    for arm in summary:
        print(f"- {arm}: " + " ".join(f"{x['selfLost']:.0f}" for x in runs[(arm, churn)]["gens"]))
    print("\nlost rows by self query, the bar of unreached rows (at least 2x and at least 10 rows), on the maximum over the checkpoints:")
    for a, b in [("release.tier-insert", "release.jv-compact"), ("release.tier-insert", "pr777.jv777-compact"), ("release.tier-insert", "pr777.jv-compact"),
                 ("release.tier-rebuild", "release.jv-compact"), ("release.jv-compact", "release.jv-rebuild"), ("release.tier-insert", "release.tier-rebuild")]:
        if a in lost and b in lost:
            x, y = lost[a], lost[b]
            counts = abs(x - y) >= 10 and max(x, y) >= 2 * min(x, y)
            print(f"- {a} {x:.0f}, {b} {y:.0f}: {'differs' if counts else 'no difference by the bar'}")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    main(Path(sys.argv[1]))
