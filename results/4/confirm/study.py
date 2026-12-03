#!/usr/bin/env python3
"""study.py PHASE OUTDIR: the rounds of the confirmatory run of tiervec#4 (the deciding arms only; report.PHASES holds the arms). Every timed run is one fresh JVM of the harness (PacedWrites): it builds the base, streams the
inserts under one merge policy (or builds the sealed reference), and measures. PREREG.md has the question, the figures, and the rules; run_ab.sh
checks the pins and calls this file. Standard library only. MP_DRYRUN=1 replaces the JVM with a stand-in that writes made-up result files (it
tests this file and report.py, it measures nothing); MP_DRY_FAULT=throttle|aa|fail|keepup injects one kind of failure into the stand-in.
Exit status: report.py's (0 read, 2 INVALID, 3 WEAK), 4 a run failed."""
import json
import os
import random
import re
import subprocess
import sys
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import report  # noqa: E402  (the kit's own file, covered by SHA256SUMS)

# the Worker halts every timed lane when a command line matches one of these: refuse before starting such a process
FORBIDDEN = re.compile(r"runner\.py|q[VN][0-9]{2}\.sh")
DRY = os.environ.get("MP_DRYRUN") == "1"
FAULT = os.environ.get("MP_DRY_FAULT", "")
JVM_FLAGS = ["-Xms8g", "-Xmx8g", "-XX:+UseG1GC"]
BUILD_THREADS = 4  # the library default on a lane with at least 5 cpus; checked in every run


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
    for d in sorted(Path("/sys/class/hwmon").glob("hwmon*")):
        try:
            if (d / "name").read_text().strip() == "coretemp":
                return int((d / "temp1_input").read_text()) // 1000
        except OSError:
            continue
    return -1


def throttle(cpus: list[int]):
    """([core throttle ms of every cpu], package throttle ms of the first); None when one of them cannot be read."""
    try:
        base = "/sys/devices/system/cpu/cpu{}/thermal_throttle/{}_throttle_total_time_ms"
        return [int(Path(base.format(c, "core")).read_text()) for c in cpus], int(Path(base.format(cpus[0], "package")).read_text())
    except (OSError, ValueError):
        return None


def gate() -> tuple[int, float]:
    """Wait until the package is at most MP_GATE_C, at most 600 s; the run goes on after that and its start temperature is recorded."""
    limit = int(os.environ["MP_GATE_C"])
    start = time.monotonic()
    while not DRY and package_temp_c() > limit and time.monotonic() - start < 600:
        time.sleep(10)
    return package_temp_c(), time.monotonic() - start


def data_dir(ds: str) -> str:
    root = os.environ.get("MP_DBPEDIA_ROOT" if ds == "dbpedia" else "MP_SIFT_ROOT", "data")
    return f"{root}/{report.DATASETS[ds]['dir']}"


def params_of(cfg: dict, ds: str, arm: str) -> dict:
    """The options of the harness for a run; the PARAMS line must show them."""
    p = {"base": str(report.BASE), "inserts": str(cfg["inserts"]), "rate": str(report.DATASETS[ds]["rate"]), "search-rate": "100", "idle-seconds": str(cfg["idle"]),
         "queries": "1000", "k": "10", "ef": "100", "targets": "0.95,0.99", "reps": str(cfg["reps"]), "efc": "200", "m": "16", "tail-limit": "2000",
         "small-limit": "1000", "build-threads": "0", "seed": "42"}
    p.update(report.ARMS[arm])
    return p


def argv_of(cfg: dict, ds: str, arm: str, result: Path, label: str) -> list[str]:
    jvm = [os.environ.get("MP_JVM", "java"), *JVM_FLAGS, "--add-modules", "jdk.incubator.vector", "--enable-native-access=ALL-UNNAMED",
           "-cp", os.environ.get("MP_CLASSES", "classes"), "ai.humem.tiervec.PacedWrites"]
    args = ["--data", data_dir(ds)]
    for key, value in params_of(cfg, ds, arm).items():
        args += [f"--{key}", value]
    return jvm + args + ["--host-label", label, "--out", str(result)]


