#!/usr/bin/env python3
"""study.py PHASE OUTDIR: the rounds of the third #169 study (tiervec results/169/README.md, "Third study"). Every timed run is one fresh
JVM of the harness of results/169 (KernMicro or SearchP50) with the library classes of one arm, from the pinned build in VK_BUILD.
run_ab.sh checks the pins and calls this file. Standard library only. PHASE: smoke (one round, one run per arm and unit), dry (the same,
no temperature gate; run_ab.sh's dry run), main (the study). VK_STANDIN=1 replaces the JVM with a stand-in that writes made-up result
files (it tests this file and analyze.py, it measures nothing); VK_STANDIN_FAULT=NAME injects one case into the stand-in (see fake_run).
Exit status: analyze.py's (0 every figure read, 3 a figure not read), 4 a run failed a check or did not finish."""
import json
import math
import os
import random
import re
import shutil
import subprocess
import sys
import threading
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import analyze as report  # noqa: E402  (the kit's own file, covered by SHA256SUMS)

# the mini's Worker halts every timed lane when a command line matches one of these: refuse before starting such a process
FORBIDDEN = re.compile(r"runner\.py|q[VN][0-9]{2}\.sh")
STANDIN = os.environ.get("VK_STANDIN") == "1"
FAULT = os.environ.get("VK_STANDIN_FAULT", "")
JVM_FLAGS = ["-Xms1g", "-Xmx1g", "-XX:+AlwaysPreTouch", "--add-modules", "jdk.incubator.vector"]
ORDERS = ("ABZ", "BZA", "ZAB", "ZBA", "BAZ", "AZB")
TIMEOUT_S = {"micro": 300, "search": 600}
MAIN_CLASS = {"micro": "ai.humem.tiervec.KernMicro", "search": "ai.humem.tiervec.SearchP50"}


def cpus_allowed() -> str:
    for line in Path("/proc/self/status").read_text().splitlines():
        if line.startswith("Cpus_allowed_list:"):
            return line.split(":", 1)[1].strip()
    raise SystemExit("cannot read Cpus_allowed_list")


def expand(cpu_list: str) -> list[int]:
    out: list[int] = []
    for part in cpu_list.split(","):
        a, _, b = part.partition("-")
        out.extend(range(int(a), int(b or a) + 1))
    return out


def package_temp_c() -> int:
    for z in sorted(Path("/sys/class/thermal").glob("thermal_zone*")):
        try:
            if (z / "type").read_text().strip() == "x86_pkg_temp":
                return int((z / "temp").read_text()) // 1000
        except OSError:
            continue
    return -1


def throttle(cpus: list[int], kind: str):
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


def gate(phase: str) -> tuple[int, float]:
    """Wait until the package is at most VK_GATE_C, at most VK_GATE_MAX_S; the unit starts after that and the temperature is recorded."""
    limit, cap = int(os.environ.get("VK_GATE_C", "80")), int(os.environ.get("VK_GATE_MAX_S", "180"))
    start = time.monotonic()
    while not STANDIN and phase != "dry" and package_temp_c() > limit and time.monotonic() - start < cap:
        time.sleep(5)
    return package_temp_c(), time.monotonic() - start


def fam_env(fam: str, key: str, standin_value: str) -> str:
    name = f"VK_JDK{fam[1:]}{key}"
    return os.environ.get(name, standin_value) if STANDIN else os.environ[name]


def argv_of(fam: str, wl: str, arm: str) -> list[str]:
    java = f"{fam_env(fam, '', '/standin/' + fam)}/bin/java"
    build = Path(os.environ.get("VK_BUILD", "/standin/build"))
    classes = build / ("classes-B" if arm == "B" else "classes-A")
    cfg, prefix = (report.MICRO, "m.") if wl == "micro" else (report.SEARCH, "s.")
    keys = {"warm": "warm", "blocks": "blocks", "b768": "b768", "b128": "b128"} if wl == "micro" else \
        {"n": "n", "queries": "nq", "warm_passes": "warm", "timed_passes": "passes"}
    props = [f"-D{prefix}{prop}={cfg[k]}" for k, prop in keys.items()]
    return [java, *JVM_FLAGS, *props, "-cp", f"{build / 'classes-H'}:{classes}", MAIN_CLASS[wl]]


def run_jvm(argv: list[str], result: Path, errors: Path, timeout_s: int) -> tuple[int, int]:
    """(exit code, max RSS in KiB) of one JVM; 124 when it ran past timeout_s and was killed."""
    killed = threading.Event()
    with open(result, "w") as o, open(errors, "w") as e:
        p = subprocess.Popen(argv, stdin=subprocess.DEVNULL, stdout=o, stderr=e)

        def kill() -> None:
            killed.set()
            p.kill()

        timer = threading.Timer(timeout_s, kill)
        timer.start()
        try:
            _, status, usage = os.wait4(p.pid, 0)
        finally:
            timer.cancel()
        p.returncode = os.waitstatus_to_exitcode(status)
    return (124 if killed.is_set() else p.returncode), usage.ru_maxrss


