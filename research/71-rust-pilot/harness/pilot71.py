"""Runner and figures of the comparison of issue #71 (research/71-rust-pilot/PLAN.md): the Rust read path against the Java native image.

Standard library only; run it with ``uv run --no-project python``:

    pilot71.py run --build BUILD --cells CELL... --out OUT [--min-pairs 10] [--max-rounds 20] [--threads T] [--smoke]
    pilot71.py verdict OUT [--min-pairs 10]
    pilot71.py self-test

``run`` first checks, per cell, that the arms do the same work (rules "Same work, checked before any timing" of the plan), then times the
cells that pass, one fresh process per run, in rounds whose order of arms rotates by round. ``verdict`` computes every figure, interval,
and verdict from the run files, so a run can be read again. ``self-test`` runs ``verdict`` on made-up run files with known answers.

The arms are built by ``build.sh`` into BUILD. ``N`` and ``O`` are native images of the Java driver, ``R`` and ``Z`` the Rust driver, ``J``
the Java driver on the JVM that ``build.sh`` recorded. A cell is a directory written by ``Pilot71Prepare``.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import math
import os
import platform
import random
import shutil
import statistics
import subprocess
import sys
import tempfile
import time
from pathlib import Path

GATING = ("lat50", "open", "rss")
INFORMATION = ("lat95", "lat99", "qps1", "qpsN", "peak_rss")
# (numerator, denominator, role) of each ratio that is reported
PAIRS = (("R", "N", "comparison"), ("Z", "R", "control"), ("O", "N", "information"), ("J", "N", "information"))
WARMUP = {"N": 1, "O": 1, "R": 1, "Z": 1, "J": 10}
HEAP = "-Xmx3g"
RECALL_TOLERANCE = 0.001
BOOTSTRAP = 10_000


def read_tsv(path: Path) -> dict[str, str]:
    out = {}
    for line in path.read_text(encoding="utf-8").splitlines():
        if "\t" in line:
            key, value = line.split("\t", 1)
            out[key] = value
    return out


def arms(build: Path) -> dict[str, list[str]]:
    info = read_tsv(build / "build.tsv")
    rust = str(build / "pilot71-rust")
    found = {
        "N": [str(build / "pilot71-native"), HEAP],
        "R": [rust],
        "Z": [rust],
        "J": [info["java_bin"], HEAP, "--add-modules", "jdk.incubator.vector", "-cp", str(build / "pilot71.jar"), "ai.humem.tiervec.Pilot71Driver"],
    }
    if (build / "pilot71-oracle").exists():
        found["O"] = [str(build / "pilot71-oracle"), HEAP]
    for arm, cmd in found.items():
        if not Path(cmd[0]).exists():
            raise SystemExit(f"arm {arm}: {cmd[0]} is missing; run build.sh first")
    return found


def sha256(path: Path) -> str:
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for block in iter(lambda: f.read(1 << 20), b""):
            h.update(block)
    return h.hexdigest()


def cpus_allowed() -> str:
    for line in Path("/proc/self/status").read_text().splitlines() if Path("/proc/self/status").exists() else []:
        if line.startswith("Cpus_allowed_list:"):
            return line.split(":", 1)[1].strip()
    return "unknown"


def throttle_count() -> int | None:
    """the sum of the thermal throttle counters of the allowed cores, where the kernel has them (Intel), else None"""
    total, seen = 0, False
    for cpu in sorted(os.sched_getaffinity(0)) if hasattr(os, "sched_getaffinity") else []:
        f = Path(f"/sys/devices/system/cpu/cpu{cpu}/thermal_throttle/core_throttle_count")
        if f.exists():
            total += int(f.read_text().strip())
            seen = True
    return total if seen else None


def host_record(build: Path, args: argparse.Namespace, arm_cmds: dict[str, list[str]]) -> dict:
    model = "unknown"
    if Path("/proc/cpuinfo").exists():
        for line in Path("/proc/cpuinfo").read_text().splitlines():
            if line.lower().startswith(("model name", "cpu model")):
                model = line.split(":", 1)[1].strip()
                break
    governor = Path("/sys/devices/system/cpu/cpu0/cpufreq/scaling_governor")
    return {
        "smoke": args.smoke,
        "node": platform.node(),
        "kernel": platform.release(),
        "machine": platform.machine(),
        "cpu_model": model,
        "cpusAllowedList": cpus_allowed(),
        "governor": governor.read_text().strip() if governor.exists() else "unknown",
        "started_utc": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
        "min_pairs": args.min_pairs,
        "max_rounds": args.max_rounds,
        "threads": args.threads,
        "warmup": WARMUP,
        "arms": arm_cmds,
        "build": read_tsv(build / "build.tsv"),
    }


def spawn(cmd: list[str], cell: Path, answers: Path, lat: Path, warmup: int, threads: int) -> dict:
    full = cmd + [str(cell), str(answers), str(lat), "--warmup", str(warmup), "--threads", str(threads)]
    before = throttle_count()
    start = time.time_ns()
    p = subprocess.run(full, capture_output=True, text=True)
    wall = time.time_ns() - start
    after = throttle_count()
    rec: dict = {"exit": p.returncode, "wall_ns": wall, "spawn_unix_ns": start, "stderr": p.stderr[-2000:]}
    for line in p.stdout.splitlines():
        if "\t" in line:
            key, value = line.split("\t", 1)
            rec[key] = value
    if p.returncode == 0:
        rec["open_ns"] = int(rec["first_answer_unix_ns"]) - start
        rec["answers_sha256"] = sha256(answers)
    rec["throttle_delta"] = None if before is None or after is None else after - before
    return rec


def read_answers(path: Path) -> list[list[tuple[int, str]]]:
    out = []
    for line in path.read_text().splitlines():
        out.append([(int(i), b) for i, b in (h.split(":") for h in line.split(","))] if line else [])
    return out


def read_exact(path: Path) -> list[list[int]]:
    return [[int(x) for x in line.split(",")] if line else [] for line in path.read_text().splitlines()]


def recall(answers: list[list[tuple[int, str]]], exact: list[list[int]], k: int) -> float:
    if len(answers) != len(exact):
        raise ValueError(f"{len(answers)} answers for {len(exact)} queries")
    hit = sum(len({i for i, _ in a[:k]} & set(e[:k])) for a, e in zip(answers, exact))
    return hit / (k * len(exact))


def properties(path: Path) -> dict[str, str]:
    return dict(line.split("=", 1) for line in path.read_text(encoding="utf-8").splitlines() if "=" in line and not line.startswith("#"))


def check_cell(cell: Path, arm_cmds: dict[str, list[str]], work: Path) -> tuple[list[tuple[str, str, bool]], dict[str, str]]:
    """the checks of the plan on one cell: one untimed run per arm. Returns (name, value, passed) rows and the answer hash of every arm."""
    work.mkdir(parents=True, exist_ok=True)
    props = properties(cell / "cell.properties")
    k = int(props["k"])
    exact = read_exact(cell / "exact.tsv")
    rows, runs, answers = [], {}, {}
    for arm, cmd in arm_cmds.items():
        rec = spawn(cmd, cell, work / f"{arm}.answers", work / f"{arm}.lat", 1, 0)
        (work / f"{arm}.json").write_text(json.dumps(rec, indent=1) + "\n")
        runs[arm] = rec
        ok = rec["exit"] == 0
        rows.append((f"{arm} opens the directory and answers", f"exit {rec['exit']}", ok))
        if not ok:
            continue
        answers[arm] = read_answers(work / f"{arm}.answers")
        rows.append((f"{arm} repeats its answers", f"{rec['repeat_mismatch']} queries differ", rec["repeat_mismatch"] == "0"))
        rows.append((f"{arm} rows", f"{rec['rows']} of {props['live']} live", rec["rows"] == props["live"]))
    want = {"N": "native-vector", "O": "native-vector", "J": "jvm-vector"}
    for arm, kernels in want.items():
        if arm in answers:
            rows.append((f"{arm} kernels", runs[arm]["kernels"], runs[arm]["kernels"] == kernels))
    rec_r = recall(answers["R"], exact, k) if "R" in answers else None
    for arm in answers:
        r = recall(answers[arm], exact, k)
        rows.append((f"{arm} recall@{k}", f"{r:.4f}", True))
        if arm in ("N", "O") and rec_r is not None:
            rows.append((f"{arm} recall within {RECALL_TOLERANCE} of R", f"{r - rec_r:+.4f}", abs(r - rec_r) <= RECALL_TOLERANCE + 1e-12))
    for arm in ("J", "Z"):
        if arm in answers and "R" in answers:
            differ = sum(a != b for a, b in zip(answers[arm], answers["R"]))
            rows.append((f"{arm} ids and score bits equal to R", f"{differ} of {len(exact)} queries differ", differ == 0 and len(answers[arm]) == len(answers["R"])))
    return rows, {arm: rec["answers_sha256"] for arm, rec in runs.items() if rec["exit"] == 0}


def run(args: argparse.Namespace) -> int:
    build = Path(args.build).resolve()
    out = Path(args.out).resolve()
    if (out / "runs.jsonl").exists():
        raise SystemExit(f"{out} holds a run already; give another --out")
    out.mkdir(parents=True, exist_ok=True)
    arm_cmds = arms(build)
    if args.threads is None:
        args.threads = len(os.sched_getaffinity(0)) if hasattr(os, "sched_getaffinity") else (os.cpu_count() or 1)
    (out / "host.json").write_text(json.dumps(host_record(build, args, arm_cmds), indent=1) + "\n")
    shutil.copy(build / "build.tsv", out / "build.tsv")
    cells = [Path(c).resolve() for c in args.cells]
    with open(out / "cells.tsv", "w") as f:
        for cell in cells:
            f.write(f"{cell.name}\tcell.properties\t{json.dumps(properties(cell / 'cell.properties'))}\n")
            for name in ["queries.f32", "exact.tsv"] + sorted(f"index/{p.name}" for p in (cell / "index").iterdir()):
                f.write(f"{cell.name}\t{name}\t{sha256(cell / name)}\n")
    failed = False
    order = [a for a in ("N", "R", "Z", "O", "J") if a in arm_cmds]
    with open(out / "check.tsv", "w") as chk, open(out / "runs.jsonl", "w") as runs:
        for cell in cells:
            rows, reference = check_cell(cell, arm_cmds, out / "check" / cell.name)
            for name, value, passed in rows:
                chk.write(f"{cell.name}\t{name}\t{value}\t{'pass' if passed else 'FAIL'}\n")
                print(f"check {cell.name}: {name}: {value} {'pass' if passed else 'FAIL'}", flush=True)
            chk.flush()
            if not all(p for _, _, p in rows):
                print(f"{cell.name}: a check failed, so the cell is not timed", flush=True)
                failed = True
                continue
            clean_rounds = 0
            for rnd in range(args.max_rounds + 1):
                shift = rnd % len(order)
                clean = True
                for pos, arm in enumerate(order[shift:] + order[:shift]):
                    d = out / "runs" / cell.name
                    d.mkdir(parents=True, exist_ok=True)
                    answers = d / f"{rnd:02d}-{arm}.answers"
                    lat = d / f"{rnd:02d}-{arm}.lat"
                    rec = spawn(arm_cmds[arm], cell, answers, lat, WARMUP[arm], args.threads)
                    rec.update(cell=cell.name, round=rnd, arm=arm, position=pos, lat_file=str(lat.relative_to(out)))
                    good = rec["exit"] == 0 and rec.get("answers_sha256") == reference[arm] and rec.get("repeat_mismatch") == "0"
                    rec["clean"] = good and not rec["throttle_delta"]
                    runs.write(json.dumps(rec) + "\n")
                    runs.flush()
                    if not good:
                        # rule 5 of the plan: a run that fails stops the job, and its files stay
                        print(f"{cell.name} round {rnd} arm {arm}: the run failed or gave other answers; stopping. {rec['stderr'][-500:]}", flush=True)
                        return 1
                    answers.unlink()
                    clean = clean and rec["clean"]
                if rnd > 0 and clean:
                    clean_rounds += 1
                print(f"{cell.name}: round {rnd} done, {clean_rounds} clean rounds", flush=True)
                if clean_rounds >= args.min_pairs:
                    break
    verdict(out, args.min_pairs)
    return 1 if failed else 0


def percentile(sorted_values: list[float], p: float) -> float:
    """nearest rank"""
    return sorted_values[max(0, math.ceil(p * len(sorted_values)) - 1)]


def figures(out: Path, rec: dict) -> dict[str, float]:
    lat = sorted(int(x) for x in (out / rec["lat_file"]).read_text().split())
    queries = int(rec["queries"])
    f = {
        "lat50": statistics.median(lat),
        "lat95": percentile(lat, 0.95),
        "lat99": percentile(lat, 0.99),
        "open": float(rec["open_ns"]),
        "rss": float(rec["rss_kib"]),
        "peak_rss": float(rec["peak_rss_kib"]),
        "qps1": queries / int(rec["timed_pass_ns"]) * 1e9,
    }
    if int(rec["threads"]) > 1 and int(rec["threads_pass_ns"]) > 0:
        f["qpsN"] = int(rec["threads"]) * queries / int(rec["threads_pass_ns"]) * 1e9
    return f


def interval(ratios: list[float], seed: int = 71) -> tuple[float, float, float]:
    """the median of the ratios with a percentile bootstrap 95 percent interval of the median"""
    rng = random.Random(seed)
    n = len(ratios)
    meds = sorted(statistics.median(rng.choices(ratios, k=n)) for _ in range(BOOTSTRAP))
    return statistics.median(ratios), meds[int(0.025 * BOOTSTRAP)], meds[int(0.975 * BOOTSTRAP) - 1]


def call(lo: float, hi: float) -> str:
    if hi <= 0.95:
        return "RUST-LOWER"
    if lo >= 1.05:
        return "RUST-HIGHER"
    if lo >= 0.95 and hi <= 1.05:
        return "NO DIFFERENCE"
    return "NOT RESOLVED"


def verdict(out: Path, min_pairs: int) -> list[dict]:
    host = json.loads((out / "host.json").read_text())
    recs = [json.loads(line) for line in (out / "runs.jsonl").read_text().splitlines() if line]
    by: dict[tuple[str, int, str], dict] = {}
    for r in recs:
        if r["round"] > 0 and r.get("clean"):
            by[(r["cell"], r["round"], r["arm"])] = figures(out, r)
    cells = list(dict.fromkeys(r["cell"] for r in recs))
    rows = []
    for cell in cells:
        def ratios(a: str, b: str, fig: str) -> list[float]:
            rounds = sorted({rnd for (c, rnd, _) in by if c == cell})
            return [by[(cell, rnd, a)][fig] / by[(cell, rnd, b)][fig] for rnd in rounds
                    if (cell, rnd, a) in by and (cell, rnd, b) in by and fig in by[(cell, rnd, a)] and fig in by[(cell, rnd, b)]]
        problems = []
        for fig in GATING:
            zr = ratios("Z", "R", fig)
            if len(zr) < min_pairs:
                problems.append(f"{fig}: {len(zr)} clean Z/R pairs")
            elif not 0.97 <= statistics.median(zr) <= 1.03:
                problems.append(f"{fig}: median Z/R {statistics.median(zr):.3f}")
        valid = not problems
        for a, b, role in PAIRS:
            for fig in GATING + INFORMATION:
                rs = ratios(a, b, fig)
                if not rs:
                    continue
                row = {"cell": cell, "pair": f"{a}/{b}", "role": role, "figure": fig, "pairs": len(rs)}
                if role == "comparison" and not valid:
                    row.update(verdict="INVALID: " + "; ".join(problems))
                else:
                    med, lo, hi = interval(rs)
                    row.update(median=med, lo=lo, hi=hi)
                    if role == "comparison" and fig in GATING:
                        row["verdict"] = call(lo, hi) if len(rs) >= min_pairs else f"INVALID: {len(rs)} clean pairs"
                    elif role == "control" and fig in GATING:
                        row["verdict"] = "valid" if valid else "INVALID"
                rows.append(row)
    with open(out / "verdict.tsv", "w") as f:
        f.write("cell\tpair\trole\tfigure\tpairs\tmedian\tlo95\thi95\tverdict\n")
        for r in rows:
            nums = [f"{r[k]:.4f}" if k in r else "" for k in ("median", "lo", "hi")]
            f.write("\t".join([r["cell"], r["pair"], r["role"], r["figure"], str(r["pairs"]), *nums, r.get("verdict", "")]) + "\n")
    print(("SMOKE RUN on a shared runner: the numbers below test the chain and are not figures\n" if host.get("smoke") else "")
          + (out / "verdict.tsv").read_text(), end="", flush=True)
    return rows


def self_test() -> int:
    """verdict on made-up run files whose answers are known"""
    def fake(out: Path, cell: str, rnd: int, arm: str, value: float, clean: bool = True) -> dict:
        lat = out / "runs" / cell / f"{rnd:02d}-{arm}.lat"
        lat.parent.mkdir(parents=True, exist_ok=True)
        lat.write_text("".join(f"{round(value * x)}\n" for x in (0.5, 0.9, 1.0, 1.0, 1.0, 1.1, 3.0)))
        return {"cell": cell, "round": rnd, "arm": arm, "clean": clean, "lat_file": str(lat.relative_to(out)), "queries": "7",
                "open_ns": round(value * 1000), "rss_kib": round(value * 1000), "peak_rss_kib": round(value * 1000),
                "timed_pass_ns": round(value * 7000), "threads": "2", "threads_pass_ns": round(value * 7000)}

    # cell -> (R/N ratio per round, Z/R ratio per round, clean rounds, expected verdict of every gating figure)
    cases = {
        "lower": (lambda r: 0.80 + 0.01 * (r % 3), lambda r: 1.0, 10, "RUST-LOWER"),
        "higher": (lambda r: 1.20 + 0.01 * (r % 3), lambda r: 1.0, 10, "RUST-HIGHER"),
        "same": (lambda r: 1.0 + 0.005 * ((r % 3) - 1), lambda r: 1.0, 10, "NO DIFFERENCE"),
        "spread": (lambda r: 0.9 if r % 2 else 1.1, lambda r: 1.0, 10, "NOT RESOLVED"),
        "badcontrol": (lambda r: 0.80, lambda r: 1.10, 10, "INVALID"),
        "few": (lambda r: 0.80, lambda r: 1.0, 5, "INVALID"),
    }
    with tempfile.TemporaryDirectory() as tmp:
        out = Path(tmp)
        (out / "host.json").write_text(json.dumps({"smoke": False}))
        recs = []
        for cell, (rn, zr, clean_rounds, _) in cases.items():
            for rnd in range(0, 13):
                n = 1000.0
                r = n * (5.0 if rnd == 0 else rn(rnd))  # round 0 is far off and must be dropped
                clean = rnd <= clean_rounds
                recs += [fake(out, cell, rnd, "N", n, clean), fake(out, cell, rnd, "R", r, clean), fake(out, cell, rnd, "Z", r * zr(rnd), clean)]
        (out / "runs.jsonl").write_text("".join(json.dumps(r) + "\n" for r in recs))
        rows = verdict(out, 10)
    bad = 0
    for cell, (_, _, _, want) in cases.items():
        for fig in GATING:
            got = [r.get("verdict", "") for r in rows if r["cell"] == cell and r["pair"] == "R/N" and r["figure"] == fig]
            if len(got) != 1 or not got[0].startswith(want):
                print(f"self-test: {cell} {fig}: want {want}, got {got}")
                bad += 1
    med, lo, hi = interval([0.9] * 10)
    if (med, lo, hi) != (0.9, 0.9, 0.9):
        print(f"self-test: a constant ratio gives {med, lo, hi}")
        bad += 1
    lower = [r for r in rows if r["cell"] == "lower" and r["pair"] == "R/N" and r["figure"] == "lat50"][0]
    if not 0.80 <= lower["median"] <= 0.82:
        print(f"self-test: round 0 was not dropped: median {lower['median']}")
        bad += 1
    exact = [[1, 2, 3], [4, 5, 6]]
    answers = [[(1, "0"), (2, "0"), (9, "0")], [(4, "0"), (8, "0"), (7, "0")]]
    if abs(recall(answers, exact, 3) - 0.5) > 1e-12:
        print("self-test: recall")
        bad += 1
    if percentile([1, 2, 3, 4, 5, 6, 7, 8, 9, 10], 0.95) != 10 or percentile(list(range(1, 101)), 0.99) != 99:
        print("self-test: percentile")
        bad += 1
    print("self-test: " + ("OK" if bad == 0 else f"{bad} FAILED"))
    return 1 if bad else 0


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = ap.add_subparsers(dest="cmd", required=True)
    r = sub.add_parser("run")
    r.add_argument("--build", required=True)
    r.add_argument("--cells", nargs="+", required=True)
    r.add_argument("--out", required=True)
    r.add_argument("--min-pairs", type=int, default=10)
    r.add_argument("--max-rounds", type=int, default=20, help="rounds after round 0, which is dropped")
    r.add_argument("--threads", type=int, default=None, help="threads of the qpsN pass (default: one per allowed core)")
    r.add_argument("--smoke", action="store_true", help="mark the run as a test of the chain, not a figure")
    v = sub.add_parser("verdict")
    v.add_argument("out")
    v.add_argument("--min-pairs", type=int, default=10)
    sub.add_parser("self-test")
    args = ap.parse_args()
    if args.cmd == "run":
        return run(args)
    if args.cmd == "verdict":
        verdict(Path(args.out), args.min_pairs)
        return 0
    return self_test()


if __name__ == "__main__":
    sys.exit(main())