def check_result(cfg: dict, ds: str, arm: str, result: Path, cpus: str) -> list[str]:
    """Why a run does not count; empty when it does."""
    if not result.is_file():
        return ["no result file"]
    try:
        d = report.parse(result)
    except (ValueError, KeyError) as e:
        return [f"cannot read the run: {e}"]
    why = []
    if d["last"] != "PW-END":
        why.append("no PW-END")
    if not d["summary"].startswith("PW-SUMMARY status=OK failures=0"):
        why.append("PW-SUMMARY is not OK")
    if "kernels=vector" not in d["vector"]:
        why.append("the vector kernels were not in use")
    if f" cpusAllowedList={cpus} " not in d["cpu"]:
        why.append(f"the JVM did not run on the cores {cpus}")
    missing = [f for f in JVM_FLAGS if f not in d["jvm"]]
    if missing:
        why.append(f"the JVM did not get the flags {missing}")
    want = params_of(cfg, ds, arm)
    got = {k: d["params"].get(k) for k in want}
    if got != want:
        why.append(f"the PARAMS line differs: { {k: v for k, v in got.items() if v != want[k]} }")
    if not d["base"] or d["base"].get("buildThreads") != str(BUILD_THREADS):
        why.append(f"the tier did not build with {BUILD_THREADS} threads")
    rows = report.BASE + cfg["inserts"]
    if not d["data"] or d["data"].get("rows") != str(rows) or d["data"].get("metric") != report.DATASETS[ds]["metric"]:
        why.append("the DATA line has other rows or another metric")
    if not d["final"] or d["final"].get("live") != str(rows):
        why.append("the FINAL line has another live count")
    splits = ["false"] if arm == "ref" else ["false", "true"]
    if sorted(d["search"]) != splits or sorted(d["matched"]) != sorted((s, t) for s in splits for t in report.TARGETS):
        why.append("a SEARCH or MATCHED line is missing")
    if arm == "ref":
        if d["final"] and d["final"].get("segments") != "1":
            why.append("the sealed reference is not one segment")
    elif not (d["stream"] and d["window"] and d["whole"] and d["drain"] and d["drain"].get("idle") == "true"):
        why.append("a stream line is missing or the tier did not become idle")
    return why


def one_run(cfg: dict, out: Path, ds: str, arm: str, name: str, label: str) -> dict:
    result, meta_path = out / "runs" / f"{name}.txt", out / "runs" / f"{name}.meta.json"
    if meta_path.is_file():
        meta = json.loads(meta_path.read_text())
        if meta["rc"] == 0 and not meta["why"]:
            print(f"skip {name} (done)", flush=True)
            return meta
    result.unlink(missing_ok=True)
    argv = argv_of(cfg, ds, arm, result, label)
    for a in argv:
        if FORBIDDEN.search(a):
            raise SystemExit(f"refused: an argument matches a pattern that halts the timed lanes: {a}")
    temp, waited = gate()
    cpus = cpus_allowed()
    lane = expand(cpus)
    before, t0 = None if DRY else throttle(lane), time.time()
    if DRY:
        rc = fake_run(cfg, ds, arm, name, result, cpus, argv)
    else:
        with open(out / "runs" / f"{name}.log", "w") as log:
            try:
                rc = subprocess.run(argv, stdout=log, stderr=subprocess.STDOUT, timeout=cfg["timeout_s"]).returncode
            except subprocess.TimeoutExpired:
                rc = 124
    t1 = time.time()
    core = package = None
    if DRY:
        # the stand-in has no sensors: zero throttling, unless a fault asks for it
        t1 = t0 + 1000.0
        core, package = (50000 if FAULT == "throttle" and ds == "dbpedia" and arm == "r10" else 0), 0
    else:
        after = throttle(lane)
        if before is not None and after is not None:
            core, package = max(b - a for a, b in zip(before[0], after[0])), after[1] - before[1]
    meta = {"dataset": ds, "arm": arm, "name": name, "rc": rc, "t0": t0, "t1": t1, "pkg_c_start": temp, "gate_wait_s": round(waited, 1),
            "core_throttle_ms": core, "package_throttle_ms": package, "cpus": cpus, "why": check_result(cfg, ds, arm, result, cpus), "argv": argv}
    meta_path.write_text(json.dumps(meta) + "\n")
    print(f"{time.strftime('%H:%M:%S')} {name} rc={rc} {t1 - t0:.0f}s temp={temp} core_throttle_ms={core} package_throttle_ms={package} {'; '.join(meta['why'])}", flush=True)
    return meta


