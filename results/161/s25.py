"""Screen S25 (issue #161): the in-place delete after IP-DiskANN, judged by the rule posted on #161 before the runs.

Reads the artifacts of one run of `screen.yml` with `program=in-place` (one folder per job, as `gh run download` writes them) and prints
the bars per cell, the figures reported without a bar, and the calibration of the control. Usage: s25.py <run dir> [<run dir> ...],
where the folders of a job are looked up in each run dir in turn (results/screen/46379551350 and results/screen/46440812026 for the record)
"""

import gzip
import pathlib
import re
import sys

ARMS = ("graph-a10-ipd", "graph-a10-eq", "graph-a10", "rebuild")


def load(folder):
    res = {}
    for line in (folder / "result.txt").read_text().splitlines():
        if line.startswith("IN-PLACE "):
            res["head"] = dict(re.findall(r" (\w+)=(\S+)", line))
        elif line.startswith("RUNBOOK "):
            res["sha"] = re.search(r"sha256=(\w+)", line).group(1)
        elif line.startswith("REPLAY "):
            res["replay"] = dict(re.findall(r" (\w+)=(\S+)", line))
        elif line.startswith("MAINTAIN "):
            res["maintain"] = dict(re.findall(r" (\w+)=(\S+)", line))
        elif line.startswith("SUMMARY "):
            res["ok"] = line.strip() == "SUMMARY status=OK"
    rows = (folder / "checkpoints.tsv").read_text().splitlines()
    head = rows[0].split("\t")
    res["cp"] = [dict(zip(head, r.split("\t"))) for r in rows[1:]]
    fr = {}
    with gzip.open(folder / "filter.tsv.gz", "rt") as f:
        cols = f.readline().rstrip("\n").split("\t")
        for line in f:
            v = dict(zip(cols, line.rstrip("\n").split("\t")))
            c = fr.setdefault(int(v["checkpoint"]), [0.0, 0, 0, 0])
            c[0] += int(v["good"]) / int(v["want"])
            c[1] += 1
            c[2] += int(v["hits"]) < 10 and int(v["allowed"]) >= 10
            c[3] += int(v["distances"])
    res["filter"] = fr
    return res


def figures(r):
    rp = r["replay"]
    lost = [int(c["lost"]) / int(c["selfQueried"]) if int(c["selfQueried"]) else 0.0 for c in r["cp"]]
    frec = [r["filter"][i][0] / r["filter"][i][1] for i in sorted(r["filter"])]
    fsearches = sum(v[1] for v in r["filter"].values())
    return {
        "lost": lost,
        "frec": frec,
        "short": sum(v[2] for v in r["filter"].values()),
        "fdist": sum(v[3] for v in r["filter"].values()) / fsearches,
        "udist": int(rp["searchDistances"]) / int(rp["checkpointSearches"]),
        "wdist": int(rp["writeDistances"]),
        "writes": int(rp["added"]) + int(rp["deleted"]),
        "mean": float(rp["recallChurnMean"]),
        "final": float(rp["recallFinal"]),
        "viol": rp["violations"],
        "unreached": max(int(c["unreached"]) for c in r["cp"]),
        "cross": float(r["cp"][-1]["crossClusterShare"]),
        "maintain": r["maintain"],
        "sha": r["sha"],
        "ok": r.get("ok", False),
    }


def judge(cell):
    a, e, g, b = (cell[x] for x in ARMS)
    out = {}
    out["b1"] = max(x - y for x, y in zip(a["lost"], b["lost"]))
    out["b1ok"] = out["b1"] <= 0.002 + 1e-12
    out["b2f"] = min(x - y for x, y in zip(a["frec"], b["frec"]))
    out["b2m"] = a["mean"] - b["mean"]
    out["b2e"] = a["final"] - b["final"]
    out["b2ok"] = out["b2f"] >= -0.01 - 1e-12 and a["short"] == 0 and out["b2m"] >= -0.005 - 1e-12 and out["b2e"] >= -0.01 - 1e-12
    out["b3"] = a["wdist"] / g["wdist"]
    out["b3ok"] = out["b3"] <= 1.25
    out["b4f"] = a["fdist"] / b["fdist"]
    out["b4u"] = a["udist"] / b["udist"]
    out["b4ok"] = out["b4f"] <= 1.1 and out["b4u"] <= 1.1
    eb2f = min(x - y for x, y in zip(e["frec"], b["frec"]))
    out["b5l"] = (max(a["lost"]), max(e["lost"]))
    out["b5f"] = (out["b2f"], eb2f)
    out["b5ok"] = max(a["lost"]) <= max(e["lost"]) + 0.001 + 1e-12 and out["b2f"] >= eb2f - 0.002 - 1e-12
    out["eqratio"] = e["wdist"] / a["wdist"]
    out["viol"] = all(cell[x]["viol"] == "0" and cell[x]["ok"] for x in ARMS)
    out["pass"] = all(out[k] for k in ("b1ok", "b2ok", "b3ok", "b4ok", "b5ok", "viol"))
    # graph-a10 against bars 1 and 2, and the control against them, reported
    for name, x in (("g", g), ("e", e)):
        f = min(p - q for p, q in zip(x["frec"], b["frec"]))
        out[name + "12"] = (max(p - q for p, q in zip(x["lost"], b["lost"])) <= 0.002 + 1e-12 and f >= -0.01 - 1e-12 and x["short"] == 0
                            and x["mean"] - b["mean"] >= -0.005 - 1e-12 and x["final"] - b["final"] >= -0.01 - 1e-12)
    return out