def one_run(out: Path, phase: str, ident: dict, rnd: int, fam: str, wl: str, slot: int, arm: str) -> dict:
    name = f"r{rnd:02d}.{fam}.{wl}.s{slot}.{arm}"
    result, errors, meta_path = out / "runs" / f"{name}.txt", out / "runs" / f"{name}.stderr", out / "runs" / f"{name}.meta.json"
    argv = argv_of(fam, wl, arm)
    for a in argv:
        if FORBIDDEN.search(a):
            raise SystemExit(f"refused: an argument matches a pattern that halts the timed lanes: {a}")
    cpus = cpus_allowed()
    lane = expand(cpus)
    temp = package_temp_c()
    core0, pkg0, t0 = throttle(lane, "core"), throttle(lane[:1], "package"), time.time()
    if STANDIN:
        rc, rss = fake_run(ident, rnd, fam, wl, slot, arm, result, cpus), 0
        errors.write_text("")
    else:
        rc, rss = run_jvm(argv, result, errors, TIMEOUT_S[wl])
    t1 = time.time()
    core, pkg = delta(core0, throttle(lane, "core")), delta(pkg0, throttle(lane[:1], "package"))
    if STANDIN:
        # the stand-in has no sensors: zero throttling, unless the fault asks for it
        t1 = t0 + 5.0
        core, pkg = (500 if FAULT == "throttle" and fam == "j21" and wl == "micro" and arm == "B" and slot == 1 and rnd % 3 == 0 else 0), 0
    why: list[str] = []
    if result.is_file():
        want = {"jdk": fam_env(fam, "_RUNTIME", fam), "cpus": cpus, "sha": ident["vkern"]["B" if arm == "B" else "A"]}
        try:
            why = report.check(report.parse(result.read_text(), wl), wl, arm, want)
        except (ValueError, KeyError) as x:
            why = [f"cannot read the run: {x}"]
    else:
        why = ["no result file"]
    meta = {"name": name, "round": rnd, "fam": fam, "wl": wl, "slot": slot, "arm": arm, "rc": rc, "t0": t0, "t1": t1, "pkg_c_start": temp,
            "throttle_ms": core, "package_throttle_ms": pkg, "max_rss_kb": rss, "cpus": cpus, "why": why, "argv": argv}
    meta_path.write_text(json.dumps(meta) + "\n")
    took = "" if phase != "main" else f" {t1 - t0:.0f}s"  # the smoke and the dry run show no time of one arm
    print(f"{time.strftime('%H:%M:%S')} {name} rc={rc}{took} temp={temp} throttle_ms={core} package_throttle_ms={pkg} {'; '.join(why)}", flush=True)
    return meta


def round_units(rnd: int) -> list[tuple[str, str]]:
    """The units of round rnd: the JDK order alternates every round, the workload order every second round."""
    fams = report.FAMS if rnd % 2 else tuple(reversed(report.FAMS))
    wls = report.WLS if (rnd - 1) // 2 % 2 == 0 else tuple(reversed(report.WLS))
    return [(f, w) for f in fams for w in wls]


def slot_order(rnd: int, slot: int, slots: int) -> str:
    """The arm order of slot (1-based) of round rnd: the six orders in turn over all the slots of a workload."""
    return ORDERS[((rnd - 1) * slots + slot - 1) % len(ORDERS)]


def stop(out: Path, text: str) -> None:
    print(f"STOP: {text}", flush=True)
    (out / "analysis.txt").write_text(f"STOPPED: {text} (report nothing)\n")
    raise SystemExit(4)


def run_unit(out: Path, phase: str, ident: dict, rnd: int, fam: str, wl: str) -> None:
    name = f"r{rnd:02d}.{fam}.{wl}"
    marker = out / "units" / f"{name}.done"
    if marker.is_file():
        print(f"skip unit {name} (done)", flush=True)
        return
    # a unit runs in one piece: the runs of an unfinished one are removed and it starts again
    for old in (out / "runs").glob(f"{name}.*"):
        old.unlink()
    slots = report.PHASES[phase]["slots"][wl]
    temp, waited = gate(phase)
    print(f"unit {name} gate temp={temp} waited={waited:.0f}s", flush=True)
    names = []
    for slot in range(1, slots + 1):
        for arm in slot_order(rnd, slot, slots):
            meta = one_run(out, phase, ident, rnd, fam, wl, slot, arm)
            names.append(meta["name"])
            if meta["rc"] != 0 or meta["why"]:
                stop(out, f"run {meta['name']} failed: rc={meta['rc']} {meta['why']}")
    if wl == "micro":
        # A, B, and Z compute the same lane order: their result bits must agree on the same data
        parsed = [(n, report.parse((out / "runs" / f"{n}.txt").read_text(), wl)) for n in names]
        why = report.bits_disagree(parsed)
        if why:
            stop(out, f"unit {name}: " + "; ".join(why))
    marker.write_text(json.dumps({"round": rnd, "fam": fam, "wl": wl, "runs": names, "gate_temp_c": temp, "gate_wait_s": round(waited, 1)}) + "\n")


