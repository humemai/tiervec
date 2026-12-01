#!/usr/bin/env python3
"""report.py PHASE OUTDIR: parse the runs of the vkern169 study and apply the rules of PREREG.md. Standard library only.
study.py imports it and writes OUTDIR/analysis.txt with it; run by hand it prints the same text. Exit status: 0 every figure read,
2 a figure INVALID, 3 a figure WEAK (and none INVALID). PHASE smoke prints no figure at all."""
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

# the settings of a run, the same in the smoke and in the study
MICRO = {"warm": 2000, "chunk": 1024, "blocks": 15, "b768": 102_400, "b128": 409_600}
SEARCH = {"n": 20_000, "dim": 128, "queries": 1000, "warm_passes": 10, "timed_passes": 10, "k": 10, "ef": 100}

PHASES = {
    "smoke": {"planned": 1, "cap": 1, "minc": 0, "slots": {"micro": 1, "search": 1}},
    "main": {"planned": 24, "cap": 28, "minc": 20, "slots": {"micro": 6, "search": 2}},
}

# the rules (PREREG.md section 5)
MARGIN = 1.03
AA_BAND = (0.97, 1.03)
RECALL_BAND = (0.995, 1.005)
WIDTH_ANY = 1.15
WIDTH_AT_MARGIN = 1.05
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
    """Why a parsed run does not count (a harness check: the job stops); empty when it does. want: jdk, cpus, sha."""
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
            if arm == "B":
                bits = d["bits"].get((k, n))
                if bits is None or len(set(bits)) != 1:
                    why.append(f"arm B changed the result bits of {k}{n}: {bits}")
    else:
        got = {k: d["params"].get(k) for k in SEARCH}
        if got != SEARCH:
            why.append(f"the PARAMS line says {got}")
        s = d["search"]
        if not s["p50"] > 0 or not 0 < s["recall"] <= 1 or s["samples"] != SEARCH["queries"] * SEARCH["timed_passes"]:
            why.append("the SEARCH line has an impossible value")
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


def verdict(n_clean: int, est: float, lo: float, hi: float, aa: float, recall: tuple, minc: int) -> tuple:
    """(label, reason). recall is None for a kernel figure, else (B over A, Z over A)."""
    if n_clean == 0:
        return "WEAK", "no clean round"
    if not AA_BAND[0] <= aa <= AA_BAND[1]:
        return "INVALID", f"A/A estimate {aa:.4f} outside [{AA_BAND[0]}, {AA_BAND[1]}]"
    if recall is not None:
        for name, v in zip(("B/A", "Z/A"), recall):
            if not RECALL_BAND[0] <= v <= RECALL_BAND[1]:
                return "INVALID", f"recall ratio {name} {v:.4f} outside [{RECALL_BAND[0]}, {RECALL_BAND[1]}]"
    if n_clean < minc:
        return "WEAK", f"{n_clean} clean rounds, {minc} wanted"
    width = hi / lo
    if width > WIDTH_ANY:
        return "WEAK", f"upper over lower {width:.4f} above {WIDTH_ANY}"
    if lo <= MARGIN < hi and width > WIDTH_AT_MARGIN:
        return "WEAK", f"the interval contains {MARGIN} and upper over lower {width:.4f} is above {WIDTH_AT_MARGIN}"
    if lo > MARGIN:
        return "COST", f"lower end above {MARGIN}"
    if hi <= MARGIN:
        return "WITHIN", f"upper end at most {MARGIN}" + (", faster" if hi < 1 else "")
    return "AT THE MARGIN", f"the interval contains {MARGIN} and is narrow"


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


def smoke_text(out: Path) -> tuple:
    metas, failed, unclean = run_summary(out)
    units = load_units(out)
    lines = ["SMOKE of vkern169: a setup check, never a result; no figure is printed", f"runs: {len(metas)} of {len(FAMS) * len(WLS) * len(ARMS)}"]
    lines.append("failed runs: " + ("none" if not failed else "; ".join(f"{m['name']} rc={m['rc']} {m['why']}" for m in failed)))
    lines.append("unclean runs (throttle rule): " + ("none" if not unclean else ", ".join(m["name"] for m in unclean)))
    for (rnd, fam, wl), runs in sorted(units.items()):
        lines.append(f"unit r{rnd:02d} {fam} {wl}: wall {sum(r['t1'] - r['t0'] for r in runs):.0f} s over {len(runs)} runs, "
                     f"clean {unit_clean(runs, PHASES['smoke']['slots'][wl])}")
    ok = not failed and len(metas) == len(FAMS) * len(WLS) * len(ARMS)
    lines.append("SMOKE " + ("PASSED" if ok else "FAILED"))
    return 0 if ok else 4, "\n".join(lines) + "\n"