def round_order(cfg: dict, k: int, datasets: list[str], arms: list[str]) -> list[tuple[str, str]]:
    """The units of round k: the datasets in turn first, and inside a dataset the arms rotated by one place per round."""
    sets = datasets if k % 2 else datasets[::-1]
    i = (k - 1) % len(arms)
    return [(ds, a) for ds in sets for a in arms[i:] + arms[:i]]


def fake_run(cfg: dict, ds: str, arm: str, name: str, result: Path, cpus: str, argv: list[str]) -> int:
    """Dry run only: a result file in the format of the harness with made-up figures."""
    if FAULT == "fail" and name == "sift.r10.r02":
        return 1
    r = random.Random(name)
    rows = report.BASE + cfg["inserts"]
    p = params_of(cfg, ds, arm)
    speed = {"def": 1.0, "defaa": 1.0, "r10": 0.65, "ref": 0.62, "cap1": 0.63, "cap2": 0.8, "r05": 0.66, "r20": 0.68}[arm]
    if FAULT == "aa" and arm == "defaa" and ds == "sift":
        speed = 1.3
    lines = ["PW-RESULT format=1 harness=ai.humem.tiervec.PacedWrites",
             f'CPU model="dry" cpusAllowedList={cpus} availableProcessors=12',
             f"JVM maxHeapMiB=8192 collectors=dry args=[{', '.join(a for a in argv if a.startswith('-X'))}]",
             "VECTORAPI module=true kernels=vector lanes=8 scalarProperty=null",
             "PARAMS " + " ".join(f"{k}={v}" for k, v in sorted(p.items())),
             f"DATA rows={rows} base={report.BASE} inserts={cfg['inserts']} queries=1000 dim=1 metric={report.DATASETS[ds]['metric']} orderCrc=0000{len(ds):04x} first1000Crc=0000abcd loadSeconds=1.0",
             "CONFIG Config[dry]",
             f"BASE rows={rows if arm == 'ref' else report.BASE} seconds=30.0 segments=1 buildThreads={BUILD_THREADS}"]
    splits = ["false"] if arm == "ref" else ["false", "true"]
    if arm == "ref":
        lines.append("LAT phase=idle split=false samples=6000 p50us=900.0 p99us=2000.0 p999us=3000.0 maxUs=4000.0")
    else:
        for s in splits:
            lines.append(f"LAT phase=idle-before split={s} samples=3000 p50us=900.0 p99us=2000.0 p999us=3000.0 maxUs=4000.0")
        busy = 0.95 if (FAULT == "keepup" and arm == "r10") else (0.99 if arm == "cap1" else 0.45)
        waits = 7 if busy > 0.8 else 0
        lines.append(f"STREAM inserts={cfg['inserts']} rate={p['rate']} seconds=200.0 achievedRate={p['rate']} maxLagMs=5 backpressureWaits={waits} seals=40 merges=20"
                     f" bigMerges=6 busyShare={busy:.4f} sealSeconds=10.0 mergeSeconds={busy * 200 - 10:.1f} sealedVectors={cfg['inserts']} mergedVectors=800000 searches=20000")
        n_big = 3 if arm == "r20" else 6
        amp = "NA" if n_big < 5 else f"{ {'r10': 10.4, 'r05': 21.0, 'cap1': 34.0}.get(arm, 4.0) * r.uniform(0.99, 1.01):.4f}"
        lines += [f"BIG i={i + 1} atSeconds={10 * i}.0 adds={12000 * (i + 1)} mergedVectors={120000 * (i + 1)}" for i in range(n_big)]
        lines += [f"WINDOW bigMerges={n_big} writeAmp={amp} fromAdds=12000 toAdds=72000",
                  f"WHOLE adds={cfg['inserts']} mergedVectorsAfterDrain=800000 mergeWriteAmp=10.0"]
        for s in splits:
            for phase, p99 in (("stream-quiet", 2200.0), ("stream-seal", 2500.0), ("stream-merge", 3000.0)):
                lines.append(f"LAT phase={phase} split={s} samples=3000 p50us=950.0 p99us={p99 * r.uniform(0.98, 1.02):.1f} p999us=5000.0 maxUs=9000.0")
        lines.append("DRAIN seconds=5.0 idle=true merges=1")
        for s in splits:
            lines.append(f"LAT phase=idle-after split={s} samples=3000 p50us=900.0 p99us=2000.0 p999us=3000.0 maxUs=4000.0")
    segments = {"def": 7, "defaa": 7, "ref": 1}.get(arm, 2)
    lines += [f"FINAL live={rows} segments={segments} segmentSizes=[{rows}] tail=0 bytesHeld=1000000", f"EXACT queries=1000 rows={rows} seconds=1.0 threads=12"]
    for s in splits:
        factor = speed * (0.95 if s == "true" else 1.0) * r.uniform(0.995, 1.005)
        lines.append(f"SEARCH split={s} k=10 ef=100 recall={0.985 + r.uniform(-0.001, 0.001):.5f} p50us={1000 * factor:.3f} p99us={2000 * factor:.3f} meanUs={1100 * factor:.3f} samples=5000")
        for target in report.TARGETS:
            lines.append(f"MATCHED split={s} target={target} status=ok efLo=20 efHi=23 recallLo=0.94000 recallHi=0.99500"
                         f" p50us={(800 if target == '0.95' else 1500) * factor:.3f} p99us={2000 * factor:.3f} meanUs={1100 * factor:.3f}")
    lines += ["MEMORY end rssPeakMB=9000 heapUsedMB=3000 bytesHeld=1000000", "PW-SUMMARY status=OK failures=0 wallSeconds=1", "PW-END"]
    result.write_text("\n".join(lines) + "\n")
    return 0


