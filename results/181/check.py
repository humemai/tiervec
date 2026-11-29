#!/usr/bin/env python3
"""check.py DIR: read the run files of DIR (runs/, units/, ident.json) against the rules posted on humemai/tiervec#181, without report.py.

Prints the validity conditions, the verdict of each of the 8 figures, and how far the runs of the unchanged code (arms A and Z) lie apart,
with a rough chance that an unchanged rerun reads all 8 figures. No ratio of B over A is printed. Standard library only. Written after the
run: report.py is the judging script of the study, this is a second reading of the same rules."""
import json
import math
import random
import re
import sys
from collections import Counter
from datetime import datetime, timezone
from pathlib import Path

out = Path(sys.argv[1])
POSTED = datetime(2026, 11, 27, 19, 43, 53, tzinfo=timezone.utc).timestamp()
JDK = {"j21": "21.0.12+8-LTS", "j25": "25.0.5+8-LTS"}
SLOTS = {"rows10k": 2, "rows100k": 1}
ROWS = {"rows10k": 10_000, "rows100k": 100_000}
FLAGS = ["-Xms4g", "-Xmx4g", "-XX:+AlwaysPreTouch", "--add-modules", "jdk.incubator.vector"]
FIGURES = [("write10k", "rows10k", "write_ns_per_row"), ("search10k", "rows10k", "search_p50_ns"),
           ("write100k", "rows100k", "write_ns_per_row"), ("search100k", "rows100k", "search_p50_ns")]
sha = json.loads((out / "ident.json").read_text())["sha"]


def lines(text, head):
    return [dict(re.findall(r"(\w+)=(\S+)", x)) for x in text.splitlines() if x.split(" ", 1)[0] == head]


runs, bad = {}, []
for path in sorted((out / "runs").glob("*.meta.json")):
    m = json.loads(path.read_text())
    text = (out / "runs" / f"{m['name']}.txt").read_text()
    ident, state, bits = lines(text, "IDENT")[0], lines(text, "STATE"), lines(text, "BITS")[0]
    values = {v["name"]: float(v["v"]) for v in lines(text, "VALUE")}
    code = "B" if m["arm"] == "B" else "A"
    wall_ms = (m["t1"] - m["t0"]) * 1000
    argv = m["argv"]
    checks = {
        "finished": m["rc"] == 0 and not m["why"] and text.rstrip().endswith("END ok"),
        "class of its arm": ident["lib_sha256"] == sha[code] and argv[argv.index("-cp") + 1].endswith(f"classes-{code}"),
        "chunk length of its arm": len(state) == 1 and state[0]["chunk"] == ("64" if code == "B" else "1024"),
        "every row held": state[0]["rows"] == state[0]["size"] == str(ROWS[m["wl"]]) and state[0]["tombstones"] == "0",
        "JDK": ident["jdk"] == JDK[m["fam"]] and f"/jdk{m['fam'][1:]}/" in argv[0],
        "cores": ident["cpus"] == m["cpus"] == "0,2",
        "settings": argv[1:6] == FLAGS and f"-Dp.rows={ROWS[m['wl']]}" in argv and "-Dp.dim=768" in argv and "-Dp.k=10" in argv
        and "-Dp.ef=100" in argv,
        "Vector API, 8 lanes, G1": ident["lanes"] == "8" and ident["vector"] == "true" and ident["gc"].startswith("G1"),
        "answers stable inside the run": bits["first"] == bits["last"],
    }
    bad += [f"{m['name']}: {k}" for k, ok in checks.items() if not ok]
    share = max(m["throttle_ms"], m["package_throttle_ms"]) / wall_ms
    runs[m["name"]] = dict(m, values=values, bits=bits["first"], share=share, wall=wall_ms / 1000)

units = {}
for path in sorted((out / "units").glob("*.done")):
    u = json.loads(path.read_text())
    units[(u["round"], u["fam"], u["wl"])] = [runs[n] for n in u["runs"]]

rounds = sorted({k[0] for k in units})
print(f"runs: {len(runs)} (rules: {len(rounds)} rounds x 2 JDKs x (2 + 1) JVMs x 3 arms = {len(rounds) * 2 * 3 * 3}); "
      f"units: {len(units)}; rounds {rounds[0]} to {rounds[-1]}")
for k, us in units.items():
    if Counter(r["arm"] for r in us) != Counter({a: SLOTS[k[2]] for a in "ABZ"}):
        bad.append(f"unit {k}: arms {Counter(r['arm'] for r in us)}")
print("checks that failed: " + ("none" if not bad else "; ".join(bad)))
for fam in JDK:
    for wl in SLOTS:
        got = {r["bits"] for r in runs.values() if r["fam"] == fam and r["wl"] == wl}
        print(f"distinct answer checksums, {fam} {wl}, all arms: {len(got)}")
        orders = Counter()
        for k, us in units.items():
            if k[1:] == (fam, wl):
                seq = [r["arm"] for r in sorted(us, key=lambda r: r["t0"])]
                orders.update("".join(seq[i:i + 3]) for i in range(0, len(seq), 3))
        print(f"arm orders, {fam} {wl}: " + ", ".join(f"{o} {n}" for o, n in sorted(orders.items())))
