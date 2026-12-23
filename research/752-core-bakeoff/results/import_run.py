#!/usr/bin/env python3
"""Turn one run folder of a kit (<kit>/results/<run>, with env.txt, result.jsonl) into results/<kit>/<run>.json, then write RESULTS.md.

    uv run --no-project python research/752-core-bakeoff/results/import_run.py <path to a copy of the kit>/results/<run>

The kit folder two levels up must hold config.env and settings.tsv. A run without a result line needs --reason and --version.
"""

import argparse
import json
import re
import sys
from pathlib import Path

import make_tables

HERE = Path(__file__).resolve().parent


def neutral(value):
    """Absolute paths become <path>/<last part>."""
    if isinstance(value, str):
        return re.sub(
            r"/(?:bulk|home|root|Users|mnt|tmp|var)/[^\s\"',;]*?([^/\s\"',;]*)(?=[\s\"',;]|$)", r"<path>/\1", value
        )
    if isinstance(value, dict):
        return {k: neutral(v) for k, v in value.items()}
    if isinstance(value, list):
        return [neutral(v) for v in value]
    return value


def run_parts(folder, kit):
    """(setting, test, name of the run, settings file) of a run folder: `<setting>-<test>`, or `<library>-r<round>` of the final round,
    which is a run of the write mix whose setting the kit's `pick` label wrote."""
    final = re.fullmatch(r"(\w+)-r(\d+)", folder)
    if final:
        return final.group(1), "write", f"{folder}-write", kit / "results" / "pick" / "picked.tsv"
    name, test = folder.rsplit("-", 1)
    return name, test, folder, kit / "settings.tsv"


def build(folder, reason=None, version=None, cores=None, note=None, replaced_by=None):
    folder = Path(folder).resolve()
    kit = folder.parents[1]
    env = (folder / "env.txt").read_text().splitlines()
    label = next(line for line in env if line.startswith("label "))
    cpus = label.split(" cpus ")[1].strip()
    quota = re.search(r" quota (\d+)(?:\.0)? ", label)
    if quota and cores is None:
        cores = int(quota.group(1))
    allowed = []
    for part in cpus.split(","):
        a, _, b = part.partition("-")
        allowed += range(int(a), int(b or a) + 1)
    if cores is None:
        if len(allowed) > 4:
            raise SystemExit(f"{len(allowed)} CPUs allowed ({cpus}): give the CPU quota with --cores")
        cores = len(allowed)
    name, test, run_name, table = run_parts(folder.name, kit)
    settings = dict((s[0], s) for s in (line.split("\t") for line in table.read_text().splitlines()) if len(s) == 3)
    config = (kit / "config.env").read_text()
    sha = re.search(r"^TIERVEC_SHA=(\w+)", config, re.M).group(1)
    n = re.search(r"^N=(\d+)", config, re.M)
    path = folder / "result.jsonl"
    lines = path.read_text().strip().splitlines() if path.exists() else []
    result = json.loads(lines[-1]) if lines else None
    if result:
        adapter = result["adapter"]["name"].lower()
        adapter = next(a for a in make_tables.NAMES if adapter.startswith(a))
        params = result["params"]
        lib = {"version": result["adapter"]["version"], "commit": result["adapter"]["commit"]}
        threads = result["threads"]
    else:
        if not reason or not (version or settings[name][1] == "tiervec"):
            raise SystemExit("a run without a result line needs --reason and --version")
        adapter = settings[name][1]
        params = json.loads(settings[name][2])
        lib = {"version": version or "0.0.0", "commit": sha if adapter == "tiervec" else None}
        threads = 3
    run = {
        "kit": kit.name,
        "run": run_name,
        "test": test,
        **({"n": int(n.group(1))} if n else {}),
        "started": env[0],
        "adapter": adapter,
        "library": lib,
        "kit_tiervec_sha": sha,
        "params": neutral(params),
        "cores": cores,
        "cpus": cpus,
        "build_threads": threads,
        "stop_reason": reason,
        "replaced_by": replaced_by,
        "note": note,
        "result": neutral(result),
    }
    run["status"] = make_tables.status(run)[1]
    return run


