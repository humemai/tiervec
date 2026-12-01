#!/usr/bin/env python3
"""analyze.py PHASE OUTDIR: parse the runs of the third #169 study (tiervec results/169/README.md, "Third study") and apply its rules.
Arm A is today's main (the fixed lane order of #105, computed with slice), arm B is the same code with VKern.java of PR #214 (the same
order with a shuffle and four lane reads), arm Z is A again. Standard library only. study.py imports it and writes OUTDIR/analysis.txt
with it; run by hand it prints the same text. Exit status: 0 every figure read, 3 a figure not read. PHASE smoke and dry print no figure."""
import json
import math
import random
import re
import sys
from pathlib import Path

FAMS = ("j21", "j25")
WLS = ("micro", "search")
ARMS = ("A", "B", "Z")
CELLS = (("dot", 768), ("l2", 768), ("dotq8", 768), ("dot", 128), ("l2", 128), ("dotq8", 128))
FIGURES = tuple((f"{k}{n}", "micro") for k, n in CELLS) + (("search", "search"),)

# the settings of a run, the same in every phase and as in the first two studies of #169
MICRO = {"warm": 2000, "chunk": 1024, "blocks": 15, "b768": 102_400, "b128": 409_600}
SEARCH = {"n": 20_000, "dim": 128, "queries": 1000, "warm_passes": 10, "timed_passes": 10, "k": 10, "ef": 100}

PHASES = {
    "smoke": {"planned": 1, "cap": 1, "minc": 0, "slots": {"micro": 1, "search": 1}},
    "dry": {"planned": 1, "cap": 1, "minc": 0, "slots": {"micro": 1, "search": 1}},
    "main": {"planned": 24, "cap": 28, "minc": 20, "slots": {"micro": 6, "search": 2}},
}

# the rules (results/169/README.md, "Third study")
FASTER_BELOW = 0.95
SLOWER_ABOVE = 1.05
WIDTH_MAX = 1.05
AA_WITHIN = (0.97, 1.03)
RECALL_BAND = (0.995, 1.005)
THROTTLE_SHARE = 0.01
RESAMPLES = 10_000
SEED = 1


def fields(line: str) -> dict:
    return dict(re.findall(r"(\w+)=(\S+)", line))


def parse(text: str, wl: str) -> dict:
    """The lines of one harness run. Raises ValueError when a line the rules need is missing or unreadable."""
    d: dict = {"ident": None, "params": None, "cells": {}, "bits": {}, "search": None, "gc": None, "end": False}
    for line in text.splitlines():
        head = line.split(" ", 1)[0]
        if head == "IDENT":
            d["ident"] = fields(line)
        elif head == "PARAMS":
            d["params"] = {k: int(v) for k, v in fields(line).items()}
        elif head == "BITS":
            f = fields(line)
            d["bits"][(f["kernel"], int(f["n"]))] = (f["first"], f["warm"], f["last"])
        elif head == "MICRO":
            f = fields(line)
            d["cells"][f"{f['kernel']}{int(f['n'])}"] = {"ns": float(f["ns"]), "ns_med": float(f["ns_med"]), "calls": int(f["calls"]),
                                                          "alloc": float(f["alloc_b_per_call"])}
        elif head == "GC":
            d["gc"] = {k: int(v) for k, v in fields(line).items()}
        elif head == "SEARCH":
            f = fields(line)
            d["search"] = {"samples": int(f["samples"]), "p50": float(f["p50_ns"]), "p99": float(f["p99_ns"]), "mean": float(f["mean_ns"]),
                           "recall": float(f["recall"]), "build_s": float(f["build_s"])}
        elif line == "END ok":
            d["end"] = True
    if d["ident"] is None or d["params"] is None:
        raise ValueError("no IDENT or PARAMS line")
    if wl == "micro" and (len(d["cells"]) != len(CELLS) or len(d["bits"]) != len(CELLS)):
        raise ValueError(f"{len(d['cells'])} MICRO and {len(d['bits'])} BITS lines, {len(CELLS)} wanted")
    if wl == "search" and d["search"] is None:
        raise ValueError("no SEARCH line")
    return d


