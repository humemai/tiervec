#!/usr/bin/env python3
"""report.py OUTDIR PHASE: reads the runs of a phase of the confirmatory run of tiervec#4 (comment 7298727816: the deciding arms only, on new code) (OUTDIR/runs) and prints validity, verdicts, and every figure of PREREG.md.
It is the only place where a number is computed. Standard library only. Exit status: 0 read, 2 INVALID, 3 WEAK."""
import json
import random
import re
import statistics
import sys
from pathlib import Path

DATASETS = {
    "sift": {"dir": "sift128-l2", "rate": 400, "metric": "L2"},
    "dbpedia": {"dir": "real1m", "rate": 100, "metric": "COSINE"},
}


def policy(max_segments: int, merge_fan: int, ratio: str) -> dict:
    return {"max-segments": str(max_segments), "merge-fan": str(merge_fan), "merge-trigger-ratio": ratio, "sealed": "false", "split-beam": "both"}


DEFAULT = policy(8, 4, "0")
ARMS = {
    "def": DEFAULT,
    "defaa": DEFAULT,
    "r10": policy(2, 2, "0.1"),
    "ref": {**DEFAULT, "sealed": "true", "split-beam": "false"},
    "cap1": policy(1, 2, "0"),
    "cap2": policy(2, 2, "0"),
    "r05": policy(2, 2, "0.05"),
    "r20": policy(2, 2, "0.2"),
}
CANDIDATE = "r10"
GATING = ["def", "defaa", "r10", "ref"]
PAIRS = [("r10", "def"), ("r10", "ref"), ("defaa", "def")]
PHASES = {
    "smoke": {"datasets": ["sift", "dbpedia"], "arms": ["def", "r10", "ref"], "inserts": 20000, "idle": 10, "reps": 1, "planned": 1, "cap": 1,
              "minc": 1, "timeout_s": 3600},
    "main": {"datasets": ["sift", "dbpedia"], "arms": list(GATING), "inserts": 80000, "idle": 60, "reps": 5, "planned": 5, "cap": 8, "minc": 5,
             "timeout_s": 7200},
}
PHASES["main-sift"] = {**PHASES["main"], "datasets": ["sift"]}
PHASES["main-dbpedia"] = {**PHASES["main"], "datasets": ["dbpedia"]}
BASE = 100000
TARGETS = ["0.95", "0.99"]
AA_BAND = (0.95, 1.05)
MATCH_BOUND = 1.05      # candidate p50 at matched recall over the default's
AMP_BOUND = 13.0        # rows rebuilt by merges per inserted row, in the window
BUSY_BOUND = 0.8
SEALED_P50 = 1.3        # the revert line of the issue
SEALED_RECALL = 0.01
P99_BAR = 2.0           # information: in-merge p99 over the paced idle p99
THROTTLE_SHARE = 0.01


def fields(line: str) -> dict:
    return dict(re.findall(r"(\S+?)=(\S+)", line))


def parse(path: Path) -> dict:
    """The figures of one result file of PacedWrites."""
    d = {"matched": {}, "search": {}, "lat": {}, "stream": None, "window": None, "whole": None, "data": None, "config": "", "params": {}, "final": None,
         "base": None, "summary": "", "cpu": "", "vector": "", "jvm": "", "mem": None, "drain": None, "big": [], "last": "", "failures": []}
    lines = path.read_text().splitlines()
    d["last"] = lines[-1] if lines else ""
    for line in lines:
        tag = line.split(" ", 1)[0]
        f = fields(line)
        if tag == "MATCHED":
            d["matched"][(f["split"], f["target"])] = f
        elif tag == "SEARCH":
            d["search"][f["split"]] = f
        elif tag == "LAT":
            d["lat"][(f["phase"], f["split"])] = f
        elif tag == "STREAM":
            d["stream"] = f
        elif tag == "WINDOW":
            d["window"] = f
        elif tag == "WHOLE":
            d["whole"] = f
        elif tag == "BIG":
            d["big"].append(f)
        elif tag == "DATA":
            d["data"] = {k: v for k, v in f.items() if k != "loadSeconds"}
        elif tag == "CONFIG":
            d["config"] = line
        elif tag == "PARAMS":
            d["params"] = f
        elif tag == "FINAL":
            d["final"] = f
        elif tag == "BASE":
            d["base"] = f
        elif tag == "PW-SUMMARY":
            d["summary"] = line
        elif tag == "PW-FAILURE":
            d["failures"].append(line)
        elif tag == "CPU":
            d["cpu"] = line
        elif tag == "VECTORAPI":
            d["vector"] = line
        elif tag == "JVM":
            d["jvm"] = line
        elif tag == "MEMORY":
            d["mem"] = f
        elif tag == "DRAIN":
            d["drain"] = f
    return d


