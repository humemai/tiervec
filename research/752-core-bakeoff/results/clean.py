"""The clean round (kit fair-752-clean-*, humemai/tiervec#752): import of its run folders and its tables. Standard library only.

Its result lines are of the driver's version 2, whose figures mean other things than those of the earlier rounds, so it has its own files
(results/<kit>/<host>/<run>.json), its own tables, and nothing of it is mixed with the earlier runs. Used by import_run.py and make_tables.py.

Files of a kit beside the runs, all copied from the kit or written by import_run.py: picked.tsv and chosen.tsv (the settings), names.tsv
(every candidate, so that one without a run still has a row), dropped.tsv (name, size, the round after which it was dropped, reason).
"""

import json
import re
import sys
from pathlib import Path
from statistics import mean, median

KIT_PREFIX = "fair-752-clean-"
RESULT_VERSION = 2
SIZES = {"100k": 100_000, "1m": 1_000_000, "10m": 10_000_000}
RUN = re.compile(r"(?P<name>[a-z0-9]+)-(?P<size>\d+[km])-(?P<test>write|aging)-(?P<core>[pe])-r(?P<round>[1-5])")
LINE = re.compile(
    r"(?P<name>\S+) (?:(?P<commit>[0-9a-f]{40}) )?(?P<params>\{.*\}) driver (?P<driver>[0-9a-f]+)(?P<rest>.*)"
)
CORES = {"p": "performance cores", "e": "efficiency cores"}
HOSTS = {"ex63": "EX63", "mini": "mini"}
CLASSES = ("search", "add", "update", "delete")
LIBRARIES = ("tiervec", "faiss", "diskann3", "qdrant", "rabitq", "vsag")


class Skip(Exception):
    """A run folder that is not imported, with the reason."""


def adapter_of_name(name):
    """The library of a candidate: a tiervec version carries a commit and needs no name; the others start with the library."""
    return next((a for a in LIBRARIES if name.startswith(a)), "tiervec")


def host_of(raw):
    for key in HOSTS:
        if key in raw.lower():
            return key
    raise Skip(f"unknown host {raw!r}: give --host ex63 or --host mini")


def pins(kit):
    config = (kit / "config.env").read_text()
    found = {k: re.search(rf"^{k}=([0-9a-f]{{40}})$", config, re.M) for k in ("DRIVER_SHA", "ADAPTERS_SHA")}
    if not all(found.values()):
        raise SystemExit(f"{kit.name}/config.env has no 40-digit DRIVER_SHA and ADAPTERS_SHA")
    return found["DRIVER_SHA"][1], found["ADAPTERS_SHA"][1]


def environment(env):
    """What env.txt says of the claim and of what ran beside the run, without paths."""

    def delta(key):
        v = [int(x) for x in re.findall(rf"{key} (\d+)", env)]
        return v[-1] - v[-2] if len(v) >= 2 else None

    resources = re.findall(r"^resources: (.*)$", env, re.M)
    others = re.findall(r"other cores during the run: mean ([0-9.]+)", env)
    usec = delta("throttled_usec")
    return {
        "resources": resources[-1].split(", WORK ")[0] if resources else None,
        "throttled_times": delta("nr_throttled"),
        "throttled_s": None if usec is None else usec / 1e6,
        "other_cores": float(others[-1]) if others else None,
    }