def main() -> int:
    phase, out = sys.argv[1], Path(sys.argv[2]).resolve()
    cfg = report.PHASES[phase]
    (out / "runs").mkdir(parents=True, exist_ok=True)
    label = f"mini-i9-12900HK-{os.environ.get('HUMEM_HOST_LANE', 'dry')}"

    def round_(k: int, datasets: list[str], arms: list[str]) -> None:
        for ds, arm in round_order(cfg, k, datasets, arms):
            meta = one_run(cfg, out, ds, arm, f"{ds}.{arm}.r{k:02d}", label)
            if meta["rc"] != 0 or meta["why"]:
                print(f"STOP: run {meta['name']} failed: rc={meta['rc']} {meta['why']}", flush=True)
                code, text = report.analyse(out, phase)
                (out / "analysis.txt").write_text(text + f"STOPPED: run {meta['name']} failed (report nothing)\n")
                raise SystemExit(4)

    k = 1
    while k <= cfg["planned"]:
        round_(k, cfg["datasets"], cfg["arms"])
        k += 1
    # further rounds run only the gating arms, and only for a dataset that still lacks clean pairs
    while k <= cfg["cap"]:
        short = report.lacking(out, cfg["datasets"], cfg["minc"])
        if not short:
            break
        round_(k, short, report.GATING)
        k += 1

    other = None
    if phase.startswith("main-"):
        # the dataset that this rerun did not run is read from its own rerun when there is one (it replaces the runs of main), else from main
        rest = next(ds for ds in report.DATASETS if ds not in cfg["datasets"])
        other = next((d for d in (out.parent / f"main-{rest}-r2", out.parent / "main") if (d / "runs").is_dir()), None)
    code, text = report.analyse(out, phase, other)
    (out / "analysis.txt").write_text(text)
    print(text, flush=True)
    return code


if __name__ == "__main__":
    sys.exit(main())
