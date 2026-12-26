"""The facts of the machine that ran the benchmark. No host name, user name, address, or path is read into the file.

uv run --no-project python -I machine.py collect <out.json> <source tree> <work folder> lib=<library>:<adapter>...
uv run --no-project python -I machine.py render <machine.json> --into docs/machine.md
"""

import json
import os
import platform
import re
import subprocess
import sys
from pathlib import Path


def text(path):
    try:
        return Path(path).read_text().strip()
    except OSError:
        return None


def said(*cmd, cwd=None):
    """The first line that a program prints, or None."""
    try:
        p = subprocess.run(cmd, capture_output=True, text=True, timeout=60, cwd=cwd)
    except (OSError, subprocess.TimeoutExpired):
        return None
    lines = (p.stdout.strip() or p.stderr.strip()).splitlines()
    return lines[0].strip() if p.returncode == 0 and lines else None


def count(cpus):
    if not cpus:
        return 0
    return sum(int(b or a) - int(a) + 1 for a, _, b in (part.partition("-") for part in cpus.split(",")))


def disk(work):
    """Model, size, and kind of the disk under the work folder."""
    dev = os.stat(work).st_dev
    at = Path(f"/sys/dev/block/{os.major(dev)}:{os.minor(dev)}").resolve()
    if (at / "partition").exists():
        at = at.parent
    model, size, rot = text(at / "device/model"), text(at / "size"), text(at / "queue/rotational")
    if not model:
        return "not readable (a layered or network device)"
    return f"{model}, {int(size or 0) * 512 / 1e9:,.0f} GB, {'rotating' if rot == '1' else 'solid state'}"


def versions(src, adapter):
    """The version pins of one library: its adapter's PIN file, or the pinned crates of its Cargo.toml."""
    folder = Path(src) / "adapters" / adapter
    pin = text(folder / "PIN")
    if pin:
        lines = [x.strip() for x in pin.splitlines() if x.strip() and not x.startswith("#")]
        keyed = [x for x in lines if re.match(r"[A-Z_]*(VERSION|TAG|COMMIT)=", x)]
        return " ".join(keyed or [" ".join(w for w in lines[0].split()[:3] if "://" not in w)])
    crates = re.findall(
        r'^([a-z0-9_-]+) *= *(?:\{[^}]*?version *= *)?"=?([0-9][^"]*)"', text(folder / "Cargo.toml") or "", re.M
    )
    return ", ".join(f"{n} {v}" for n, v in crates) or "none"


def collect(out, src, work, libs):
    cpuinfo = text("/proc/cpuinfo") or ""
    model = re.search(r"model name\s*:\s*(.*)", cpuinfo)
    mem = re.search(r"MemTotal:\s*(\d+)", text("/proc/meminfo") or "")
    p, e = count(text("/sys/devices/cpu_core/cpus")), count(text("/sys/devices/cpu_atom/cpus"))
    os_name = re.search(r'PRETTY_NAME="?([^"\n]*)', text("/etc/os-release") or "")
    power = {
        "governor": text("/sys/devices/system/cpu/cpu0/cpufreq/scaling_governor"),
        "energy preference": text("/sys/devices/system/cpu/cpu0/cpufreq/energy_performance_preference"),
        "platform profile": text("/sys/firmware/acpi/platform_profile"),
        "turbo": {"0": "on", "1": "off"}.get(text("/sys/devices/system/cpu/intel_pstate/no_turbo")),
    }
    facts = {
        "CPU": model[1] if model else platform.machine(),
        "logical CPUs": f"{os.cpu_count()}"
        + (f" ({p} on performance cores, {e} on efficiency cores)" if p and e else ""),
        "memory": f"{int(mem[1]) / 1024**2:.0f} GiB" if mem else None,
        "memory speed": os.environ.get("KIT_MEMORY_SPEED", "not readable without root"),
        "disk": disk(work),
        "operating system": os_name[1] if os_name else None,
        "kernel": platform.release(),
        "power": ", ".join(f"{k} {v}" for k, v in power.items() if v is not None) or "not readable",
        "C compiler": said("cc", "--version"),
        "C++ compiler": said("c++", "--version"),
        "Rust": said(
            "rustc", "--version", cwd=Path(src) / "driver"
        ),  # the toolchain file of the driver names the version
        "Python": platform.python_version(),
        "Java": said("java", "--version"),
    }
    libraries = {name: versions(src, adapter) for name, _, adapter in (x.partition(":") for x in libs)}
    Path(out).write_text(json.dumps({"machine": facts, "libraries": libraries}, indent=2) + "\n")


def render(facts):
    rows = [
        "| Fact | Value |",
        "| --- | --- |",
        *[f"| {k} | {v or 'not found'} |" for k, v in facts["machine"].items()],
    ]
    libs = ["| Library | Version pin |", "| --- | --- |", *[f"| {k} | {v} |" for k, v in facts["libraries"].items()]]
    return "\n".join([*rows, "", *libs])


def main(argv):
    if argv[0] == "collect":
        collect(argv[1], argv[2], argv[3], [x.removeprefix("lib=") for x in argv[4:]])
        return
    into = Path(argv[argv.index("--into") + 1])
    body = render(json.loads(Path(argv[1]).read_text()))
    new, n = re.subn(
        r"(<!-- machine -->\n).*?(<!-- /machine -->)", lambda m: f"{m[1]}{body}\n{m[2]}", into.read_text(), flags=re.S
    )
    if n != 1:
        sys.exit(f"{into}: needs exactly one place for the machine facts")
    into.write_text(new)


if __name__ == "__main__":
    main(sys.argv[1:])