def build(folder, kit, neutral, host=None):
    """The record of one run folder of the kit: a main run, or a run of the settings step."""
    folder = Path(folder)
    main = RUN.fullmatch(folder.name)
    setting = None if main else re.fullmatch(r"(?P<name>[a-z0-9]+-[a-z0-9]+)-write", folder.name)
    if not (main or setting):
        raise Skip("not a run folder")
    if main and main["size"] not in SIZES:
        raise Skip(f"size {main['size']} is none of {', '.join(SIZES)}")
    if not (folder / "RAN").exists():
        raise Skip("not counted (still running, or stopped from outside): run it again")
    env = (folder / "env.txt").read_text()
    line = (folder / "LINE").read_text().strip()
    said = LINE.fullmatch(line)
    if not said or said["name"] != (main or setting)["name"]:
        raise Skip(f"LINE does not name this run: {line!r}")
    driver, adapters = pins(kit)
    used = re.search(r" adapters ([0-9a-f]+)", said["rest"])
    if said["driver"] != driver or (used and used[1] != adapters):
        raise Skip("made with other pins than config.env")
    if re.search(r"^KIT overrides: *\S", env, re.M):
        raise Skip("made with KIT_ overrides: not to be compared")
    state = (folder / "RAN").read_text().strip()
    result = None
    if state == "result":
        lines = (folder / "result.jsonl").read_text().strip().splitlines()
        if len(lines) != 1:
            raise Skip(f"{len(lines)} result lines, not one")
        result = json.loads(lines[0])
        if result.get("result_version") != RESULT_VERSION:
            raise Skip(f"result_version {result.get('result_version')}, this kit takes {RESULT_VERSION} only")
    raw_host = (folder / "HOST").read_text().strip() if (folder / "HOST").exists() else ""
    # --host only stands in for a HOST file that names none: it never moves the runs of another host
    known = next((key for key in HOSTS if key in raw_host.lower()), None)
    name = said["name"]
    adapter = "tiervec" if said["commit"] else adapter_of_name(name)
    record = {
        "kit": kit.name,
        "run": folder.name,
        "name": name,
        "test": main["test"] if main else "settings",
        "size": main["size"] if main else None,
        "core": main["core"] if main else "p",
        "round": int(main["round"]) if main else 1,
        "host": known or host or host_of(raw_host),
        "adapter": adapter,
        "version": result["adapter"]["version"] if result else None,
        "commit": said["commit"] or (result["adapter"]["commit"] if result else None),
        "params": neutral(json.loads(said["params"])),
        "driver_sha": driver,
        "adapters_sha": adapters,
        "state": state,
        "env": environment(env),
        "result": neutral(result),
    }
    if main and result and result["n"] != SIZES.get(main["size"]):
        raise Skip(f"n {result['n']} is not the size {main['size']} of the folder")
    if setting:  # the rows of its line: a failed run has no result line to say it
        rows = re.search(r" n (\d+) ", said["rest"])
        record["size"] = next((s for s, n in SIZES.items() if rows and int(rows[1]) == n), None)
        if record["size"] is None:
            raise Skip(f"LINE of a settings run gives no known size: {line!r}")
    return record


def run_folders(kit):
    """Every folder of a kit copy that may hold a run: its own results and those of another host under peers/."""
    every = sorted((kit / "results").glob("*")) + sorted((kit / "peers").glob("*/*"))
    return [
        f for f in every if f.is_dir() and (RUN.fullmatch(f.name) or re.fullmatch(r"[a-z0-9]+-[a-z0-9]+-write", f.name))
    ]


def tsv(path, columns):
    if not path.exists():
        return []
    rows = [x.split("\t") for x in path.read_text().splitlines() if x]
    return [r for r in rows if len(r) == columns]


def load(results):
    """Every clean-round kit under results/: {kit: {"runs": [...], "picked": .., "chosen": .., "names": .., "dropped": ..}}."""
    out = {}
    for folder in sorted(results.glob(f"{KIT_PREFIX}*")):
        out[folder.name] = {
            "runs": [json.loads(f.read_text()) for f in sorted(folder.glob("*/*.json"))],
            "picked": {r[0] for r in tsv(folder / "picked.tsv", 3)},
            "chosen": dict(tsv(folder / "chosen.tsv", 2)),
            "names": sorted({(r[0], r[1]) for r in tsv(folder / "names.tsv", 3)}),
            "dropped": {(r[0], r[1]): (r[2], r[3]) for r in tsv(folder / "dropped.tsv", 4)},
        }
    return out


