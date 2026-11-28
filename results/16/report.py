#!/usr/bin/env python3
"""report.py OUTDIR PHASE: reads the runs of a phase of tiervec#16 (OUTDIR/runs) and prints validity, verdicts, and every figure of PREREG.md.
It is the only place where a number is computed. Standard library only. Exit status: 0 read, 2 INVALID, 3 WEAK."""
import json
import random
import re
import statistics
import sys
from pathlib import Path

# cell: percent of the base added per generation, percent of the live rows deleted per generation
CELLS = {"a01d00": (1, 0), "a01d10": (1, 10), "a10d00": (10, 0), "a10d10": (10, 10)}
MODE = {"REB": "rebuild", "INS": "insert", "REBaa": "rebuild"}
AA_CELL = "a10d10"
ARMS = {c: ["REB", "INS", "REBaa"] if c == AA_CELL else ["REB", "INS"] for c in CELLS}
PHASES = {
    "smoke": {"base": 100000, "generations": 2, "planned": 1, "cap": 1, "minc": 1, "queries": 1000, "reps": 1, "timeout_s": 1800},
    "main100k": {"base": 100000, "generations": 10, "planned": 5, "cap": 8, "minc": 5, "queries": 1000, "reps": 5, "timeout_s": 3600},
}
RECALL_MARGIN = 0.01
P50_BOUND = 1.05
MERGE_BOUND = 0.50
HEAP_BOUND = 1.00
AA_BANDS = {"p50": (0.95, 1.05), "merge": (0.90, 1.10), "heap": (0.95, 1.05)}
THROTTLE_SHARE = 0.01  # a run is unclean above this share of its wall time
CLOCK_SLACK_MS = 50  # the harness's uptime against the uptime decoration of the GC log
PAUSE = re.compile(r"^\[\s*(\d+)ms\]\[[^\]]*\]\[[^\]]*\]\s+GC\(\d+\)\s+(Pause.*?)\s+(\d+)M->(\d+)M\((\d+)M\)")


def fields(line: str) -> dict:
    return dict(re.findall(r"(\S+?)=(\S+)", line))


def pauses(path: Path) -> list[tuple[int, str, int, int]]:
    """(uptime ms at the line, kind, MiB before, MiB after) of every pause line of a GC log."""
    out = []
    for line in path.read_text().splitlines():
        m = PAUSE.match(line)
        if m:
            out.append((int(m.group(1)), m.group(2), int(m.group(3)), int(m.group(4))))
    return out


def merge_window(gc: list, gen: dict) -> tuple[int, int]:
    """The pauses of one timed merge: after the forced collection before it, up to and with the forced collection after it.
    Returns (largest occupancy before a pause, largest occupancy after a pause) in MiB; raises ValueError when the log and the
    harness do not agree on the two forced collections."""
    before, start, end, after = (int(gen[k]) for k in ("uptimeGcBeforeMs", "uptimeStartMs", "uptimeEndMs", "uptimeGcAfterMs"))
    forced = [i for i, p in enumerate(gc) if p[1].startswith("Pause Full (System.gc())")]
    pre = [i for i in forced if before - CLOCK_SLACK_MS <= gc[i][0] <= start + 1]
    post = [i for i in forced if end - 1 <= gc[i][0] <= after + CLOCK_SLACK_MS]
    if not pre or not post or post[0] <= pre[-1]:
        raise ValueError(f"generation {gen['g']}: the forced collections around the merge are not in the GC log where the harness has them")
    window = gc[pre[-1] + 1 : post[0] + 1]
    return max(p[2] for p in window), max(p[3] for p in window)