ordered = sorted(runs.values(), key=lambda r: r["t0"])
overlap = sum(1 for a, b in zip(ordered, ordered[1:]) if b["t0"] < a["t1"])
fmt = "%Y-%m-%d %H:%M:%S UTC"
print(f"first run started {datetime.fromtimestamp(ordered[0]['t0'], timezone.utc):{fmt}}, last ended "
      f"{datetime.fromtimestamp(ordered[-1]['t1'], timezone.utc):{fmt}}; after the rules were posted: {ordered[0]['t0'] > POSTED}; "
      f"overlapping runs: {overlap}")
print(f"largest throttle share of a run: {max(r['share'] for r in runs.values()):.4%} (limit 1%)")


def gmean(v):
    return math.exp(sum(map(math.log, v)) / len(v))


def estimate(ratios, resamples=10_000, seed=1):
    logs = [math.log(x) for x in ratios]
    n, r = len(logs), random.Random(seed)
    means = sorted(sum(r.choices(logs, k=n)) / n for _ in range(resamples))
    return math.exp(sum(logs) / n), math.exp(means[int(0.025 * resamples)]), math.exp(means[int(0.975 * resamples) - 1])


def verdict(n, lo, hi, aa):
    if not 0.97 <= aa <= 1.03:
        return "INVALID"
    if n < 15 or hi / lo > 1.15 or (lo <= 1.03 <= hi and hi / lo > 1.05):
        return "WEAK"
    if lo > 1.03:
        return "COST"
    if hi <= 1.03:
        return "WITHIN"
    return "AT THE MARGIN"


print("\n| JDK | figure | clean rounds | A/A estimate | verdict |\n| --- | --- | ---: | ---: | --- |")
spread = []
for fam in JDK:
    for figure, wl, value in FIGURES:
        b_a, z_a = [], []
        for rnd in rounds:
            us = units[(rnd, fam, wl)]
            if any(r["share"] > 0.01 or r["rc"] != 0 for r in us):
                continue
            arm = {a: gmean([r["values"][value] for r in us if r["arm"] == a]) for a in "ABZ"}
            b_a.append(arm["B"] / arm["A"])
            z_a.append(arm["Z"] / arm["A"])
        aa = estimate(z_a)[0]
        _, lo, hi = estimate(b_a)
        print(f"| {fam} | {figure} | {len(b_a)} | {aa:.4f} | {verdict(len(b_a), lo, hi, aa)} |")
        logs = [math.log(x) for x in z_a]
        mean = sum(logs) / len(logs)
        sd = math.sqrt(sum((x - mean) ** 2 for x in logs) / (len(logs) - 1))
        same = sorted(r["values"][value] for r in runs.values() if r["fam"] == fam and r["wl"] == wl and r["arm"] in "AZ")
        mid = (same[(len(same) - 1) // 2] + same[len(same) // 2]) / 2
        spread.append((fam, figure, SLOTS[wl], sd / math.sqrt(2 / SLOTS[wl]), same[0] / mid, same[-1] / mid,
                       sum(x > 1.10 * mid for x in same), len(same)))

# The chance of a read figure in an unchanged rerun, as the sizing of the study did it: a true ratio of 1.00, normal spread in logs, the
# spread of one run taken from Z/A of this run, 18 rounds. The figures are treated as independent, which they are not.
STUDIES, RESAMPLES = 2000, 300
print("\n| JDK | figure | spread of one run (from Z/A) | fastest / median, A and Z | slowest / median | runs over 1.10 x median | "
      "chance read |\n| --- | --- | ---: | ---: | ---: | ---: | ---: |")
every = 1.0
for fam, figure, k, s, low, high, over, total in spread:
    rng = random.Random(f"{fam}.{figure}")
    se, read = s / math.sqrt(k), 0
    for _ in range(STUDIES):
        b_a, z_a = [], []
        for _ in range(18):
            a, b, z = rng.gauss(0, se), rng.gauss(0, se), rng.gauss(0, se)
            b_a.append(math.exp(b - a))
            z_a.append(math.exp(z - a))
        _, lo, hi = estimate(b_a, RESAMPLES)
        read += verdict(18, lo, hi, gmean(z_a)) not in ("WEAK", "INVALID")
    every *= read / STUDIES
    print(f"| {fam} | {figure} | {s:.1%} | {low:.3f} | {high:.3f} | {over} of {total} | {read / STUDIES:.0%} |")
print(f"chance that all 8 are read, as a product of the 8: {every:.2%} ({STUDIES} simulated studies per figure)")
