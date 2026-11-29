#!/usr/bin/env python3
"""study.py PHASE OUTDIR: the rounds of this study (spec.py says which arms, workloads, and figures). Every timed run is one fresh JVM of the
kit's harness with the library classes of one arm. PREREG.md has the question and the rules; run_ab.sh checks the pins, compiles, and calls
this file. Standard library only. KIT_DRYRUN=1 replaces the JVM with a stand-in that writes made-up result files (it tests this file and
report.py, it measures nothing); KIT_DRY_FAULT=NAME injects one case into the stand-in (see fake_run).
Exit status: report.py's (0 every figure read, 3 a figure WEAK, 6 a figure INVALID, 7 incomplete), 4 a run failed a check or did not finish."""
import json
import math
import os
import random
import re
import shutil
import subprocess
import sys
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import report  # noqa: E402  (the kit's own files, covered by SHA256SUMS)
import spec  # noqa: E402

# the job runner halts every timed lane when a command line matches one of these: refuse before starting such a process
FORBIDDEN = re.compile(r"runner\.py|q[VN][0-9]{2}\.sh")
DRY = os.environ.get("KIT_DRYRUN") == "1"
FAULT = os.environ.get("KIT_DRY_FAULT", "")
ORDERS = ("ABZ", "BZA", "ZAB", "ZBA", "BAZ", "AZB")


def cpus_allowed() -> str:
    for line in Path("/proc/self/status").read_text().splitlines():
        if line.startswith("Cpus_allowed_list:"):
            return line.split(":", 1)[1].strip()
    raise SystemExit("cannot read Cpus_allowed_list")


def expand(cpu_list: str) -> list:
    out: list = []
    for part in cpu_list.split(","):
        a, _, b = part.partition("-")
        out.extend(range(int(a), int(b or a) + 1))
    return out


def package_temp_c() -> int:
    for d in sorted(Path("/sys/class/hwmon").glob("hwmon*")):
        try:
            if (d / "name").read_text().strip() == "coretemp":
                return int((d / "temp1_input").read_text()) // 1000
        except OSError:
            continue
    return -1


def throttle(cpus: list, kind: str):
    """The summed throttle time (ms) of the cpus, kind core or package; None when any of them cannot be read."""
    total = 0
    for c in cpus:
        try:
            total += int(Path(f"/sys/devices/system/cpu/cpu{c}/thermal_throttle/{kind}_throttle_total_time_ms").read_text())
        except (OSError, ValueError):
            return None
    return total


def delta(before, after):
    return None if before is None or after is None else after - before


def gate() -> tuple:
    """Wait until the package is at most KIT_GATE_C, at most KIT_GATE_MAX_S; the unit starts after that and the temperature is recorded."""
    limit, cap = int(os.environ.get("KIT_GATE_C", "70")), int(os.environ.get("KIT_GATE_MAX_S", "180"))
    start = time.monotonic()
    while not DRY and package_temp_c() > limit and time.monotonic() - start < cap:
        time.sleep(5)
    return package_temp_c(), time.monotonic() - start


def fam_env(fam: str, key: str, dry_value: str) -> str:
    name = f"KIT_JDK{fam[1:]}{key}"
    return os.environ.get(name, dry_value) if DRY else os.environ[name]


def argv_of(out: Path, fam: str, wl: str, arm: str) -> list:
    java = f"{fam_env(fam, '', '/dry/' + fam)}/bin/java"
    classes = out / ("classes-B" if arm == "B" else "classes-A")
    props = [f"-Dp.{k}={v}" for k, v in spec.params(wl).items()]
    return [java, *spec.JVM_FLAGS, *props, "-cp", f"{out / 'classes-H'}:{classes}", spec.WORKLOADS[wl]["main"]]


def same_answers(out: Path, fam: str, wl: str, answers: str) -> list:
    """Every run of one JDK and workload, whatever its arm, must give the same answers bit for bit: the first one sets the reference."""
    path = out / "answers.json"
    known = json.loads(path.read_text()) if path.is_file() else {}
    key = f"{fam}.{wl}"
    if key not in known:
        known[key] = answers
        path.write_text(json.dumps(known, indent=1, sort_keys=True) + "\n")
        return []
    return [] if known[key] == answers else [f"the answers differ from the first run of {key}: {answers}, first {known[key]}"]