def analyse(out: Path, phase: str) -> tuple:
    if phase == "smoke":
        return smoke_text(out)
    cfg = PHASES[phase]
    units = load_units(out)
    rounds = clean_rounds(units, phase)
    metas, failed, unclean = run_summary(out)
    lines = ["vkern169b (tiervec#169): cheaper fixed-order lane sum, B = merge of #105 with the new VKern.java over A = the parent of #105; Z = A again. Ratios above 1: B is slower.",
             f"runs {len(metas)}, failed {len(failed)}, unclean by the throttle rule {len(unclean)}",
             "",
             "| JDK | figure | clean rounds | A | B | B/A [95% interval] | upper/lower | A/A [95% interval] | verdict | why |",
             "| --- | --- | ---: | ---: | ---: | --- | ---: | --- | --- | --- |"]
    labels = []
    info = []
    for fam in FAMS:
        for figure, wl in FIGURES:
            got = rounds[(fam, wl)]
            if not got:
                label, why = "WEAK", "no clean round"
                lines.append(f"| {fam} | {figure} | 0 | | | | | | {label} | {why} |")
                labels.append((fam, figure, label))
                continue
            s = figure_stats(units, got, fam, wl, figure)
            est, lo, hi = interval(s["ratio"])
            aa, aalo, aahi = interval(s["aa"])
            label, why = verdict(len(got), est, lo, hi, aa, s["recall"], cfg["minc"])
            labels.append((fam, figure, label))
            read = label not in ("WEAK", "INVALID")
            unit = "us" if figure == "search" else "ns"
            scale = 1000.0 if figure == "search" else 1.0
            a_text = f"{median(s['a']) / scale:.2f} {unit}" if read else ""
            b_text = f"{median(s['b']) / scale:.2f} {unit}" if read else ""
            ratio_text = f"{est:.4f} [{lo:.4f}, {hi:.4f}]" if read else "not reported"
            width_text = f"{hi / lo:.4f}" if read else ""
            lines.append(f"| {fam} | {figure} | {len(got)} | {a_text} | {b_text} | {ratio_text} | {width_text} | {aa:.4f} [{aalo:.4f}, {aahi:.4f}] | {label} | {why} |")
            if s["recall"] is not None:
                info.append(f"{fam} recall ratio B/A {s['recall'][0]:.5f}, Z/A {s['recall'][1]:.5f}")
    lines += ["", "Information only (never deciding):"] + info
    for fam in FAMS:
        for figure, wl in FIGURES:
            got = rounds[(fam, wl)]
            label = next(x[2] for x in labels if x[0] == fam and x[1] == figure)
            if not got or label in ("WEAK", "INVALID"):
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
    bad = [x for x in labels if x[2] == "INVALID"]
    weak = [x for x in labels if x[2] == "WEAK"]
    cost = [x for x in labels if x[2] == "COST"]
    margin = [x for x in labels if x[2] == "AT THE MARGIN"]
    lines += ["", f"figures: {len(labels)}; read {len(labels) - len(bad) - len(weak)}; COST {len(cost)}; AT THE MARGIN {len(margin)}; "
                  f"WITHIN {len(labels) - len(bad) - len(weak) - len(cost) - len(margin)}; WEAK {len(weak)}; INVALID {len(bad)}"]
    for name, group in (("COST", cost), ("AT THE MARGIN", margin), ("WEAK", weak), ("INVALID", bad)):
        if group:
            lines.append(f"{name}: " + ", ".join(f"{f} {g}" for f, g, _ in group))
    if bad or weak:
        lines.append("STUDY NOT COMPLETE: the figures above that are WEAK or INVALID report nothing (PREREG.md section 8: one unchanged rerun of the whole study).")
    else:
        lines.append("STUDY VALID: every figure is read.")
    code = 2 if bad else 3 if weak else 0
    return code, "\n".join(lines) + "\n"


def main() -> int:
    phase, out = sys.argv[1], Path(sys.argv[2]).resolve()
    code, text = analyse(out, phase)
    print(text, end="")
    return code


if __name__ == "__main__":
    sys.exit(main())
