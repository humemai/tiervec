#!/usr/bin/env python3
"""Runs one `dbtest run` and reads /proc and the control group from this separate process, then compares with the result line.

usage: crosscheck.py OUT.jsonl MEMORY_MAX dbtest run ... --out OUT.jsonl

The run gets a control group of its own; this sampler and its interpreter stay outside it.
"""

import json
import subprocess
import sys
import time


def read(path):
    try:
        with open(path) as f:
            return f.read()
    except OSError:
        return ""


def field(text, key):
    return next((int(x.split()[1]) for x in text.splitlines() if x.startswith(key)), 0)


def main():
    out, limit, cmd = sys.argv[1], sys.argv[2], sys.argv[3:]
    scope = ["systemd-run", "--user", "--scope", "-q", "-p", f"MemoryMax={limit}", "-p", "MemorySwapMax=0"]
    # "-": stay in the caller's group (a host's job has its own group and limits, which a new scope would leave)
    child = subprocess.Popen(cmd if limit == "-" else scope + cmd, stdout=subprocess.DEVNULL if limit != "-" else None)  # --scope execs: child.pid is the run
    own, group, cpu = "" if limit == "-" else read("/proc/self/cgroup"), "", 0.0
    samples, written = [], 0
    while child.poll() is None:
        samples.append((time.time(), field(read(f"/proc/{child.pid}/status"), "VmRSS:") / 1024))
        written = max(written, field(read(f"/proc/{child.pid}/io"), "write_bytes:"))
        theirs = read(f"/proc/{child.pid}/cgroup")
        if theirs and theirs != own:
            group = "/sys/fs/cgroup" + theirs.strip().split("::")[1]
        if group:
            cpu = max(cpu, field(read(group + "/cpu.stat"), "usage_usec ") / 1e6)
        time.sleep(0.02)
    if limit == "-":
        cpu = None  # the group's total holds other processes too: CPU is not compared
    with open(out) as f:
        line = json.loads(f.read().splitlines()[-1])
    names = ("first_build_under_writes", "build", "stream", "rebuild_under_load")
    named = [(k, line[k]["phase"]) for k in names if line.get(k)]
    phases = [p for _, p in named]
    their_cpu = sum(p["cpu_user_s"] + p["cpu_system_s"] for p in phases)
    their_io = sum(p["write_bytes"] for p in phases)
    checks = {}
    # the process sampled from here, inside each phase's own time window, against the kernel peak the line reports for that phase
    for name, p in named:
        seen = [m for t, m in samples if p["end_unix_s"] - p["seconds"] <= t <= p["end_unix_s"]]
        if seen:
            a, b = max(seen), p["rss_peak_mb"]
            checks[f"peak RSS MB in {name} (outside sample, line)"] = (a, b, a <= b * 1.05 and (a >= b * 0.8 or p["seconds"] < 2))
    if cpu is not None:
        checks["CPU s (whole run outside, phases in line)"] = (cpu, their_cpu, their_cpu <= cpu * 1.02)
    checks["bytes written (whole run outside, phases in line)"] = (written, their_io, their_io <= written * 1.02)
    for name, (a, b, ok) in checks.items():
        print(f"{'ok ' if ok else 'BAD'} {name}: {a:.1f} {b:.1f}")
    sys.exit(child.returncode or (0 if all(c[2] for c in checks.values()) else 1))


if __name__ == "__main__":
    main()