def one_run(out: Path, phase: str, ident: dict, rnd: int, fam: str, wl: str, slot: int, arm: str) -> dict:
    name = f"r{rnd:02d}.{fam}.{wl}.s{slot}.{arm}"
    result, errors, meta_path = out / "runs" / f"{name}.txt", out / "runs" / f"{name}.stderr", out / "runs" / f"{name}.meta.json"
    argv = argv_of(out, fam, wl, arm)
    for a in argv:
        if FORBIDDEN.search(a):
            raise SystemExit(f"refused: an argument matches a pattern that halts the timed lanes: {a}")
    cpus = cpus_allowed()
    lane = expand(cpus)
    temp = package_temp_c()
    core0, pkg0, t0 = throttle(lane, "core"), throttle(lane[:1], "package"), time.time()
    if DRY:
        rc = fake_run(ident, rnd, fam, wl, slot, arm, result, cpus)
        errors.write_text("")
    else:
        with open(result, "w") as o, open(errors, "w") as e:
            try:
                rc = subprocess.run(argv, stdin=subprocess.DEVNULL, stdout=o, stderr=e, timeout=spec.WORKLOADS[wl]["timeout"]).returncode
            except subprocess.TimeoutExpired:
                rc = 124
    t1 = time.time()
    core, pkg = delta(core0, throttle(lane, "core")), delta(pkg0, throttle(lane[:1], "package"))
    if DRY:
        # the stand-in has no sensors: zero throttling, unless the fault asks for it
        t1 = t0 + 5.0
        core, pkg = (500 if FAULT == "throttle" and fam == "j21" and wl == spec.FIGURES[0][1] and arm == "B" and slot == 1 and rnd % 2 == 0 else 0), 0
    why: list = []
    if result.is_file():
        want = {"jdk": fam_env(fam, "_RUNTIME", fam), "cpus": cpus, "sha": ident["sha"]["B" if arm == "B" else "A"]}
        try:
            data = report.parse(result.read_text())
            why = report.check(data, wl, arm, want)
            if not why:
                why = same_answers(out, fam, wl, data["bits"]["first"])
        except (ValueError, KeyError) as x:
            why = [f"cannot read the run: {x}"]
    else:
        why = ["no result file"]
    meta = {"name": name, "round": rnd, "fam": fam, "wl": wl, "slot": slot, "arm": arm, "rc": rc, "t0": t0, "t1": t1, "pkg_c_start": temp,
            "throttle_ms": core, "package_throttle_ms": pkg, "cpus": cpus, "why": why, "argv": argv}
    meta_path.write_text(json.dumps(meta) + "\n")
    took = "" if phase == "smoke" else f" {t1 - t0:.0f}s"  # the smoke shows no time of one arm
    print(f"{time.strftime('%H:%M:%S')} {name} rc={rc}{took} temp={temp} throttle_ms={core} package_throttle_ms={pkg} {'; '.join(why)}", flush=True)
    return meta


def round_units(rnd: int) -> list:
    """The units of round rnd: the JDK order alternates every round, the workload order every second round."""
    fams = spec.FAMS if rnd % 2 else tuple(reversed(spec.FAMS))
    names = tuple(spec.WORKLOADS)
    wls = names if (rnd - 1) // 2 % 2 == 0 else tuple(reversed(names))
    return [(f, w) for f in fams for w in wls]


def slot_order(rnd: int, slot: int, slots: int) -> str:
    """The arm order of slot (1-based) of round rnd: the six orders in turn over all the slots of a workload."""
    return ORDERS[((rnd - 1) * slots + slot - 1) % len(ORDERS)]


def run_unit(out: Path, phase: str, ident: dict, rnd: int, fam: str, wl: str) -> None:
    name = f"r{rnd:02d}.{fam}.{wl}"
    marker = out / "units" / f"{name}.done"
    if marker.is_file():
        print(f"skip unit {name} (done)", flush=True)
        return
    # a unit runs in one piece: the runs of an unfinished one are removed and it starts again
    for old in (out / "runs").glob(f"{name}.*"):
        old.unlink()
    slots = spec.WORKLOADS[wl]["slots"][phase]
    temp, waited = gate()
    print(f"unit {name} gate temp={temp} waited={waited:.0f}s", flush=True)
    names = []
    for slot in range(1, slots + 1):
        for arm in slot_order(rnd, slot, slots):
            meta = one_run(out, phase, ident, rnd, fam, wl, slot, arm)
            names.append(meta["name"])
            if meta["rc"] != 0 or meta["why"]:
                print(f"STOP: run {meta['name']} failed: rc={meta['rc']} {meta['why']}", flush=True)
                (out / "analysis.txt").write_text(f"STOPPED: run {meta['name']} failed: rc={meta['rc']} {meta['why']} (report nothing)\n")
                raise SystemExit(4)
    marker.write_text(json.dumps({"round": rnd, "fam": fam, "wl": wl, "runs": names, "gate_temp_c": temp, "gate_wait_s": round(waited, 1)}) + "\n")