def load(out: Path) -> dict:
    """{(dataset, arm, round): (meta, figures or None)} for the timed runs that exist."""
    runs = {}
    for meta_path in sorted((out / "runs").glob("*.r[0-9][0-9].meta.json")):
        meta = json.loads(meta_path.read_text())
        ds, arm, k = meta["name"].split(".")
        figures = parse(out / "runs" / f"{meta['name']}.txt") if meta["rc"] == 0 and not meta["why"] else None
        runs[(ds, arm, int(k[1:]))] = (meta, figures)
    return runs


def clean(meta: dict) -> bool:
    if meta["rc"] != 0 or meta["why"] or meta["core_throttle_ms"] is None or meta["package_throttle_ms"] is None:
        return False
    limit = THROTTLE_SHARE * 1000 * (meta["t1"] - meta["t0"])
    return meta["core_throttle_ms"] <= limit and meta["package_throttle_ms"] <= limit


def clean_rounds(runs: dict, ds: str, *arms: str) -> list[int]:
    ks = sorted({k for (d, _, k) in runs if d == ds})
    return [k for k in ks if all((ds, a, k) in runs and clean(runs[(ds, a, k)][0]) for a in arms)]


def clean_of(runs: dict, ds: str, arm: str) -> list[dict]:
    return [runs[(ds, arm, k)][1] for k in clean_rounds(runs, ds, arm)]


def lacking(out: Path, datasets: list[str], minc: int) -> list[str]:
    """The datasets in which some gating pair has fewer than minc clean pairs."""
    runs = load(out)
    return [ds for ds in datasets if min(len(clean_rounds(runs, ds, a, b)) for a, b in PAIRS) < minc]


def split_of(arm: str) -> str:
    """The split beam setting whose figures belong to the arm: the candidate has the split beam on, everything else the full beam."""
    return "true" if arm == CANDIDATE else "false"


def matched(d: dict, split: str, target: str):
    m = d["matched"].get((split, target))
    return None if m is None or m["status"] == "unreached" else float(m["p50us"])


def interval(values: list[float]) -> tuple[float, float, float]:
    """Median and the 95 percent percentile bootstrap interval of the median (10000 resamples, seed 1)."""
    rng = random.Random(1)
    n = len(values)
    meds = sorted(statistics.median(rng.choices(values, k=n)) for _ in range(10000))
    return statistics.median(values), meds[249], meds[9749]


def keeps_up(d: dict) -> bool:
    return float(d["stream"]["busyShare"]) <= BUSY_BOUND and int(d["stream"]["backpressureWaits"]) == 0


def med(values: list, fmt: str = ".6g") -> str:
    v = [float(x) for x in values if x is not None and x != "NA"]
    if not v:
        return "n/a"
    return f"{statistics.median(v):{fmt}} ({min(v):{fmt}} to {max(v):{fmt}}, n={len(v)})"


def data_checks(runs: dict, ds: str) -> list[str]:
    seen = {(d["data"]["rows"], d["data"]["metric"], d["data"]["orderCrc"], d["data"]["first1000Crc"]) for (x, _, _), (_, d) in runs.items() if x == ds and d is not None}
    return [f"{ds}: the runs did not see the same rows: {sorted(seen)}"] if len(seen) > 1 else []