def parse(result: Path, gc_log: Path) -> dict:
    """The figures of one run: its result file and its GC log."""
    d = {"gens": [], "final": None, "data": None, "config": "", "params": {}, "truth": None, "summary": "", "cpu": "", "vector": "", "jvm": "", "rss": None,
         "base": None, "failures": [], "last": ""}
    lines = result.read_text().splitlines()
    d["last"] = lines[-1] if lines else ""
    for line in lines:
        tag = line.split(" ", 1)[0]
        f = fields(line)
        if tag == "GEN":
            d["gens"].append(f)
        elif tag == "SEARCH-FINAL":
            d["final"] = f
        elif tag == "DATA":
            d["data"] = {k: v for k, v in f.items() if k != "loadSeconds"}
        elif tag == "CONFIG":
            d["config"] = line
        elif tag == "PARAMS":
            d["params"] = f
        elif tag == "TRUTH-CHECK":
            d["truth"] = f
        elif tag == "GEN-SUMMARY":
            d["summary"] = line
        elif tag == "CPU":
            d["cpu"] = line
        elif tag == "VECTORAPI":
            d["vector"] = line
        elif tag == "JVM":
            d["jvm"] = line
        elif tag == "BASE":
            d["base"] = f
        elif tag == "MEMORY":
            d["rss"] = f.get("rssPeakMB")
        elif tag == "GEN-FAILURE":
            d["failures"].append(line)
    gc = pauses(gc_log) if gc_log.is_file() else []
    peaks = []
    for gen in d["gens"]:
        peaks.append(merge_window(gc, gen))
    d["peak_before"] = [p[0] for p in peaks]
    d["peak_after"] = [p[1] for p in peaks]
    return d


def run_figures(d: dict) -> dict:
    """The three timed or sized figures of a run: p50 after the last generation, median merge seconds, peak heap over the merges."""
    return {"p50": float(d["final"]["p50us"]), "merge": statistics.median(float(g["mergeSeconds"]) for g in d["gens"]), "heap": max(d["peak_before"])}


def load(out: Path, cell_names: list[str]) -> dict:
    """{(cell, arm, round): (meta, figures or None)} for the timed runs that exist."""
    runs = {}
    for meta_path in sorted((out / "runs").glob("*.r[0-9][0-9].meta.json")):
        meta = json.loads(meta_path.read_text())
        name = meta["name"]
        cell, arm, k = name.split(".")
        if cell not in cell_names:
            continue
        figures = None
        if meta["rc"] == 0 and not meta["why"]:
            figures = parse(out / "runs" / f"{name}.txt", out / "runs" / f"{name}.gc.log")
        runs[(cell, arm, int(k[1:]))] = (meta, figures)
    return runs


def clean(meta: dict) -> bool:
    if meta["rc"] != 0 or meta["why"] or meta["throttle_ms"] is None:
        return False
    return meta["throttle_ms"] <= THROTTLE_SHARE * 1000 * (meta["t1"] - meta["t0"])


def clean_rounds(runs: dict, cell: str, a: str, b: str) -> list[int]:
    ks = sorted({k for (c, _, k) in runs if c == cell})
    return [k for k in ks if (cell, a, k) in runs and (cell, b, k) in runs and clean(runs[(cell, a, k)][0]) and clean(runs[(cell, b, k)][0])]


def pairs() -> list[tuple[str, str, str]]:
    return [(c, "INS", "REB") for c in CELLS] + [(AA_CELL, "REBaa", "REB")]


def fewest_clean_pairs(out: Path) -> int:
    runs = load(out, list(CELLS))
    return min(len(clean_rounds(runs, c, a, b)) for c, a, b in pairs())


def interval(values: list[float]) -> tuple[float, float, float]:
    """Median and the 95 percent percentile bootstrap interval of the median (10000 resamples, seed 1)."""
    rng = random.Random(1)
    n = len(values)
    meds = sorted(statistics.median(rng.choices(values, k=n)) for _ in range(10000))
    return statistics.median(values), meds[249], meds[9749]


def ratios(runs: dict, cell: str, a: str, b: str, key: str) -> list[float]:
    return [run_figures(runs[(cell, a, k)][1])[key] / run_figures(runs[(cell, b, k)][1])[key] for k in clean_rounds(runs, cell, a, b)]


def word(low: float, high: float, bound: float) -> str:
    if high <= bound:
        return "PASS"
    if low > bound:
        return "FAIL"
    return "GRAY"