def check(d: dict, wl: str, arm: str, want: dict) -> list[str]:
    """Why a parsed run does not count (the job stops); empty when it does. want: jdk, cpus, sha. Every arm has a fixed lane order
    here, so every arm must keep its result bits within its JVM."""
    why = []
    i = d["ident"]
    if not d["end"]:
        why.append("no END ok")
    if i.get("vkern_sha256") != want["sha"]:
        why.append(f"the JVM loaded VKern.class {i.get('vkern_sha256', 'none')[:12]}, arm {arm} expects {want['sha'][:12]}")
    if i.get("jdk") != want["jdk"]:
        why.append(f"the JVM is {i.get('jdk')}, wanted {want['jdk']}")
    if i.get("cpus") != want["cpus"]:
        why.append(f"the JVM ran on the cores {i.get('cpus')}, not {want['cpus']}")
    if i.get("lanes") != "8" or i.get("vector") != "true" or i.get("q8vk") != "true":
        why.append(f"lanes={i.get('lanes')} vector={i.get('vector')} q8vk={i.get('q8vk')}, wanted 8, true, true")
    if wl == "micro":
        got = {k: d["params"].get(k) for k in MICRO}
        if got != MICRO:
            why.append(f"the PARAMS line says {got}")
        for k, n in CELLS:
            c = d["cells"].get(f"{k}{n}")
            calls = MICRO["blocks"] * (MICRO["b768"] if n == 768 else MICRO["b128"])
            if c is None or not c["ns"] > 0 or c["calls"] != calls:
                why.append(f"cell {k}{n} is missing, not positive, or has another number of calls")
            bits = d["bits"].get((k, n))
            if bits is None or len(set(bits)) != 1:
                why.append(f"arm {arm} changed the result bits of {k}{n} within its JVM: {bits}")
    else:
        got = {k: d["params"].get(k) for k in SEARCH}
        if got != SEARCH:
            why.append(f"the PARAMS line says {got}")
        s = d["search"]
        if not s["p50"] > 0 or not 0 < s["recall"] <= 1 or s["samples"] != SEARCH["queries"] * SEARCH["timed_passes"]:
            why.append("the SEARCH line has an impossible value")
    return why


def bits_disagree(parsed: list) -> list[str]:
    """The kernel cells whose result bits differ between the runs of one kernel unit (A, B, and Z compute the same order, so they
    must agree); empty when all agree. parsed: [(run name, parsed run)]."""
    why = []
    for k, n in CELLS:
        seen = {name: d["bits"][(k, n)][0] for name, d in parsed}
        if len(set(seen.values())) > 1:
            why.append(f"{k}{n} bits differ between runs: " + ", ".join(f"{name}={v}" for name, v in sorted(seen.items())))
    return why


def clean(meta: dict) -> bool:
    wall_ms = (meta["t1"] - meta["t0"]) * 1000.0
    for key in ("throttle_ms", "package_throttle_ms"):
        v = meta.get(key)
        if v is None or v > THROTTLE_SHARE * wall_ms:
            return False
    return True


def load_units(out: Path) -> dict:
    """{(round, fam, wl): [run, ...]} of the finished units (units/<name>.done lists the runs of the unit)."""
    units = {}
    for marker in sorted((out / "units").glob("*.done")):
        u = json.loads(marker.read_text())
        runs = []
        for name in u["runs"]:
            meta = json.loads((out / "runs" / f"{name}.meta.json").read_text())
            if meta["rc"] == 0 and not meta["why"]:
                meta["data"] = parse((out / "runs" / f"{name}.txt").read_text(), u["wl"])
            runs.append(meta)
        units[(u["round"], u["fam"], u["wl"])] = runs
    return units


def unit_clean(runs: list, slots: int) -> bool:
    if len(runs) != slots * len(ARMS):
        return False
    return all(r["rc"] == 0 and not r["why"] and clean(r) for r in runs)


def clean_rounds(units: dict, phase: str) -> dict:
    slots = PHASES[phase]["slots"]
    got = {(f, w): [] for f in FAMS for w in WLS}
    for (rnd, fam, wl), runs in units.items():
        if unit_clean(runs, slots[wl]):
            got[(fam, wl)].append(rnd)
    return {k: sorted(v) for k, v in got.items()}


def fewest_clean_rounds(out: Path, phase: str) -> int:
    return min(len(v) for v in clean_rounds(load_units(out), phase).values())


def gmean(values: list) -> float:
    return math.exp(sum(math.log(v) for v in values) / len(values))


def interval(ratios: list) -> tuple:
    """(estimate, lower, upper): the geometric mean of the round ratios and its 95 percent percentile bootstrap interval over rounds."""
    logs = [math.log(r) for r in ratios]
    n = len(logs)
    r = random.Random(SEED)
    means = sorted(sum(r.choices(logs, k=n)) / n for _ in range(RESAMPLES))
    return math.exp(sum(logs) / n), math.exp(means[int(0.025 * RESAMPLES)]), math.exp(means[int(0.975 * RESAMPLES) - 1])


