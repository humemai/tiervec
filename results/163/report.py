#!/usr/bin/env python3
"""report.py PHASE OUTDIR: parse the runs of this study and apply the rules of PREREG.md. Standard library only; what differs between studies is
in spec.py. study.py imports it and writes OUTDIR/analysis.txt with it; run by hand it prints the same text. Exit status: 0 every figure read
(smoke: passed), 3 a figure WEAK, 6 a figure INVALID, 4 smoke failed, 7 incomplete (the planned rounds are not finished: no figure is printed).
PHASE smoke prints no figure at all."""
import json
import math
import random
import re
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import spec  # noqa: E402  (the kit's own file, covered by SHA256SUMS)


def fields(line: str) -> dict:
    return dict(re.findall(r"(\w+)=(\S+)", line))


def parse(text: str) -> dict:
    """The lines of one harness run. Raises ValueError when a line the rules need is missing."""
    d: dict = {"ident": None, "params": None, "states": [], "bits": None, "values": {}, "info": {}, "end": False}
    for line in text.splitlines():
        head = line.split(" ", 1)[0]
        if head == "IDENT":
            d["ident"] = fields(line)
        elif head == "PARAMS":
            d["params"] = fields(line)
        elif head == "STATE":
            d["states"].append(fields(line))
        elif head == "BITS":
            d["bits"] = fields(line)
        elif head == "VALUE":
            f = fields(line)
            d["values"][f["name"]] = float(f["v"])
        elif head == "INFO":
            d["info"].update(fields(line))
        elif line == "END ok":
            d["end"] = True
    if d["ident"] is None or d["params"] is None or d["bits"] is None or not d["states"]:
        raise ValueError("no IDENT, PARAMS, STATE or BITS line")
    return d


def check(d: dict, wl: str, arm: str, want: dict) -> list:
    """Why a parsed run does not count (a harness check: the job stops); empty when it does. want: jdk, cpus, sha."""
    why = []
    i = d["ident"]
    if not d["end"]:
        why.append("no END ok")
    if i.get("lib_sha256") != want["sha"]:
        why.append(f"the JVM loaded the key class {i.get('lib_sha256', 'none')[:12]}, arm {arm} expects {want['sha'][:12]}")
    if i.get("jdk") != want["jdk"]:
        why.append(f"the JVM is {i.get('jdk')}, wanted {want['jdk']}")
    if i.get("cpus") != want["cpus"]:
        why.append(f"the JVM ran on the cores {i.get('cpus')}, not {want['cpus']}")
    if i.get("lanes") != "8" or i.get("vector") != "true":
        why.append(f"lanes={i.get('lanes')} vector={i.get('vector')}, wanted 8 and true")
    if not i.get("gc", "").startswith("G1"):
        why.append(f"the collector is {i.get('gc')}, wanted G1")
    if d["params"] != spec.params(wl):
        why.append(f"the PARAMS line says {d['params']}")
    if d["states"] != spec.states(wl, arm):
        why.append(f"the STATE lines say {d['states']}, wanted {spec.states(wl, arm)}")
    if d["bits"].get("first") is None or d["bits"].get("first") != d["bits"].get("last"):
        why.append(f"the answers changed inside the run: {d['bits']}")
    names = spec.WORKLOADS[wl]["values"]
    if sorted(d["values"]) != sorted(names) or not all(v > 0 for v in d["values"].values()):
        why.append(f"the VALUE lines are {d['values']}, wanted positive values of {list(names)}")
    return why


def clean(meta: dict) -> bool:
    wall_ms = (meta["t1"] - meta["t0"]) * 1000.0
    for key in ("throttle_ms", "package_throttle_ms"):
        v = meta.get(key)
        if v is None or v > spec.THROTTLE_SHARE * wall_ms:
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
                meta["data"] = parse((out / "runs" / f"{name}.txt").read_text())
            runs.append(meta)
        units[(u["round"], u["fam"], u["wl"])] = runs
    return units


def unit_clean(runs: list, slots: int) -> bool:
    if len(runs) != slots * len(spec.ARMS):
        return False
    return all(r["rc"] == 0 and not r["why"] and clean(r) for r in runs)


def clean_rounds(units: dict, phase: str) -> dict:
    got = {(f, w): [] for f in spec.FAMS for w in spec.WORKLOADS}
    for (rnd, fam, wl), runs in units.items():
        if unit_clean(runs, spec.WORKLOADS[wl]["slots"][phase]):
            got[(fam, wl)].append(rnd)
    return {k: sorted(v) for k, v in got.items()}