# --- the figures of one result line ---


def recalls(r):
    return [c["recall"] for c in r["checkpoints"]]


def idle(q):
    """Back-to-back searches: the median over the checkpoints of each one's figure."""
    return lambda r: median(c[f"idle_{q}_us"] for c in r["checkpoints"]) / 1000


def paced(kind, q):
    """Latency from the scheduled start of each operation of the stream."""
    return lambda r: r[kind][f"sched_{q}_us"] / 1000 if r[kind]["n"] else None


def slowest(r):
    return max(r[k]["sched_max_us"] for k in CLASSES if r[k]["n"]) / 1000


def library_peak(key):
    """MiB of the library's own peak: the largest of the load, the save and effort sweep, and the stream."""
    return lambda r: max(r["mem"][f"library_peak_{p}"][key] for p in ("load", "save_and_tune", "stream")) / 1024


def aged(r):
    return ((r.get("aging") or {}).get("fresh_control") or {}).get("aged_minus_fresh")


# what each adapter counts as a cleanup, for a driver line without full_cleanups; DiskANN3 has no such step
CLEANUPS = {
    "faiss": "rebuilds",
    "rabitq": "rebuilds",
    "qdrant": "optimizes",
    "tiervec": "big_merges",
    "vsag": "force_removes",
}


def cleanups(runs):
    """The cleanups of the stream as text: the driver's figure, else the adapter's own counter with its name."""
    said, kinds = [], set()
    for r in counted(runs):
        n = r["maintain"]["full_cleanups"]
        if n is None:
            end, load = r.get("adapter_stats_end") or {}, r.get("adapter_stats_load") or {}
            key = next(
                (k for a, k in CLEANUPS.items() if r["adapter"]["name"].lower().startswith(a) and k in end), None
            )
            if key is None:
                continue
            n = end[key] - load.get(key, 0)
            kinds.add(" " + key.replace("_", " "))
        said.append(n)
    if not said:
        return "not reported" if counted(runs) else "-"
    low, high = min(said), max(said)
    text = f"{median(said):.0f}" + (f" ({low} to {high})" if low != high else "")
    return text + "".join(sorted(kinds))


def stopped_early(r):
    return bool(r["aborted_at_op"]) or r["ops_done"] < r["ops"]


# (column, figure, digits, rule): rule "ms" and "figure" are watched by the repeat rule, "worst" shows median and worst
RECALL = [
    ("Recall@10 mean", lambda r: mean(recalls(r)), 4, ""),
    ("Recall@10 min", lambda r: min(recalls(r)), 4, ""),
    ("Effort", lambda r: r["setting"], 0, ""),
    ("Search p50 ms, back to back", idle("p50"), 3, "ms"),
    ("Search p99 ms, back to back", idle("p99"), 3, "ms"),
]
PACED = [
    ("Search p50 ms, paced", paced("search", "p50"), 3, ""),
    ("Search p99 ms, paced", paced("search", "p99"), 3, ""),
    ("Add p50 ms", paced("add", "p50"), 3, "ms"),
    ("Add p99 ms", paced("add", "p99"), 3, ""),
    ("Update p50 ms", paced("update", "p50"), 3, "ms"),
    ("Update p99 ms", paced("update", "p99"), 3, ""),
    ("Delete p50 ms", paced("delete", "p50"), 3, ""),
    ("Delete p99 ms", paced("delete", "p99"), 3, ""),
    ("Slowest call ms", slowest, 1, "worst"),
]
COST = [
    ("Build s", lambda r: r["load_s"], 1, "figure"),
    ("CPU s per 1,000 ops", lambda r: r["cpu_s_per_1000_ops"], 3, "figure"),
    ("Peak own memory MiB", library_peak("anon_kib"), 0, "figure"),
    ("Own mapped files MiB", library_peak("file_kib"), 0, ""),
    ("Vectors the caller must keep MiB", lambda r: r["vectors_caller_must_keep_bytes_end"] / 2**20, 0, ""),
    ("Disk MB", lambda r: r["size_end"] / 1e6 if r["size_end"] else None, 1, ""),
]
AFTER = [
    ("New rows missed at once", lambda r: r["probe_not_found"], 0, ""),
    ("of asked", lambda r: r["probe_checked"], 0, ""),
    ("New rows missed later", lambda r: r["late_probe_not_found"], 0, ""),
    ("of asked again", lambda r: r["late_probe_checked"], 0, ""),
    ("Cleanups", None, 0, "cleanups"),
    ("Final drain s", lambda r: r["maintain"]["drain"]["wall_s"], 1, ""),
    ("Final drain CPU s", lambda r: r["maintain"]["drain"]["cpu_s"], 1, ""),
]
AGED = [("Aged minus fresh recall@10", aged, 4, "")]
WATCHED = [c for c in RECALL + PACED + COST if c[3] in ("ms", "figure")]
SPREAD, SMALL_MS, SMALL_DIFF_MS = 0.05, 0.1, 0.01  # the kit's repeat rule


