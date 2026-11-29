"""Tables of screen S18 (issue #161) from the result files of its two runs.

Usage: uv run --no-project python results/161/s18.py <judged run folder> <fixed run folder>
"""

import csv
import pathlib
import re
import sys
from collections import defaultdict

ARMS = ("graph-a10", "rebuild")


def load(folder):
    rows, results = [], {}
    for tsv in sorted(pathlib.Path(folder).rglob("s18.tsv")):
        with tsv.open() as f:
            part = list(csv.DictReader(f, delimiter="\t"))
        rows += part
        results[part[0]["seed"]] = (tsv.parent / "result.txt").read_text().splitlines()
    assert sorted(results) == ["1", "2", "3"], f"{folder}: seeds {sorted(results)}"
    return rows, results


def total(rows, key):
    return sum(float(r[key]) for r in rows)


def recall(rows):
    return total(rows, "recallSum") / total(rows, "queries")


def judge(folder):
    rows, results = load(folder)
    by = defaultdict(list)
    for r in rows:
        by[(r["seed"], int(r["checkpoint"]), r["arm"])].append(r)
    out = []
    for seed in ("1", "2", "3"):
        cps = sorted({c for s, c, _ in by if s == seed})
        assert len(cps) == 16, (seed, cps)
        diffs = {c: recall(by[(seed, c, ARMS[0])]) - recall(by[(seed, c, ARMS[1])]) for c in cps}
        mine = {a: [r for c in cps for r in by[(seed, c, a)]] for a in ARMS}
        short_cps = [c for c in cps if total(by[(seed, c, ARMS[0])], "shortOfTen")]
        pairs = {}
        for a in ARMS:
            for r in mine[a]:
                pairs[(a, r["checkpoint"], r["from"], r["to"])] = r
        worst = 1.0
        for g in mine[ARMS[0]]:
            b = pairs[(ARMS[1], g["checkpoint"], g["from"], g["to"])]
            worst = min(worst, recall([g]) - recall([b]))
        replay = " ".join(results[seed])
        low = min(cps, key=lambda c: diffs[c])
        row = {
            "seed": seed,
            "low": diffs[low],
            "lowCp": low,
            "recallBad": sum(d < -0.01 for d in diffs.values()),
            "shortCps": len(short_cps),
            "worstPair": worst,
            "violations": re.search(r"violations=(\d+)", replay).group(1),
            "churn": re.search(r"recallChurnMean=([\d.]+)", replay).group(1),
            "final": re.search(r"recallFinal=([\d.]+)", replay).group(1),
            "lanes": re.search(r"lanes=(\d+)", replay).group(1),
        }
        for a in ARMS:
            m = mine[a]
            q = total(m, "queries")
            eligible = total([r for r in m if int(r["allowed"]) >= 10], "queries")
            row[a] = {
                "recall": recall(m),
                "queries": int(q),
                "eligible": int(eligible),
                "ten": int(total(m, "shortOfTen")),
                "short": int(total(m, "shortOfAllowed")),
                "empty": int(total(m, "empty")),
                "scans": total(m, "scans") / q,
            }
        row["passes"] = row["recallBad"] == 0 and row["shortCps"] == 0
        out.append(row)
    return out, by


def tables(res):
    lines = [
        "| Seed | Lowest recall difference, `graph-a10` minus `rebuild` (checkpoint) | Checkpoints below -0.01, of 16 | Searches with fewer than 10 hits while 10 or more rows are allowed: `graph-a10` / `rebuild` | Checkpoints with such a `graph-a10` search | Holds |",
        "|---|---|---|---|---|---|",
    ]
    for r in res:
        g, b = r[ARMS[0]], r[ARMS[1]]
        lines.append(
            f"| {r['seed']} | {r['low']:+.4f} ({r['lowCp']}) | {r['recallBad']} | {g['ten']:,} of {g['eligible']:,} / {b['ten']:,} of {b['eligible']:,} | {r['shortCps']} | {'yes' if r['passes'] else 'no'} |"
        )
    lines += [
        "",
        "| Seed | recall@10: `graph-a10` / `rebuild` | Share ending in a scan | Empty answers | Fewer than min(10, allowed) hits | Worst pair difference |",
        "|---|---|---|---|---|---|",
    ]
    for r in res:
        g, b = r[ARMS[0]], r[ARMS[1]]
        lines.append(
            f"| {r['seed']} | {g['recall']:.4f} / {b['recall']:.4f} | {g['scans']:.3f} / {b['scans']:.3f} | {g['empty']:,} / {b['empty']:,} | {g['short']:,} / {b['short']:,} | {r['worstPair']:+.4f} |"
        )
    return "\n".join(lines)


def main():
    for name, folder in zip(("Judged: library at dace03d", "Not judged: library with the fix of #220"), sys.argv[1:3]):
        res, by = judge(folder)
        print(f"== {name} ==\n")
        print(tables(res))
        print()
        for r in res:
            print(f"replay seed {r['seed']}: violations={r['violations']} recallChurnMean={r['churn']} recallFinal={r['final']} lanes={r['lanes']} pass={r['passes']}")
        print("\nseed checkpoint recall(graph-a10) recall(rebuild) difference shortOfTen(graph-a10) shortOfTen(rebuild) scans(graph-a10) scans(rebuild)")
        for (seed, c, a) in sorted(k for k in by if k[2] == ARMS[0]):
            g, b = by[(seed, c, ARMS[0])], by[(seed, c, ARMS[1])]
            q = total(g, "queries")
            print(f"{seed} {c} {recall(g):.4f} {recall(b):.4f} {recall(g) - recall(b):+.4f} {int(total(g, 'shortOfTen'))} {int(total(b, 'shortOfTen'))} {total(g, 'scans') / q:.3f} {total(b, 'scans') / q:.3f}")
        print()


if __name__ == "__main__":
    main()