def verdict(n_clean: int, lo: float, hi: float, aalo: float, aahi: float, recall, minc: int) -> tuple:
    """(label, reason). recall is None for a kernel figure, else (B over A, Z over A)."""
    if n_clean == 0:
        return "NOT READ", "no clean round"
    if n_clean < minc:
        return "NOT READ", f"{n_clean} clean rounds, {minc} wanted"
    if not (aalo <= 1.0 <= aahi or (AA_WITHIN[0] <= aalo and aahi <= AA_WITHIN[1])):
        return "NOT READ", f"A/A interval [{aalo:.4f}, {aahi:.4f}] holds neither 1 nor lies within [{AA_WITHIN[0]}, {AA_WITHIN[1]}]"
    if recall is not None:
        for name, v in zip(("B/A", "Z/A"), recall):
            if not RECALL_BAND[0] <= v <= RECALL_BAND[1]:
                return "NOT READ", f"recall ratio {name} {v:.4f} outside [{RECALL_BAND[0]}, {RECALL_BAND[1]}]"
    if hi / lo > WIDTH_MAX:
        return "NOT READ", f"upper over lower {hi / lo:.4f} above {WIDTH_MAX}"
    if hi < FASTER_BELOW:
        return "FASTER", f"upper end below {FASTER_BELOW}"
    if lo > SLOWER_ABOVE:
        return "SLOWER", f"lower end above {SLOWER_ABOVE}"
    return "SAME", f"no difference of 5 percent shown: the interval is neither below {FASTER_BELOW} nor above {SLOWER_ABOVE}"


def value_of(run: dict, figure: str) -> float:
    return run["data"]["search"]["p50"] if figure == "search" else run["data"]["cells"][figure]["ns"]


