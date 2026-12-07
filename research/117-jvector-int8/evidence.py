#!/usr/bin/env python3
"""evidence.py RESULTSDIR OUT [--window START,END ...]: the Worker's lane evidence and the per-run .meta files of one claim, read only.
Prints: lane-evidence.json facts, the sample gaps, the sample windows with foreign load, per cell the package temperature and throttle of every timed run, and the runs that overlapped
a window (the given --window UTC times 'HH:MM:SS,HH:MM:SS' on the day of the run, and the foreign-load windows of lane-samples.jsonl). Then a SENSITIVITY line per cell (information, not a rule of the
README): the lat50 INT8/FP32 and the A/A ratio from ab.py with every round dropped in which any run overlapped such a window. Reporting file, not in SHA256SUMS."""
import datetime
import glob
import json
import os
import re
import subprocess
import sys

root, out = sys.argv[1], sys.argv[2]
LINK = None  # optional --link HH:MM:SS,HH:MM:SS: a window reported separately as "tailnet down" (the n set: 16:05:00,16:16:00)
_args = sys.argv[3:]
if "--link" in _args:
    _i = _args.index("--link")
    LINK = _args[_i + 1]
    _args = _args[:_i] + _args[_i + 2:]
base = os.path.join(root, out)
ev = json.load(open(os.path.join(base, "lane-evidence.json")))
samples = [json.loads(l) for l in open(os.path.join(base, "lane-samples.jsonl")) if l.strip()]
ts = lambda t: datetime.datetime.fromtimestamp(t, datetime.timezone.utc).strftime("%H:%M:%S")
print("lane evidence:", {k: ev[k] for k in ("cpus_allowed", "cpuset", "host_lane", "host_lane_mode", "governor", "no_turbo", "gate_temp_c", "gate_ok", "halted_by", "foreign_cpu_max", "foreign_trees", "pkg_c_start", "pkg_c_end", "throttle_ms", "throttle_max_ms", "sampled_s", "qualification")})
print("co-runners (job, lane, overlap_s):", [(c["job"], c["host_lane"], c["overlap_s"]) for c in ev["host_co_runners"]], "total overlap_s", round(sum(c["overlap_s"] for c in ev["host_co_runners"]), 1))
t = [s["t"] for s in samples]
gaps = [(ts(a), ts(b), round(b - a)) for a, b in zip(t, t[1:]) if b - a > 60]
print("sample count", len(samples), "from", ts(t[0]), "to", ts(t[-1]), "; gaps over 60 s (start, end, s):", gaps)
fw = [s["t"] for s in samples if (s.get("foreign_cpu") or 0) > 0.1 or (s.get("foreign_trees") or 0) > 0]
wins = []
for x in fw:
    if wins and x - wins[-1][1] < 30:
        wins[-1][1] = x
    else:
        wins.append([x, x])
print("foreign-load windows in the samples (UTC):", [(ts(a), ts(b)) for a, b in wins], "max foreign_cpu", max((s.get("foreign_cpu") or 0) for s in samples))
print("sample pkg_c range", min(s["pkg_c"] for s in samples), max(s["pkg_c"] for s in samples), "; throttle_ms in samples, max", max(s["throttle_ms"] for s in samples))
day = datetime.datetime.fromtimestamp(t[0], datetime.timezone.utc).date()
given = []
for w in _args:
    if w == "--window":
        continue
    a, b = w.split(",")
    mk = lambda h: datetime.datetime.combine(day, datetime.time.fromisoformat(h), tzinfo=datetime.timezone.utc).timestamp()
    given.append((mk(a), mk(b)))
allw = [(a - 5, b + 5) for a, b in wins] + given
for cell in sorted(d for d in os.listdir(base) if os.path.isdir(os.path.join(base, d))):
    ab = os.path.join(base, cell, "ab")
    runs = []
    for f in glob.glob(os.path.join(ab, "*.meta")):
        arm, metric, k = os.path.basename(f)[:-5].split(".")
        m = json.load(open(f))
        runs.append((int(k), metric, arm, m))
    runs.sort(key=lambda r: (r[0], r[3]["t0"]))
    hit = [(k, metric, arm) for k, metric, arm, m in runs if any(m["t0"] <= b and m["t1"] >= a for a, b in allw)]
    badrounds = sorted({k for k, _, _ in hit})
    if LINK:
        _a, _b = LINK.split(",")
        _mk = lambda h: datetime.datetime.combine(day, datetime.time.fromisoformat(h), tzinfo=datetime.timezone.utc).timestamp()
        link = (_mk(_a), _mk(_b))
        linkhit = [(k, metric, arm) for k, metric, arm, m in runs if m["t0"] <= link[1] and m["t1"] >= link[0]]
    print(f"\n{cell}: {len(runs)} runs, rounds {min(r[0] for r in runs)}..{max(r[0] for r in runs)}, first start {ts(min(r[3]['t0'] for r in runs))}, last end {ts(max(r[3]['t1'] for r in runs))} UTC; pkg_c at run start {min(r[3]['pkg_c'] for r in runs)}..{max(r[3]['pkg_c'] for r in runs)}; throttle_ms total {sum(r[3]['throttle_ms'] for r in runs)}, max {max(r[3]['throttle_ms'] for r in runs)}")
    print(f"  runs overlapping a co-runner or foreign-load window: {len(hit)} in rounds {badrounds}" + (f"; runs overlapping {LINK} UTC (tailnet down): {len(linkhit)}" if LINK else ""))
    # sensitivity: drop whole rounds with any overlapped run, rerun ab.py on the figure files with those rounds removed
    ab_py = os.path.join(os.path.dirname(os.path.abspath(__file__)), "ab.py")
    for fig in ("lat50-jv-FP32-vs-jv-INT8", "lat50-jv-FP32-vs-jv-FP32-aa"):
        src = os.path.join(ab, f"fig-{fig}.jsonl")
        if not os.path.exists(src):
            print("  no figure file", fig, "(re-run to_jsonl_java.py on the pulled folder first)")
            continue
        rows = [json.loads(l) for l in open(src) if l.strip()]
        tmp = os.path.join("/tmp", f"evidence-{os.getpid()}-{fig}.jsonl")
        with open(tmp, "w") as o:
            for r in rows:
                if r["round"] not in badrounds:
                    o.write(json.dumps(r) + "\n")
        res = subprocess.run([sys.executable, ab_py, tmp], capture_output=True, text=True).stdout
        os.remove(tmp)
        n = re.search(r"clean pairs (\d+)", res)
        m = re.search(r"median ratio B vs A ([\d.]+)\s+95% CI \[([\d.]+), ([\d.]+)\]", res)
        print(f"  SENSITIVITY {fig} without rounds {badrounds}: " + (f"{m.group(1)} [{m.group(2)}, {m.group(3)}], {n.group(1)} clean pairs" if m and n else res.strip().splitlines()[-1] if res.strip() else "no output"))