def build_side(folder, cores=None):
    """The result line of a `beside` or `filtered` run as it is (paths made neutral), with the run's CPU quota and the
    host's 1-minute load average at its start from env.txt; None for any other run. The folder's suffix tells which it is."""
    folder = Path(folder).resolve()
    if not folder.name.endswith(("-beside", "-random", "-topic")):
        return None
    path = folder / "result.jsonl"
    lines = path.read_text().strip().splitlines() if path.exists() else []
    result = json.loads(lines[-1]) if lines else {}
    if result.get("kind") not in ("beside", "filtered"):
        raise SystemExit(f"{folder.name}: no beside or filtered result line, so there is nothing to import")
    env = (folder / "env.txt").read_text().splitlines()
    at = max(i for i, line in enumerate(env) if line.startswith("label "))
    quota = re.search(r" quota (\d+)(?:\.0)? ", env[at])
    if cores is None:
        if not quota:
            raise SystemExit(f"{folder.name}: the label line of env.txt has no CPU quota: give it with --cores")
        cores = int(quota.group(1))
    load = next(m for line in env[at:] if (m := re.fullmatch(r"(\d+\.\d+) \d+\.\d+ \d+\.\d+ \d+/\d+ \d+", line)))
    return neutral(result) | {"cores": cores, "env_loadavg": float(load.group(1))}


def check_new(line, out):
    """A section shows one run of each library (and layout): refuse a second one before it is written."""
    key = lambda r: (r["kind"], r["arm"], r.get("layout"))  # noqa: E731
    for other in out.parent.parent.glob("*/*.jsonl"):
        if other != out and key(json.loads(other.read_text())) == key(line):
            raise SystemExit(f"{other.parent.name}/{other.name} already holds this library and layout; a repeat is not supported")


def dump(run):
    """One line per key, and one per key of the result line."""
    compact = lambda v: json.dumps(v, separators=(",", ":"))  # noqa: E731
    lines = []
    for k, v in run.items():
        if k == "result" and v is not None:
            inner = ",\n".join(f"  {compact(a)}:{compact(b)}" for a, b in v.items())
            lines.append(f' "result":{{\n{inner}\n }}')
        else:
            lines.append(f" {compact(k)}:{compact(v)}")
    return "{\n" + ",\n".join(lines) + "\n}\n"


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("folder", help="<kit>/results/<run>")
    ap.add_argument("--reason", help="why the run was stopped (it then counts as stopped)")
    ap.add_argument("--version", help="library version, for a run without a result line")
    ap.add_argument("--cores", type=int, help="the CPU quota, when more than 4 CPUs are allowed")
    ap.add_argument("--note", help="one sentence that the table shows with the status")
    ap.add_argument("--replaced-by", help="<kit>/<run> of the repeat that replaces this run")
    a = ap.parse_args()
    line = build_side(a.folder, a.cores)
    if line:
        if a.reason or a.note or a.replaced_by:
            raise SystemExit("a beside or filtered run takes no --reason, --note, or --replaced-by")
        folder = Path(a.folder).resolve()
        out = HERE / folder.parents[1].name / f"{folder.name}.jsonl"
        check_new(line, out)
        out.parent.mkdir(exist_ok=True)
        out.write_text(json.dumps(line, separators=(",", ":")) + "\n")
        print(f"wrote {out}")
        return make_tables.main([])
    run = build(a.folder, a.reason, a.version, a.cores, a.note, a.replaced_by)
    out = HERE / run["kit"] / f"{run['run']}.json"
    out.parent.mkdir(exist_ok=True)
    out.write_text(dump(run))
    print(f"wrote {out}: {run['status']}")
    return make_tables.main([])


if __name__ == "__main__":
    sys.exit(main())