def fake_run(ident: dict, rnd: int, fam: str, wl: str, slot: int, arm: str, result: Path, cpus: str) -> int:
    """Dry run only: a result file in the format of the harness with made-up values. Faults: aa, wide, margin, cost, throttle (set in one_run)
    give a report case; fail, identity, answers, bits, cores, params, state make a run fail its check; slow stops at the deadline (see main)."""
    r = random.Random(f"{rnd}.{fam}.{wl}.{slot}.{arm}")
    if FAULT == "fail" and (rnd, fam, wl, arm) == (1, "j25", spec.FIGURES[-1][1], "Z"):
        return 1
    sha = ident["sha"]["B" if arm == "B" else "A"]
    if FAULT == "identity" and arm == "B":
        sha = ident["sha"]["A"]
    shown = "999" if FAULT == "cores" else cpus
    params = dict(spec.params(wl))
    if FAULT == "params" and arm == "B":
        params["queries"] = "1"
    states = [dict(s) for s in spec.states(wl, arm)]
    if FAULT == "state" and arm == "B":
        states[-1][next(iter(states[-1]))] = "wrong"
    answers = f"{sum(map(ord, fam + wl)):016x}"
    if FAULT == "answers" and arm == "B":
        answers = "f" * 16
    last = "e" * 16 if FAULT == "bits" and arm == "B" else answers
    lines = [f"IDENT jdk={fam_env(fam, '_RUNTIME', fam)} cpus={shown} lanes=8 vector=true gc=G1_Young_Generation lib_sha256={sha}",
             "PARAMS " + " ".join(f"{k}={v}" for k, v in params.items())]
    lines += ["STATE " + " ".join(f"{k}={v}" for k, v in s.items()) for s in states]
    lines.append(f"BITS first={answers} last={last}")
    for index, (_figure, figure_wl, value, _unit, _scale) in enumerate(spec.FIGURES):
        if figure_wl != wl:
            continue
        v = 100000.0 * math.exp(r.gauss(0, 0.008))
        if FAULT == "cost" and arm == "B" and index == 0:
            v *= 1.20
        if FAULT == "margin" and arm == "B" and index == 1:
            v *= spec.MARGIN
        if FAULT == "aa" and arm == "Z" and index == 0 and fam == "j21":
            v *= 1.05
        if FAULT == "wide" and arm == "B" and index == 1 and fam == "j25":
            v *= math.exp(random.Random(f"w{rnd}").gauss(0.03, 0.25))
        lines.append(f"VALUE name={value} v={v:.1f}")
    lines += spec.fake_info(wl, arm) + ["SINK 1", "END ok"]
    result.write_text("\n".join(lines) + "\n")
    return 0


def main() -> int:
    phase, out = sys.argv[1], Path(sys.argv[2]).resolve()
    cfg = spec.PHASES[phase]
    (out / "runs").mkdir(parents=True, exist_ok=True)
    (out / "units").mkdir(parents=True, exist_ok=True)
    if DRY and not (out / "ident.json").is_file():
        (out / "ident.json").write_text(json.dumps({"sha": {"A": "a" * 64, "B": "b" * 64}}) + "\n")
    ident = json.loads((out / "ident.json").read_text())
    (out / "analysis.txt").unlink(missing_ok=True)
    deadline = float(os.environ.get("KIT_DEADLINE_H", "11.5")) * 3600
    start = time.monotonic()
    if not DRY and shutil.which(f"{fam_env('j21', '', '')}/bin/java") is None:
        raise SystemExit("no java in KIT_JDK21")
    started = 0

    def round_(k: int) -> bool:
        nonlocal started
        for fam, wl in round_units(k):
            if not (out / "units" / f"r{k:02d}.{fam}.{wl}.done").is_file():
                late = time.monotonic() - start > deadline or (DRY and FAULT == "slow" and started >= 5)
                if late:
                    print(f"deadline: no new unit after {deadline / 3600:.1f} h (round {k}, {fam} {wl})", flush=True)
                    return False
                started += 1
            run_unit(out, phase, ident, k, fam, wl)
        return True

    k, in_time = 1, True
    while in_time and k <= cfg["planned"]:
        in_time = round_(k)
        k += 1
    while in_time and k <= cfg["cap"] and report.fewest_clean_rounds(out, phase) < cfg["minc"]:
        in_time = round_(k)
        k += 1

    code, text = report.analyse(out, phase)
    (out / "analysis.txt").write_text(text)
    print(text, end="", flush=True)
    return code


if __name__ == "__main__":
    sys.exit(main())