def spread(values, rule):
    """max/min - 1 when the repeat rule fires on these values, else None."""
    lo, hi = min(values), max(values)
    if rule == "ms" and median(values) < SMALL_MS and hi - lo < SMALL_DIFF_MS:
        return None
    if lo <= 0:
        return None if hi <= 0 else float("inf")
    return hi / lo - 1 if hi / lo - 1 > SPREAD else None


def counted(runs):
    """The result lines that enter the medians: a run that failed or stopped early does not."""
    return [r["result"] for r in runs if r["result"] and not stopped_early(r["result"])]


def cell(runs, figure, digits, rule):
    if not runs:
        return "-"
    if rule == "cleanups":
        return cleanups(runs)
    values = [x for r in counted(runs) if (x := figure(r)) is not None]
    if not values:
        return "-" if not counted(runs) else "not reported"
    text = f"{median(values):.{digits}f}"
    if rule == "worst":
        return f"{text} (worst {max(values):.{digits}f})"
    if len(values) > 1:
        text += f" ({min(values):.{digits}f} to {max(values):.{digits}f})"
    if rule in ("ms", "figure") and len(runs) >= 5 and spread(values, rule):
        text += " **varies**"
    return text


def status(name, size, runs, kit):
    """Every reason a reader has to see beside a candidate's figures. A candidate is never left out."""
    said = []
    if (name, size) in kit["dropped"]:
        after, reason = kit["dropped"][name, size]
        said.append(f"**dropped after round {after}**: {reason}")
    pair = name.removesuffix("b200")
    if size == "1m" and pair in kit["chosen"] and kit["chosen"][pair] != name:
        said.append(f"not chosen for this size (`{kit['chosen'][pair]}` was)")
    if not runs:
        return "; ".join([*said, "no counted run"])
    failed = [r["state"] for r in runs if r["state"] != "result"]
    if failed:
        said.append(f"**failed** in {len(failed)} of {len(runs)}: {', '.join(sorted(set(failed)))}")
    results = [r["result"] for r in runs if r["result"]]
    if back := sum(r["violations_deleted_returned"] for r in results):
        said.append(f"**returned {back:,} deleted rows**")
    if early := sum(stopped_early(r) for r in results):
        said.append(f"**stopped early** in {early} of {len(runs)} (not in the medians)")
    said.append(
        f"met the limits in {sum(bool(r['meets_limits']) for r in results if not stopped_early(r))} of {len(runs)}"
    )
    if missed := sum(r["target_met"] is False for r in results):
        said.append(f"missed the recall target of the effort choice in {missed}")
    if any(not r["maintain"]["drain"]["complete"] for r in results):
        said.append("maintenance still owed when the program stopped waiting: CPU is too low")
    if 3 <= len(runs) < 5:
        first = counted(sorted(runs, key=lambda r: r["round"])[:3])
        wide = [
            t
            for t, f, _, rule in WATCHED
            if len(v := [x for r in first if (x := f(r)) is not None]) > 1 and spread(v, rule)
        ]
        if wide:
            said.append(f"needs rounds 4 and 5 ({', '.join(wide)})")
    return "; ".join(said)