def fake_run(ident: dict, rnd: int, fam: str, wl: str, slot: int, arm: str, result: Path, cpus: str) -> int:
    """Stand-in only: a result file in the format of the harness with made-up figures. Faults: aa, wide, faster, slower, throttle (set in
    one_run), recall give a report case; fail, identity, bits, crossbits, cores make a run or a unit fail its check."""
    r = random.Random(f"{rnd}.{fam}.{wl}.{slot}.{arm}")
    if FAULT == "fail" and (rnd, fam, wl, arm) == (2, "j25", "micro", "Z"):
        return 1
    sha = ident["vkern"]["B" if arm == "B" else "A"]
    if FAULT == "identity" and arm == "B":
        sha = ident["vkern"]["A"]
    shown = "999" if FAULT == "cores" else cpus
    lines = [f"IDENT jdk={fam_env(fam, '_RUNTIME', fam)} cpus={shown} lanes=8 vector=true q8vk=true vkern_sha256={sha}"]

    def value(base: float, figure: str) -> float:
        v = base * math.exp(r.gauss(0, 0.01))
        if arm == "B" and FAULT == "slower" and figure in ("dot768", "search"):
            v *= 1.10
        if arm == "B" and FAULT == "faster" and figure in ("dot128", "l2128"):
            v *= 0.80
        if arm == "Z" and FAULT == "aa" and figure == "dot128" and fam == "j21":
            v *= 1.05
        if arm == "B" and FAULT == "wide" and figure == "dotq8768" and fam == "j25":
            v *= math.exp(random.Random(f"w{rnd}").gauss(0.03, 0.25))
        return v

    if wl == "micro":
        lines.append("PARAMS " + " ".join(f"{k}={v}" for k, v in report.MICRO.items()))
        for k, n in report.CELLS:
            same = "0000abce" if FAULT == "crossbits" and arm == "B" else "0000abcd"
            last = "0000abcf" if FAULT == "bits" and arm == "A" else same
            lines.append(f"BITS kernel={k} n={n} first={same} warm={same} last={last}")
        for k, n in report.CELLS:
            calls = report.MICRO["blocks"] * (report.MICRO["b768"] if n == 768 else report.MICRO["b128"])
            v = value(100.0 if n == 768 else 20.0, f"{k}{n}")
            lines.append(f"MICRO kernel={k} n={n} ns={v:.5f} ns_med={v:.5f} ns_min={v:.5f} ns_max={v:.5f} calls={calls} alloc_b_per_call=0.00")
        lines.append("GC timed_collections=0 timed_ms=0")
    else:
        lines.append("PARAMS " + " ".join(f"{k}={v}" for k, v in report.SEARCH.items()))
        recall = 0.97 if FAULT == "recall" and arm == "B" else 0.99
        p50 = value(200000.0, "search")
        lines.append(f"SEARCH samples={report.SEARCH['queries'] * report.SEARCH['timed_passes']} p50_ns={p50:.0f} p99_ns={2 * p50:.0f} "
                     f"mean_ns={1.1 * p50:.1f} recall={recall:.6f} build_s=10.000")
    lines += ["SINK 1", "END ok"]
    result.write_text("\n".join(lines) + "\n")
    return 0


def main() -> int:
    phase, out = sys.argv[1], Path(sys.argv[2]).resolve()
    cfg = report.PHASES[phase]
    (out / "runs").mkdir(parents=True, exist_ok=True)
    (out / "units").mkdir(parents=True, exist_ok=True)
    ident_path = Path(os.environ.get("VK_IDENT", str(HERE / "ident.json")))
    ident = {"vkern": {"A": "a" * 64, "B": "b" * 64}} if STANDIN else json.loads(ident_path.read_text())
    (out / "analysis.txt").unlink(missing_ok=True)
    # no new unit after VK_DEADLINE_H hours of this launch, nor within 10 minutes of the Worker's NIGHT_DEADLINE (epoch seconds)
    deadline = time.time() + float(os.environ.get("VK_DEADLINE_H", "6")) * 3600
    if os.environ.get("NIGHT_DEADLINE"):
        deadline = min(deadline, float(os.environ["NIGHT_DEADLINE"]) - 600)
    if not STANDIN:
        for fam in report.FAMS:
            if shutil.which(f"{fam_env(fam, '', '')}/bin/java") is None:
                raise SystemExit(f"no java in VK_JDK{fam[1:]}")

    def round_(k: int) -> bool:
        for fam, wl in round_units(k):
            if time.time() > deadline and not (out / "units" / f"r{k:02d}.{fam}.{wl}.done").is_file():
                print(f"deadline: no new unit (round {k}, {fam} {wl})", flush=True)
                return False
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