def gates(runs: dict, cfg: dict, ds: str, t: list[str]) -> tuple[list[tuple[str, str]], bool]:
    """Prints the gating figures of a valid dataset; returns [(gate, word)] and whether the revert line fires."""
    words = []
    t.append(f"\n-- {ds}: gate 1, p50 at matched recall@10, candidate (split beam on) over the current default (full beam), paired by round")
    t.append("| target | default reached | candidate reached | pairs | median | 95% interval | word |")
    t.append("|---|---|---|---|---|---|---|")
    for target in TARGETS:
        base = clean_of(runs, ds, "def")
        cand = clean_of(runs, ds, CANDIDATE)
        got_b = sum(matched(d, "false", target) is not None for d in base)
        got_c = sum(matched(d, "true", target) is not None for d in cand)
        m = lo = hi = None
        ratios = []
        for k in clean_rounds(runs, ds, CANDIDATE, "def"):
            x, y = matched(runs[(ds, CANDIDATE, k)][1], "true", target), matched(runs[(ds, "def", k)][1], "false", target)
            if x is not None and y is not None:
                ratios.append(x / y)
        if 2 * got_b < len(base):
            w = "NOT-JUDGED"
        elif 2 * got_c < len(cand):
            w = "FAIL"
        elif len(ratios) < cfg["minc"]:
            w = "GRAY"
        else:
            m, lo, hi = interval(ratios)
            w = "PASS" if hi <= MATCH_BOUND else "FAIL" if lo > MATCH_BOUND else "GRAY"
        words.append((f"{ds} gate 1 at {target}", w))
        stats = "n/a | n/a" if m is None else f"{m:.4f} | [{lo:.4f}, {hi:.4f}]"
        t.append(f"| {target} | {got_b}/{len(base)} | {got_c}/{len(cand)} | {len(ratios)} | {stats} | {w} |")

    cand = clean_of(runs, ds, CANDIDATE)
    amps = [d["window"]["writeAmp"] for d in cand]
    numbers = [float(a) for a in amps if a != "NA"]
    w = "FAIL" if any(a > AMP_BOUND for a in numbers) else "PASS" if numbers and len(numbers) == len(amps) else "GRAY"
    words.append((f"{ds} gate 2, write amplification", w))
    t.append(f"\n-- {ds}: gate 2, write amplification of the window, at most {AMP_BOUND:g} in every clean candidate run: values {', '.join(amps)}; "
             f"big merges in the window {', '.join(d['window']['bigMerges'] for d in cand)} -> {w}")
    w = "PASS" if cand and all(keeps_up(d) for d in cand) else "FAIL"
    words.append((f"{ds} gate 3, keeps up", w))
    t.append(f"-- {ds}: gate 3, busy share at most {BUSY_BOUND} and no back-pressure wait in every clean candidate run: busy "
             f"{', '.join(d['stream']['busyShare'] for d in cand)}; waits {', '.join(d['stream']['backpressureWaits'] for d in cand)} -> {w}")

    t.append(f"\n-- {ds}: the revert line: a run fails it when the candidate's p50 at matched recall is above {SEALED_P50} times the sealed graph's, its recall at "
             f"ef 100 is more than {SEALED_RECALL} below the sealed graph's, or it did not keep up")
    failing = []
    ks = clean_rounds(runs, ds, CANDIDATE, "ref")
    for k in ks:
        c, r = runs[(ds, CANDIDATE, k)][1], runs[(ds, "ref", k)][1]
        why = []
        for target in TARGETS:
            x, y = matched(c, "true", target), matched(r, "false", target)
            if y is not None and x is None:
                why.append(f"target {target} not reached")
            elif y is not None and x / y > SEALED_P50:
                why.append(f"p50 at {target} {x / y:.4f}")
        diff = float(c["search"]["true"]["recall"]) - float(r["search"]["false"]["recall"])
        if diff < -SEALED_RECALL:
            why.append(f"recall at ef 100 {diff:+.4f}")
        if not keeps_up(c):
            why.append("did not keep up")
        failing.append(bool(why))
        ratios = []
        for target in TARGETS:
            x, y = matched(c, "true", target), matched(r, "false", target)
            ratios.append(f"p50 at {target} {x / y:.4f}" if x is not None and y is not None else f"p50 at {target} n/a")
        t.append(f"round {k}: {'; '.join(ratios)}; recall at ef 100 {diff:+.4f}; fails: {', '.join(why) or 'no'}")
    fires = len(ks) >= cfg["minc"] and all(failing)
    t.append(f"{ds}: {sum(failing)} of {len(ks)} clean runs fail the revert line -> {'FIRES' if fires else 'does not fire'}")

    for arm in (CANDIDATE, "def"):
        split = split_of(arm)
        over_idle, over_quiet = [], []
        for d in clean_of(runs, ds, arm):
            merge, idle, quiet = (d["lat"].get((p, split)) for p in ("stream-merge", "idle-after", "stream-quiet"))
            if merge and int(merge["samples"]) and idle and int(idle["samples"]):
                over_idle.append(float(merge["p99us"]) / float(idle["p99us"]))
            if merge and int(merge["samples"]) and quiet and int(quiet["samples"]):
                over_quiet.append(float(merge["p99us"]) / float(quiet["p99us"]))
        t.append(f"-- {ds}: information, {arm} (split {split}): in-merge p99 over the paced idle p99 {med(over_idle, '.3f')}, at most {P99_BAR:g} in "
                 f"{sum(x <= P99_BAR for x in over_idle)} of {len(over_idle)} runs; over the p99 of the stream searches with no task {med(over_quiet, '.3f')}")
    return words, fires