def table(cols, rows):
    head = ["| " + " | ".join(cols) + " |", "|" + "---|" * len(cols)]
    return head + ["| " + " | ".join(r) + " |" for r in rows] + [""]


def equal_resources(runs):
    kinds = sorted({r["env"]["resources"] or "not recorded" for r in runs})
    if len(kinds) == 1 and kinds != ["not recorded"]:
        return f"Equal resources: yes, all {len(runs)} runs had {kinds[0]}.\n"
    return "Equal resources: **no**: " + " / ".join(kinds) + ".\n"


def section(kit_name, kit, size, test, host, core, library, stored_form):
    """The tables of one size, test, host, and core type."""
    here = [r for r in kit["runs"] if (r["size"], r["test"], r["host"], r["core"]) == (size, test, host, core)]
    every = [r for r in kit["runs"] if r["size"] == size and r["test"] != "settings"]
    names = {r["name"] for r in every}
    names |= {n for n, s in [*kit["names"], *kit["dropped"]] if s == size}
    names = sorted(
        names,
        key=lambda n: (LIBRARIES.index(next((r["adapter"] for r in every if r["name"] == n), adapter_of_name(n))), n),
    )
    of = {n: sorted((r for r in here if r["name"] == n), key=lambda r: r["round"]) for n in names}

    def who(n):
        return f"`{n}`"

    out = [
        f"\n### {size}, {'write mix' if test == 'write' else 'aging'}, {HOSTS[host]}, {CORES[core]}\n",
        equal_resources(here),
    ]
    rows = []
    for n in names:
        known = of[n] or [r for r in every if r["name"] == n]
        lib, form, params = "-", "-", "-"
        if known:
            r = next((r for r in known if r["result"]), known[0])
            lib = library(
                {"adapter": r["adapter"], "library": {"version": r["version"] or "-", "commit": r["commit"] or "-"}}
            )
            form = stored_form(r["adapter"], r["params"], clean=True)
            params = "`" + json.dumps(r["params"], separators=(",", ":")) + "`"
        links = [f"[r{r['round']}](results/{kit_name}/{r['host']}/{r['run']}.json)" for r in of[n]]
        rows.append(
            [
                who(n),
                lib,
                form,
                params,
                f"{len(of[n])}" + (": " + " ".join(links) if links else ""),
                status(n, size, of[n], kit),
            ]
        )
    out += table(["Candidate", "Library", "Stored form", "Params", "Runs", "Status"], rows)
    groups = [
        ("Recall and back-to-back search (searches at the checkpoints, nothing else going on)", RECALL),
        ("Inside the paced stream. **These times depend on what ran beside the run**", PACED),
        ("Build, CPU, memory, and disk", COST),
        ("After the writes", AFTER + (AGED if test == "aging" else [])),
    ]
    for title, columns in groups:
        cols = ["Candidate"] + [c[0] for c in columns]
        rows = [[who(n)] + [cell(of[n], f, d, rule) for _, f, d, rule in columns] for n in names]
        if columns is PACED:
            cols.append("Other programs, mean cores")
            for row, n in zip(rows, names, strict=True):
                others = [r["env"]["other_cores"] for r in of[n] if r["env"]["other_cores"] is not None]
                row.append(f"{median(others):.2f}" if others else "-")
        out += [f"{title}:\n", *table(cols, rows)]
    return out