def fewest_clean_rounds(out: Path, phase: str) -> int:
    return min(len(v) for v in clean_rounds(load_units(out), phase).values())


def unfinished_planned(units: dict, phase: str) -> list:
    """The units of the planned rounds that have no marker."""
    return [(r, f, w) for r in range(1, spec.PHASES[phase]["planned"] + 1) for f in spec.FAMS for w in spec.WORKLOADS if (r, f, w) not in units]


def gmean(values: list) -> float:
    return math.exp(sum(math.log(v) for v in values) / len(values))


def interval(ratios: list, resamples: int = spec.RESAMPLES) -> tuple:
    """(estimate, lower, upper): the geometric mean of the round ratios and its 95 percent percentile bootstrap interval over rounds."""
    logs = [math.log(r) for r in ratios]
    n = len(logs)
    r = random.Random(spec.SEED)
    means = sorted(sum(r.choices(logs, k=n)) / n for _ in range(resamples))
    return math.exp(sum(logs) / n), math.exp(means[int(0.025 * resamples)]), math.exp(means[int(0.975 * resamples) - 1])


def verdict(n_clean: int, lo: float, hi: float, aa: float, minc: int) -> tuple:
    """(label, reason), the rules in the order of PREREG.md."""
    low, high = spec.AA_BAND
    margin = spec.MARGIN
    if n_clean == 0:
        return "WEAK", "no clean round"
    if not low <= aa <= high:
        return "INVALID", f"A/A estimate {aa:.4f} outside [{low}, {high}]"
    if n_clean < minc:
        return "WEAK", f"{n_clean} clean rounds, {minc} wanted"
    width = hi / lo
    if width > spec.WIDTH_ANY:
        return "WEAK", f"upper over lower {width:.4f} above {spec.WIDTH_ANY}"
    if lo <= margin < hi and width > spec.WIDTH_AT_MARGIN:
        return "WEAK", f"the interval contains {margin} and upper over lower {width:.4f} is above {spec.WIDTH_AT_MARGIN}"
    if lo > margin:
        return "COST", f"lower end above {margin}"
    if hi <= margin:
        return "WITHIN", f"upper end at most {margin}" + (", faster" if hi < 1 else "")
    return "AT THE MARGIN", f"the interval contains {margin} and is narrow"