def info(runs: dict, cfg: dict, ds: str, t: list[str]) -> None:
    t.append(f"\n-- {ds}: information per arm, median over its clean runs (min to max). p50 at matched recall also over the sealed graph, paired by round")
    for arm in cfg["arms"]:
        ds_runs = clean_of(runs, ds, arm)
        if not ds_runs:
            t.append(f"{arm}: no clean run")
            continue
        splits = ["false"] if arm == "ref" else ["false", "true"]
        d0 = ds_runs[0]
        t.append(f"{arm}: runs {len(ds_runs)}; first build s {med([d['base']['seconds'] for d in ds_runs])}; final segments {med([d['final']['segments'] for d in ds_runs])}"
                 f" (sizes of one run {d0['final']['segmentSizes']}, tail {d0['final']['tail']}); bytes held {med([d['final']['bytesHeld'] for d in ds_runs])};"
                 f" peak rss MB {med([d['mem']['rssPeakMB'] for d in ds_runs])}")
        if arm != "ref":
            s = [d["stream"] for d in ds_runs]
            t.append(f"  stream: busy {med([x['busyShare'] for x in s], '.4f')}; back-pressure waits {med([x['backpressureWaits'] for x in s])};"
                     f" achieved rate {med([x['achievedRate'] for x in s])}; longest late add ms {med([x['maxLagMs'] for x in s])};"
                     f" seals {med([x['seals'] for x in s])}; merges {med([x['merges'] for x in s])}; merges into the largest {med([x['bigMerges'] for x in s])};"
                     f" merge s {med([x['mergeSeconds'] for x in s])}; seal s {med([x['sealSeconds'] for x in s])}")
            t.append(f"  write amplification: window {med([d['window']['writeAmp'] for d in ds_runs])} (NA {sum(d['window']['writeAmp'] == 'NA' for d in ds_runs)});"
                     f" whole stream after the drain {med([d['whole']['mergeWriteAmp'] for d in ds_runs])}; drain s {med([d['drain']['seconds'] for d in ds_runs])}")
        for split in splits:
            t.append(f"  split {split}: recall at ef 100 {med([d['search'][split]['recall'] for d in ds_runs], '.5f')};"
                     f" p50us {med([d['search'][split]['p50us'] for d in ds_runs])}; p99us {med([d['search'][split]['p99us'] for d in ds_runs])}")
            for target in TARGETS:
                vals = [matched(d, split, target) for d in ds_runs]
                over = []
                for k in clean_rounds(runs, ds, arm, "ref"):
                    x, y = matched(runs[(ds, arm, k)][1], split, target), matched(runs[(ds, "ref", k)][1], "false", target)
                    if x is not None and y is not None:
                        over.append(x / y)
                ratio = "n/a"
                if over:
                    m, lo, hi = interval(over)
                    ratio = f"{m:.4f} [{lo:.4f}, {hi:.4f}] over {len(over)} rounds"
                t.append(f"    recall {target}: reached {sum(v is not None for v in vals)}/{len(vals)}; p50us {med([v for v in vals if v is not None])}; over sealed {ratio}")
            for phase in (["idle"] if arm == "ref" else ["idle-before", "stream-quiet", "stream-seal", "stream-merge", "idle-after"]):
                got = [d["lat"][(phase, split)] for d in ds_runs if (phase, split) in d["lat"] and int(d["lat"][(phase, split)]["samples"])]
                t.append(f"    {phase}: samples {med([x['samples'] for x in got])}; p50us {med([x['p50us'] for x in got])}; p99us {med([x['p99us'] for x in got])}")