def settings_section(kit, size, host, stored_form):
    here = sorted(
        (r for r in kit["runs"] if (r["test"], r["size"], r["host"]) == ("settings", size, host)),
        key=lambda r: r["name"],
    )
    rows = []
    for r in here:
        x = r["result"]
        figures = ["-"] * 6
        if x:
            figures = [
                f"{min(recalls(x)):.4f}",
                f"{idle('p50')(x):.3f}",
                f"{x['cpu_s_per_1000_ops']:.3f}",
                f"{x['load_s']:.1f}",
            ]
            figures += [
                f"{library_peak('anon_kib')(x):.0f}",
                "yes" if x["meets_limits"] and not stopped_early(x) else "no",
            ]
        state = "picked" if r["name"] in kit["picked"] else ("" if x else f"**failed**: {r['state']}")
        rows.append([f"`{r['name']}`", stored_form(r["adapter"], r["params"], clean=True), *figures, state])
    cols = ["Setting", "Stored form", "Recall@10 min", "Search p50 ms, back to back", "CPU s per 1,000 ops", "Build s"]
    cols += ["Peak own memory MiB", "Meets the limits", ""]
    head = f"\n### Settings runs at {size} on {HOSTS[host]}\n"
    note = "One run of each setting on other rows than the main runs. **Only for choosing the settings; they do not compare the libraries.**\n"
    return [head, note, *table(cols, rows)]


INTRO = """
## Clean round

Figures of the clean round ([`{kit}`](results/{kit})). Every table holds one size, one test, one host, and one core type; tables are not comparable with each other. A cell is the median of the counted runs, with the lowest and highest in brackets. **varies** means that the runs still differ by more than 5% after five. A candidate that failed or was dropped keeps its row.

- **Recall** is over 1,000 queries at each checkpoint, on rows and queries that no earlier run used.
- **CPU s per 1,000 ops** is the library's own, with the maintenance it still owed after the last operation. The test program's checking searches are not in it.
- **Peak own memory** is anonymous memory above the test program's share, the largest of the build, the choice of effort, and the stream. **Own mapped files** and **vectors the caller must keep** come on top of it.
- **Cleanups** are rebuilds (FAISS, RaBitQ-Library), optimizes (Qdrant), big merges (tiervec), or force removes (vsag), as each adapter counts them. DiskANN3 has no such step.
- **Slowest call** and the add, update, and delete times count from the moment an operation was due.
- tiervec also holds a 1-bit code of every row for its graph walk by default, and only its newest rows are searched as 32-bit floats.
"""


def render(results, library, stored_form):
    out = []
    for name, kit in load(results).items():
        if not kit["runs"]:
            continue
        out.append(INTRO.format(kit=name))
        keys = {(r["size"], r["test"], r["host"], r["core"]) for r in kit["runs"] if r["test"] != "settings"}
        order = lambda k: (SIZES[k[0]], k[1] != "write", k[2], k[3] != "p")  # noqa: E731
        for size, test, host, core in sorted(keys, key=order):
            out += section(name, kit, size, test, host, core, library, stored_form)
        for size, host in sorted({(r["size"], r["host"]) for r in kit["runs"] if r["test"] == "settings"}):
            out += settings_section(kit, size, host, stored_form)
    return out


def main_drop(results, kit, name, size, after, reason):
    known = load(results)[kit]
    names = {(r["name"], r["size"]) for r in known["runs"] if r["test"] != "settings"} | set(known["names"])
    if (name, size) not in names:
        raise SystemExit(f"no candidate {name} at {size} in {kit}: neither a run nor names.tsv has it")
    path = results / kit / "dropped.tsv"
    rows = [r for r in tsv(path, 4) if (r[0], r[1]) != (name, size)]
    rows.append([name, size, str(after), " ".join(reason.split()).replace("|", "/")])
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text("".join("\t".join(r) + "\n" for r in rows))
    print(f"wrote {path}", file=sys.stderr)