def median(v: list) -> float:
    s = sorted(v)
    n = len(s)
    return s[n // 2] if n % 2 else (s[n // 2 - 1] + s[n // 2]) / 2


def figure_stats(units: dict, rounds: list, fam: str, wl: str, value: str) -> dict:
    ratio, aa, a_vals, b_vals = [], [], [], []
    for rnd in rounds:
        m = {arm: gmean([r["data"]["values"][value] for r in units[(rnd, fam, wl)] if r["arm"] == arm]) for arm in spec.ARMS}
        ratio.append(m["B"] / m["A"])
        aa.append(m["Z"] / m["A"])
        a_vals.append(m["A"])
        b_vals.append(m["B"])
    return {"ratio": ratio, "aa": aa, "a": a_vals, "b": b_vals}


def run_summary(out: Path) -> tuple:
    metas = [json.loads(p.read_text()) for p in sorted((out / "runs").glob("*.meta.json"))]
    failed = [m for m in metas if m["rc"] != 0 or m["why"]]
    unclean = [m for m in metas if m not in failed and not clean(m)]
    return metas, failed, unclean


def smoke_text(out: Path) -> tuple:
    metas, failed, unclean = run_summary(out)
    units = load_units(out)
    expected = len(spec.FAMS) * sum(w["slots"]["smoke"] for w in spec.WORKLOADS.values()) * len(spec.ARMS)
    lines = [f"SMOKE of {spec.KIT}: a setup check, never a result; no figure is printed", f"runs: {len(metas)} of {expected}"]
    lines.append("failed runs: " + ("none" if not failed else "; ".join(f"{m['name']} rc={m['rc']} {m['why']}" for m in failed)))
    lines.append("unclean runs (throttle rule): " + ("none" if not unclean else ", ".join(m["name"] for m in unclean)))
    for (rnd, fam, wl), runs in sorted(units.items()):
        lines.append(f"unit r{rnd:02d} {fam} {wl}: wall {sum(r['t1'] - r['t0'] for r in runs):.0f} s over {len(runs)} runs (all arms together), "
                     f"clean {unit_clean(runs, spec.WORKLOADS[wl]['slots']['smoke'])}")
    ok = not failed and len(metas) == expected
    lines.append("SMOKE " + ("PASSED" if ok else "FAILED"))
    return 0 if ok else 4, "\n".join(lines) + "\n"


def analyse(out: Path, phase: str) -> tuple:
    if phase == "smoke":
        return smoke_text(out)
    cfg = spec.PHASES[phase]
    units = load_units(out)
    missing = unfinished_planned(units, phase)
    if missing:
        return 7, (f"INCOMPLETE: {len(missing)} units of the {cfg['planned']} planned rounds are not finished (the first: round {missing[0][0]}, "
                   f"{missing[0][1]} {missing[0][2]}). No figure is printed. Queue the same label with -cont to finish them (PREREG.md).\n")
    rounds = clean_rounds(units, phase)
    metas, failed, unclean = run_summary(out)
    lines = [spec.HEADLINE, f"runs {len(metas)}, failed {len(failed)}, unclean by the throttle rule {len(unclean)}", "",
             "| JDK | figure | clean rounds | A | B | B/A [95% interval] | upper/lower | A/A [95% interval] | verdict | why |",
             "| --- | --- | ---: | ---: | ---: | --- | ---: | --- | --- | --- |"]
    labels = []
    for fam in spec.FAMS:
        for figure, wl, value, unit, scale in spec.FIGURES:
            got = rounds[(fam, wl)]
            if not got:
                labels.append((fam, figure, "WEAK"))
                lines.append(f"| {fam} | {figure} | 0 | | | | | | WEAK | no clean round |")
                continue
            s = figure_stats(units, got, fam, wl, value)
            est, lo, hi = interval(s["ratio"])
            aa, aalo, aahi = interval(s["aa"])
            label, why = verdict(len(got), lo, hi, aa, cfg["minc"])
            labels.append((fam, figure, label))
            read = label not in ("WEAK", "INVALID")
            a_text = f"{median(s['a']) / scale:.2f} {unit}" if read else ""
            b_text = f"{median(s['b']) / scale:.2f} {unit}" if read else ""
            ratio_text = f"{est:.4f} [{lo:.4f}, {hi:.4f}]" if read else "not reported"
            width_text = f"{hi / lo:.4f}" if read else ""
            lines.append(f"| {fam} | {figure} | {len(got)} | {a_text} | {b_text} | {ratio_text} | {width_text} | {aa:.4f} [{aalo:.4f}, {aahi:.4f}] | {label} | {why} |")
    lines += ["", "Information only (never deciding):"]
    for fam in spec.FAMS:
        for wl in spec.WORKLOADS:
            got = rounds[(fam, wl)]
            mine = [x[2] for x in labels if x[0] == fam and x[1] in [f[0] for f in spec.FIGURES if f[1] == wl]]
            if not got or all(x in ("WEAK", "INVALID") for x in mine):
                continue
            by = {arm: [r for rnd in got for r in units[(rnd, fam, wl)] if r["arm"] == arm] for arm in spec.ARMS}
            lines += spec.info_lines(fam, wl, by, median)
    groups = {name: [x for x in labels if x[2] == name] for name in ("COST", "AT THE MARGIN", "WITHIN", "WEAK", "INVALID")}
    unread = len(groups["WEAK"]) + len(groups["INVALID"])
    lines += ["", f"figures: {len(labels)}; read {len(labels) - unread}; COST {len(groups['COST'])}; AT THE MARGIN {len(groups['AT THE MARGIN'])}; "
                  f"WITHIN {len(groups['WITHIN'])}; WEAK {len(groups['WEAK'])}; INVALID {len(groups['INVALID'])}"]
    for name in ("COST", "AT THE MARGIN", "WEAK", "INVALID"):
        if groups[name]:
            lines.append(f"{name}: " + ", ".join(f"{f} {g}" for f, g, _ in groups[name]))
    if unread:
        lines.append("STUDY NOT COMPLETE: the figures above that are WEAK or INVALID report nothing (PREREG.md, reruns: one unchanged rerun of the whole study).")
    else:
        lines.append("STUDY VALID: every figure is read.")
        lines += spec.decision_lines(labels)
    code = 6 if groups["INVALID"] else 3 if groups["WEAK"] else 0
    return code, "\n".join(lines) + "\n"


def main() -> int:
    phase, out = sys.argv[1], Path(sys.argv[2]).resolve()
    code, text = analyse(out, phase)
    print(text, end="")
    return code


if __name__ == "__main__":
    sys.exit(main())