def analyse(out: Path, phase: str, other: Path | None = None) -> tuple[int, str]:
    """other: the output of the main run, for the rerun of one dataset; the datasets that this phase did not run are read from there."""
    cfg = PHASES[phase]
    runs = load(out)
    t = [f"== tiervec#4 {phase} ({out.name})"]
    if other is not None:
        mine = cfg["datasets"]
        extra = {key: value for key, value in load(other).items() if key[0] not in mine}
        if extra:
            runs.update(extra)
            cfg = {**cfg, "datasets": list(DATASETS)}
            t.append(f"the runs of {', '.join(sorted({k[0] for k in extra}))} are read from {other.name}")
    unclean = [f"{m['name']} rc={m['rc']} core_throttle_ms={m['core_throttle_ms']} package_throttle_ms={m['package_throttle_ms']} wall_s={m['t1'] - m['t0']:.0f} {m['why']}"
               for m, _ in runs.values() if not clean(m)]
    t.append(f"timed runs {len(runs)}, rounds {sorted({k for _, _, k in runs})}, unclean runs {len(unclean)}")
    t += unclean
    failed = [m["name"] for m, _ in runs.values() if m["rc"] != 0 or m["why"]]
    if phase == "smoke":
        planned = len(cfg["arms"]) * len(cfg["datasets"])
        if len(runs) != planned:
            failed.append(f"{planned - len(runs)} planned runs are missing")
        t.append("THIS IS THE SMOKE: plumbing and heat only, no figure of it is a result; failed runs: " + (", ".join(failed) or "none"))
        for (ds, arm, k), (m, d) in sorted(runs.items()):
            line = (f"{m['name']}: wall_s {m['t1'] - m['t0']:.0f}; temp {m['pkg_c_start']}; core throttle ms {m['core_throttle_ms']}; package throttle ms"
                    f" {m['package_throttle_ms']}; clean {clean(m)}")
            if d is not None and d["stream"]:
                line += f"; busy {d['stream']['busyShare']}; waits {d['stream']['backpressureWaits']}; big merges {d['window']['bigMerges']}"
            t.append(line)
        why = [w for ds in cfg["datasets"] for w in data_checks(runs, ds)]
        t += why
        return (4 if failed or why else 0), "\n".join(t) + "\n"

    state = {}
    for ds in cfg["datasets"]:
        invalid = data_checks(runs, ds)
        weak = []
        if any(m["rc"] != 0 or m["why"] for (x, _, _), (m, _) in runs.items() if x == ds):
            invalid.append("a timed run failed")
        for a, b in PAIRS:
            n = len(clean_rounds(runs, ds, a, b))
            if n < cfg["minc"]:
                weak.append(f"{a}/{b} has {n} clean pairs")
        t.append(f"\n-- {ds}: A/A, the current default again over the current default, p50 at matched recall")
        for target in TARGETS:
            r = []
            for k in clean_rounds(runs, ds, "defaa", "def"):
                x, y = matched(runs[(ds, "defaa", k)][1], "false", target), matched(runs[(ds, "def", k)][1], "false", target)
                if x is not None and y is not None:
                    r.append(x / y)
            if not r:
                t.append(f"target {target}: no pair reached it")
                continue
            m, lo, hi = interval(r)
            t.append(f"target {target}: pairs {len(r)}, median {m:.4f} [{lo:.4f}, {hi:.4f}], band {AA_BAND[0]:.2f} to {AA_BAND[1]:.2f}")
            if len(r) >= cfg["minc"] and not AA_BAND[0] <= m <= AA_BAND[1]:
                invalid.append(f"A/A median at {target} is {m:.4f}")
        state[ds] = (invalid, weak)
        verdict = "valid" if not invalid and not weak else f"{'INVALID' if invalid else 'WEAK'} (report nothing): " + "; ".join(sorted(set(invalid + weak)))
        t.append(f"{ds}: VALIDITY: {verdict}")

    valid = [ds for ds in cfg["datasets"] if not state[ds][0] and not state[ds][1]]
    words, fired = [], []
    for ds in valid:
        w, fires = gates(runs, cfg, ds, t)
        words += w
        if fires:
            fired.append(ds)
        info(runs, cfg, ds, t)
    code = 2 if any(state[ds][0] for ds in state) else 3 if any(state[ds][1] for ds in state) else 0
    t.append("")
    if sorted(valid) != sorted(DATASETS):
        t.append(f"DECISION: none from this output alone: the decision needs both datasets valid; valid here: {', '.join(valid) or 'none'}")
    else:
        bad = [f"{g}: {w}" for g, w in words if w not in ("PASS", "NOT-JUDGED")]
        judged = {ds: [w for g, w in words if g.startswith(f"{ds} gate 1") and w != "NOT-JUDGED"] for ds in valid}
        bad += [f"{ds} gate 1: no target could be judged" for ds, v in judged.items() if not v]
        if fired:
            t.append(f"DECISION: the revert line fires on {', '.join(fired)}: the default stays and the candidate stays opt-in" + (f"; also {'; '.join(bad)}" if bad else ""))
        elif bad:
            t.append("DECISION: the default stays (not every gate passed): " + "; ".join(bad))
        else:
            t.append("DECISION: every gate passed on both datasets and the revert line does not fire: the candidate (maxSegments 2, mergeFan 2, "
                     "mergeTriggerRatio 0.10, splitBeam true) may become the default")
        # the confirmatory run (tiervec#4 comment 7298727816): gates 1, 2 and 3 decide, the revert line is reported beside them and no longer blocks
        t.append("CONFIRMATORY READING (tiervec#4 comment 7298727816; the revert line is reported, it is not a bar): "
                 + ("gates 1, 2 and 3 pass on both datasets: the candidate becomes the default in a separate pull request" if not bad
                    else "not every gate passed, the default stays: " + "; ".join(bad))
                 + (f"; the revert line fires on {', '.join(fired)}" if fired else "; the revert line fires on neither dataset"))
    return code, "\n".join(t) + "\n"


if __name__ == "__main__":
    rc, text = analyse(Path(sys.argv[1]).resolve(), sys.argv[2], Path(sys.argv[3]).resolve() if len(sys.argv) > 3 else None)
    print(text, end="")
    sys.exit(rc)