def median(v: list) -> float:
    s = sorted(v)
    n = len(s)
    return s[n // 2] if n % 2 else (s[n // 2 - 1] + s[n // 2]) / 2


def figure_stats(units: dict, rounds: list, fam: str, wl: str, figure: str) -> dict:
    ratio, aa, a_vals, b_vals, recall_b, recall_z = [], [], [], [], [], []
    for rnd in rounds:
        by = {arm: [r for r in units[(rnd, fam, wl)] if r["arm"] == arm] for arm in ARMS}
        m = {arm: gmean([value_of(r, figure) for r in by[arm]]) for arm in ARMS}
        ratio.append(m["B"] / m["A"])
        aa.append(m["Z"] / m["A"])
        a_vals.append(m["A"])
        b_vals.append(m["B"])
        if wl == "search":
            rec = {arm: gmean([r["data"]["search"]["recall"] for r in by[arm]]) for arm in ARMS}
            recall_b.append(rec["B"] / rec["A"])
            recall_z.append(rec["Z"] / rec["A"])
    return {"ratio": ratio, "aa": aa, "a": a_vals, "b": b_vals, "recall": (gmean(recall_b), gmean(recall_z)) if recall_b else None}


def run_summary(out: Path) -> tuple:
    metas = [json.loads(p.read_text()) for p in sorted((out / "runs").glob("*.meta.json"))]
    failed = [m for m in metas if m["rc"] != 0 or m["why"]]
    unclean = [m for m in metas if m not in failed and not clean(m)]
    return metas, failed, unclean


def rss_line(metas: list) -> str:
    rss = [m.get("max_rss_kb") for m in metas if m.get("max_rss_kb")]
    return f"peak RSS of one JVM: {max(rss) / 1024:.0f} MiB" if rss else "peak RSS of one JVM: not recorded"


def smoke_text(out: Path, phase: str) -> tuple:
    metas, failed, unclean = run_summary(out)
    units = load_units(out)
    lines = [f"{phase.upper()} of the third #169 study: a setup check, never a result; no figure is printed", f"runs: {len(metas)} of {len(FAMS) * len(WLS) * len(ARMS)}"]
    lines.append("failed runs: " + ("none" if not failed else "; ".join(f"{m['name']} rc={m['rc']} {m['why']}" for m in failed)))
    lines.append("unclean runs (throttle rule): " + ("none" if not unclean else ", ".join(m["name"] for m in unclean)))
    for (rnd, fam, wl), runs in sorted(units.items()):
        lines.append(f"unit r{rnd:02d} {fam} {wl}: wall {sum(r['t1'] - r['t0'] for r in runs):.0f} s over {len(runs)} runs, "
                     f"clean {unit_clean(runs, PHASES[phase]['slots'][wl])}")
    lines.append(rss_line(metas))
    ok = not failed and len(metas) == len(FAMS) * len(WLS) * len(ARMS)
    lines.append(f"{phase.upper()} " + ("PASSED" if ok else "FAILED"))
    return 0 if ok else 4, "\n".join(lines) + "\n"


def analyse(out: Path, phase: str) -> tuple:
    if phase in ("smoke", "dry"):
        return smoke_text(out, phase)
    cfg = PHASES[phase]
    units = load_units(out)
    rounds = clean_rounds(units, phase)
    metas, failed, unclean = run_summary(out)
    lines = ["tiervec#169, third study: B = today's main with VKern.java of PR #214 over A = today's main (the order of #105); Z = A again. "
             "Ratios above 1: B is slower.",
             f"runs {len(metas)}, failed {len(failed)}, unclean by the throttle rule {len(unclean)}; {rss_line(metas)}",
             "",
             "| JDK | figure | clean rounds | A | B | B/A [95% interval] | A/A [95% interval] | verdict | why |",
             "| --- | --- | ---: | ---: | ---: | --- | --- | --- | --- |"]
    labels = []
    info = []
    for fam in FAMS:
        for figure, wl in FIGURES:
            got = rounds[(fam, wl)]
            if not got:
                label, why = "NOT READ", "no clean round"
                lines.append(f"| {fam} | {figure} | 0 | | | | | {label} | {why} |")
                labels.append((fam, figure, label))
                continue
            s = figure_stats(units, got, fam, wl, figure)
            est, lo, hi = interval(s["ratio"])
            aa, aalo, aahi = interval(s["aa"])
            label, why = verdict(len(got), lo, hi, aalo, aahi, s["recall"], cfg["minc"])
            labels.append((fam, figure, label))
            read = label != "NOT READ"
            unit = "us" if figure == "search" else "ns"
            scale = 1000.0 if figure == "search" else 1.0
            a_text = f"{median(s['a']) / scale:.2f} {unit}" if read else ""
            b_text = f"{median(s['b']) / scale:.2f} {unit}" if read else ""
            ratio_text = f"{est:.4f} [{lo:.4f}, {hi:.4f}]" if read else "not reported"
            lines.append(f"| {fam} | {figure} | {len(got)} | {a_text} | {b_text} | {ratio_text} | {aa:.4f} [{aalo:.4f}, {aahi:.4f}] | {label} | {why} |")
            if s["recall"] is not None:
                info.append(f"{fam} recall ratio B/A {s['recall'][0]:.5f}, Z/A {s['recall'][1]:.5f}")
    lines += ["", "Information only (never deciding):"] + info
    for fam in FAMS:
        for figure, wl in FIGURES:
            got = rounds[(fam, wl)]
            label = next(x[2] for x in labels if x[0] == fam and x[1] == figure)
            if not got or label == "NOT READ":
                continue
            by = {arm: [r for rnd in got for r in units[(rnd, fam, wl)] if r["arm"] == arm] for arm in ARMS}
            if wl == "micro":
                alloc = {arm: median([r["data"]["cells"][figure]["alloc"] for r in by[arm]]) for arm in ARMS}
                info_line = f"{fam} {figure}: bytes allocated per call (median over runs) A {alloc['A']:.2f}, B {alloc['B']:.2f}, Z {alloc['Z']:.2f}"
            else:
                p99 = {arm: median([r["data"]["search"]["p99"] for r in by[arm]]) / 1000 for arm in ARMS}
                mean = {arm: median([r["data"]["search"]["mean"] for r in by[arm]]) / 1000 for arm in ARMS}
                build = {arm: median([r["data"]["search"]["build_s"] for r in by[arm]]) for arm in ARMS}
                info_line = (f"{fam} search (medians over runs): p99 us A {p99['A']:.1f}, B {p99['B']:.1f}; mean us A {mean['A']:.1f}, B {mean['B']:.1f}; "
                             f"build s A {build['A']:.2f}, B {build['B']:.2f}")
            lines.append(info_line)
    groups = {name: [x for x in labels if x[2] == name] for name in ("FASTER", "SAME", "SLOWER", "NOT READ")}
    lines += ["", f"figures: {len(labels)}; " + "; ".join(f"{name} {len(g)}" for name, g in groups.items())]
    for name, group in groups.items():
        if group and name != "SAME":
            lines.append(f"{name}: " + ", ".join(f"{f} {g}" for f, g, _ in group))
    if groups["NOT READ"]:
        lines.append("outcome: INCOMPLETE (a figure is not read: one unchanged rerun of the whole study, OUT=main-r2; nothing is decided from this run)")
        code = 3
    elif groups["SLOWER"]:
        lines.append("outcome: B SLOWER (a figure is slower with the order of PR #214: it is not merged on this result)")
        code = 0
    elif groups["FASTER"]:
        lines.append("outcome: B FASTER (no figure slower, at least one faster: the form of PR #214 is the faster way to the same bits on this machine)")
        code = 0
    else:
        lines.append("outcome: NO DIFFERENCE (no figure shows a difference of 5 percent: speed on this machine does not choose between the two forms)")
        code = 0
    return code, "\n".join(lines) + "\n"


def main() -> int:
    phase, out = sys.argv[1], Path(sys.argv[2]).resolve()
    code, text = analyse(out, phase)
    print(text, end="")
    return code


if __name__ == "__main__":
    sys.exit(main())