def med(values: list, fmt: str = ".6g") -> str:
    v = [float(x) for x in values]
    if not v:
        return "n/a"
    return f"{statistics.median(v):{fmt}} ({min(v):{fmt}} to {max(v):{fmt}}, n={len(v)})"


def data_checks(runs: dict) -> list[str]:
    """Every run of a cell with the same add share saw the same rows; every run saw the same first rows."""
    why = []
    seen: dict = {}
    first = set()
    for (cell, _, _), (_, d) in runs.items():
        if d is None:
            continue
        a = CELLS[cell][0]
        seen.setdefault(a, set()).add((d["data"]["rows"], d["data"]["orderCrc"], d["data"]["first1000Crc"]))
        first.add(d["data"]["first1000Crc"])
    for a, s in seen.items():
        if len(s) != 1:
            why.append(f"the runs that add {a} percent did not see the same rows: {sorted(s)}")
    if len(first) > 1:
        why.append("the first rows differ between runs")
    return why


def analyse(out: Path, phase: str) -> tuple[int, str]:
    cfg = PHASES[phase]
    runs = load(out, list(CELLS))
    t = [f"== tiervec#16 {phase} ({out.name})"]
    unclean = [f"{m['name']} rc={m['rc']} throttle_ms={m['throttle_ms']} wall_s={m['t1'] - m['t0']:.0f} {m['why']}" for m, _ in runs.values() if not clean(m)]
    t.append(f"timed runs {len(runs)}, rounds {sorted({k for _, _, k in runs})}, unclean runs {len(unclean)}")
    t += unclean
    failed = [m["name"] for m, _ in runs.values() if m["rc"] != 0 or m["why"]]
    if phase == "smoke":
        planned = sum(len(a) for a in ARMS.values())
        if len(runs) != planned:
            failed.append(f"{planned - len(runs)} planned runs are missing")
        t.append("THIS IS THE SMOKE: plumbing only, no figure of it is a result; failed runs: " + (", ".join(failed) or "none"))
        for (cell, arm, k), (m, d) in sorted(runs.items()):
            if d is not None:
                f = run_figures(d)
                t.append(f"{m['name']}: wall_s {m['t1'] - m['t0']:.0f}; p50us {f['p50']:.1f}; median merge s {f['merge']:.3f}; peak heap MiB {f['heap']};"
                         f" temp {m['pkg_c_start']}; package throttle ms {m['package_throttle_ms']}")
        data_why = data_checks(runs)
        t += data_why
        return (4 if failed or data_why else 0), "\n".join(t) + "\n"

    invalid = data_checks(runs)
    weak = []
    if failed:
        invalid.append("a timed run failed")
    for c, a, b in pairs():
        n = len(clean_rounds(runs, c, a, b))
        if n < cfg["minc"]:
            weak.append(f"{c} {a}/{b} has {n} clean pairs")

    t.append("\n-- A/A (a10d10): rebuild again / rebuild")
    for key in ("p50", "merge", "heap"):
        r = ratios(runs, AA_CELL, "REBaa", "REB", key)
        lo_band, hi_band = AA_BANDS[key]
        if not r:
            t.append(f"{key}: no clean pair")
            continue
        m, lo, hi = interval(r)
        t.append(f"{key}: pairs {len(r)}, median {m:.4f} [{lo:.4f}, {hi:.4f}], band {lo_band:.2f} to {hi_band:.2f}")
        if len(r) >= cfg["minc"] and not lo_band <= m <= hi_band:
            invalid.append(f"A/A median of {key} is {m:.4f}")

    if invalid or weak:
        code = 2 if invalid else 3
        t.append("")
        t.append(f"VALIDITY: {'INVALID' if invalid else 'WEAK'} (report nothing): " + "; ".join(sorted(set(invalid + weak))))
        return code, "\n".join(t) + "\n"

    verdicts = []
    t.append("\n-- gating: INSERT against REBUILD per cell (ratios paired by round, median and 95% interval)")
    t.append("| cell | figure | pairs | median | 95% interval | bound | word |")
    t.append("|---|---|---|---|---|---|---|")
    for cell in CELLS:
        ks = clean_rounds(runs, cell, "INS", "REB")
        diffs = []
        for g in range(cfg["generations"]):
            diffs.append(statistics.median(float(runs[(cell, "INS", k)][1]["gens"][g]["recall"]) - float(runs[(cell, "REB", k)][1]["gens"][g]["recall"]) for k in ks))
        worst = min(diffs)
        w = "PASS" if worst >= -RECALL_MARGIN else "FAIL"
        verdicts.append((cell, "recall", w))
        t.append(f"| {cell} | recall at 10, worst generation, INSERT minus REBUILD | {len(ks)} | {worst:+.4f} | generation {diffs.index(worst) + 1} | -{RECALL_MARGIN} | {w} |")
        figures = [("p50", "p50 after generation 10", P50_BOUND)]
        if CELLS[cell][0] == 10:
            figures.append(("merge", "median merge seconds", MERGE_BOUND))
        figures.append(("heap", "peak heap over the merges", HEAP_BOUND))
        for key, label, bound in figures:
            r = ratios(runs, cell, "INS", "REB", key)
            m, lo, hi = interval(r)
            w = word(lo, hi, bound)
            verdicts.append((cell, key, w))
            t.append(f"| {cell} | {label} | {len(r)} | {m:.4f} | [{lo:.4f}, {hi:.4f}] | {bound:.2f} | {w} |")
    not_passed = [f"{c} {k} {w}" for c, k, w in verdicts if w != "PASS"]
    t.append("")
    t.append("VALIDITY: valid")
    if not_passed:
        t.append("DECISION: REBUILD stays the default (not every figure passed): " + "; ".join(not_passed))
    else:
        t.append("DECISION: every figure passed in every cell: INSERT may become the default at 100,000 vectors only after the 999,000 stage that PREREG.md names")

    t.append("\n-- info: per cell and arm, over the clean rounds of that arm: median (min to max)")
    for cell in CELLS:
        for arm in ARMS[cell]:
            got = [d for (c, a, k), (m, d) in sorted(runs.items()) if c == cell and a == arm and clean(m)]
            if not got:
                continue
            t.append(f"{cell} {arm}: p50us {med([d['final']['p50us'] for d in got])}; p99us {med([d['final']['p99us'] for d in got])};"
                     f" final recall {med([d['final']['recall'] for d in got], '.5f')}; first build s {med([d['base']['seconds'] for d in got])};"
                     f" peak rss MB {med([d['rss'] for d in got])}; bytes held at the end {med([d['gens'][-1]['bytesHeld'] for d in got])}")
            for g in range(cfg["generations"]):
                t.append(f"  generation {g + 1}: live {got[0]['gens'][g]['live']}; built {got[0]['gens'][g]['built']};"
                         f" merge s {med([d['gens'][g]['mergeSeconds'] for d in got], '.3f')}; seal s {med([d['gens'][g]['sealSeconds'] for d in got], '.3f')};"
                         f" recall {med([d['gens'][g]['recall'] for d in got], '.5f')}; peak before a pause MiB {med([d['peak_before'][g] for d in got], '.0f')};"
                         f" peak after a pause MiB {med([d['peak_after'][g] for d in got], '.0f')}; gc ms in the merge {med([d['gens'][g]['gcMillis'] for d in got], '.0f')}")
    t.append("\n-- info: A/A recall, median over rounds of rebuild again minus rebuild, per generation")
    ks = clean_rounds(runs, AA_CELL, "REBaa", "REB")
    t.append(", ".join(
        f"{statistics.median(float(runs[(AA_CELL, 'REBaa', k)][1]['gens'][g]['recall']) - float(runs[(AA_CELL, 'REB', k)][1]['gens'][g]['recall']) for k in ks):+.4f}"
        for g in range(cfg["generations"])))
    return 0, "\n".join(t) + "\n"


if __name__ == "__main__":
    rc, text = analyse(Path(sys.argv[1]).resolve(), sys.argv[2])
    print(text, end="")
    sys.exit(rc)