def yes(ok):
    return "holds" if ok else "**fails**"


def main():
    roots = [pathlib.Path(a) for a in sys.argv[1:]]

    def find(name):
        for r in roots:
            if (r / name / "result.txt").exists():
                return r / name
        return roots[0] / name
    cells, missing = {}, []
    for data in ("gen", "pool"):
        for rows in ("10000", "100000"):
            for seed in ("1", "2", "3"):
                cell = {}
                for arm in ARMS:
                    folder = find(f"in-place-judge-{data}-{rows}-{arm}-seed-{seed}")
                    if (folder / "result.txt").exists() and (folder / "filter.tsv.gz").exists():
                        cell[arm] = figures(load(folder))
                    else:
                        missing.append(folder.name)
                if len(cell) == len(ARMS):
                    cells[(data, rows, seed)] = cell
    print("## Calibration of the control (seed 4, 10,000 rows, not judged)\n")
    print("| Data | Arm | Trigger | Distances per write | Times `graph-a10-ipd` |")
    print("|---|---|---|---|---|")
    for data in ("gen", "pool"):
        base = None
        lad = []
        for folder in sorted(f for r in roots for f in r.glob(f"in-place-calibrate-{data}-10000-*-seed-4")):
            if not (folder / "result.txt").exists():
                continue
            r = load(folder)
            f = figures(r)
            if r["head"]["arm"] == "graph-a10-ipd":
                base = f
            lad.append((r["head"]["arm"], float(r["head"]["consolidateAt"]), f))
        for arm, at, f in sorted(lad, key=lambda x: (x[0] != "graph-a10-ipd", -x[1])):
            print(f"| {data} | `{arm}` | {at:g} | {f['wdist'] / f['writes']:,.0f} | {f['wdist'] / base['wdist']:.3f} |")
    print("\n## Bars per cell (`graph-a10-ipd`)\n")
    print("| Data | Rows | Seed | 1. Lost share minus `rebuild`, worst checkpoint (at most +0.002) | 2. Filtered recall minus `rebuild`, worst checkpoint (at least -0.01) / short answers | 2. `recallChurnMean` / `recallFinal` minus `rebuild` (-0.005 / -0.01) | 3. Write distances times `graph-a10` (at most 1.25) | 4. Distances per filtered / unfiltered search times `rebuild` (at most 1.1) | 5. Worst lost share, arm / control (+0.001); worst filtered difference, arm / control (-0.002) | Control's write distances times the arm's | Passes |")
    print("|---|---|---|---|---|---|---|---|---|---|---|")
    passed = True
    for (data, rows, seed), cell in cells.items():
        j = judge(cell)
        passed &= j["pass"]
        a = cell["graph-a10-ipd"]
        print(f"| {data} | {int(rows):,} | {seed} | {j['b1']:+.4f} ({yes(j['b1ok'])}) | {j['b2f']:+.4f} / {a['short']} ({yes(j['b2ok'])}) | {j['b2m']:+.4f} / {j['b2e']:+.4f} | {j['b3']:.3f} ({yes(j['b3ok'])}) | {j['b4f']:.3f} / {j['b4u']:.3f} ({yes(j['b4ok'])}) | {j['b5l'][0]:.4f} / {j['b5l'][1]:.4f}; {j['b5f'][0]:+.4f} / {j['b5f'][1]:+.4f} ({yes(j['b5ok'])}) | {j['eqratio']:.3f} | {'yes' if j['pass'] else 'no'} |")
    print(f"\nCells judged: {len(cells)} of 12. Jobs missing: {len(missing)}" + (" (" + ", ".join(missing) + ")" if missing else ""))
    print(f"S25 passes: {'yes' if passed and len(cells) == 12 else 'no'}")
    print("\n## Reported, not judged\n")
    print("| Data | Rows | Seed | Arm | Worst lost share | Lowest filtered recall | Filtered recall, mean | `recallChurnMean` | Distances per write | Per filtered search | Per unfiltered search | Most unreached rows | Cross-cluster share, last checkpoint | Consolidations | In-neighbours found / lists that held the node | Runbook SHA-256 |")
    print("|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|")
    for (data, rows, seed), cell in cells.items():
        for arm in ARMS:
            f = cell[arm]
            m = f["maintain"]
            found = f"{int(m['ipdInFound']) / int(m['ipdInTrue']):.3f}" if m.get("ipd") == "on" and int(m.get("ipdInTrue", 0)) else ""
            print(f"| {data} | {int(rows):,} | {seed} | `{arm}` | {max(f['lost']):.4f} | {min(f['frec']):.4f} | {sum(f['frec']) / len(f['frec']):.4f} | {f['mean']:.4f} | {f['wdist'] / f['writes']:,.0f} | {f['fdist']:,.0f} | {f['udist']:,.0f} | {f['unreached']:,} | {f['cross']:.4f} | {m.get('consolidations', '')} | {found} | `{f['sha'][:12]}` |")
    print("\n## graph-a10 and the control against bars 1 and 2\n")
    print("| Data | Rows | Seed | `graph-a10` holds 1 and 2 | `graph-a10-eq` holds 1 and 2 |")
    print("|---|---|---|---|---|")
    for (data, rows, seed), cell in cells.items():
        j = judge(cell)
        print(f"| {data} | {int(rows):,} | {seed} | {'yes' if j['g12'] else 'no'} | {'yes' if j['e12'] else 'no'} |")


if __name__ == "__main__":
    main()
