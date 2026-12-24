"""Every arm beside its comparison arm: uv run --no-project python -I summary.py <kit folder> <"" or "-seed2">.

The effort is fixed and part of the label, so an arm is a short curve of recall against time. Reads the runs of this kit (results/) and of other
hosts (peers/<host>/, a copy of their results folder). One section for each stream, host, and core type. A comparison arm is the 4th column of
arms.tsv, else `base`, always on the same host and core type. A difference is `clear` only when both sides have at least three runs and every run of
one side is above every run of the other at the same effort. A run counts when its RAN says `result`, it was made with the arm's present line of
arms.tsv, at the effort of its label and the size of config.env, and the driver did not stop it early.
"""

import json
import os
import re
import sys
from pathlib import Path
from statistics import median

CLEAR_RUNS = 3


def slowest(r):
    return max(r[k]["sched_max_us"] for k in ("search", "add", "update", "delete") if r[k]["n"]) / 1000


def lat(kind, q):
    return lambda r: r[kind][f"sched_{q}_us"] / 1000 if r[kind]["n"] else None


def idle(q):
    """Back-to-back searches: the median over the checkpoints of each one's figure."""
    return lambda r: median(c[f"idle_{q}_us"] for c in r["checkpoints"]) / 1000


def recall_mean(r):
    return sum(c["recall"] for c in r["checkpoints"]) / len(r["checkpoints"])


def recall_min(r):
    return min(c["recall"] for c in r["checkpoints"])


SPEEDS = [
    ("search p50 (ms)", lat("search", "p50"), 3),
    ("search p99 (ms)", lat("search", "p99"), 3),
    ("back-to-back p50 (ms)", idle("p50"), 3),
    ("back-to-back p99 (ms)", idle("p99"), 3),
]
CURVE = [("recall@10 mean", recall_mean, 4), ("recall@10 lowest", recall_min, 4), *SPEEDS]
ROWS = [
    *CURVE,
    ("CPU s per 1,000 operations", lambda r: r["cpu_s_per_1000_ops"], 3),
    *[(f"{k} {q} (ms)", lat(k, q), 3) for k in ("add", "update", "delete") for q in ("p50", "p99")],
    ("slowest operation (ms)", slowest, 1),
    ("peak memory in the stream, own (MiB)", lambda r: r["mem"]["peak_stream"]["anon_kib"] / 1024, 0),
    ("disk at the end (MB)", lambda r: r["size_end"] / 1e6, 1),
    ("load time (s)", lambda r: r["load_s"], 1),
    ("cores used by other programs, largest minute", lambda r: r["_other"], 2),
]


def values(rs, get):
    return [v for r in rs if (v := get(r)) is not None]


def compare(a, b):
    """The difference of a against b in percent, marked when the runs do not overlap."""
    if not a or not b or not median(b):
        return ""
    text = f"{(median(a) / median(b) - 1) * 100:+.1f}%"
    if len(a) >= CLEAR_RUNS and len(b) >= CLEAR_RUNS and (min(a) > max(b) or max(a) < min(b)):
        text += " **clear**"
    return text


def cell(v, digits):
    if not v:
        return "not measured"
    return f"{median(v):.{digits}f} ({min(v):.{digits}f} to {max(v):.{digits}f})"


def curve(by_effort, get):
    """Points (mean recall, value) of one arm: the medians of the runs at each effort."""
    points = []
    for rs in by_effort.values():
        v = values(rs, get)
        if v:
            points.append((median(values(rs, recall_mean)), median(v)))
    return sorted(points)


def at_recall(points, target):
    """Linear interpolation between the two points around the target, or along the nearest two beyond the ends."""
    i = next((i for i in range(1, len(points)) if points[i][0] >= target), len(points) - 1)
    (x0, y0), (x1, y1) = points[i - 1], points[i]
    if x1 == x0:
        return None
    return y0 + (y1 - y0) * (target - x0) / (x1 - x0)


def equal_recall(mine, ref):
    """The recall to compare two arms at: the middle of the recall that both cover (or of the gap between them), and whether it extrapolates."""
    lo, hi = max(mine[0][0], ref[0][0]), min(mine[-1][0], ref[-1][0])
    return (lo + hi) / 2, lo > hi


def read_arms(kit):
    arms = {}
    for line in (kit / "arms.tsv").read_text().splitlines():
        if line and not line.startswith("#"):
            f = line.split("\t")
            arms[f[0]] = ("\t".join(f[:3]), f[3] if len(f) > 3 else "base")
    return arms


def read_runs(kit, seed2, arms):
    label = re.compile(r"([a-z0-9]+)" + seed2 + r"-(write|aging)-([pe])-f([0-9]+)-r[1-5]")
    groups, notes = {}, []  # (mix, host, core) -> arm -> effort -> result lines
    for d in sorted((kit / "results").glob("*")) + sorted((kit / "peers").glob("*/*")):
        m = label.fullmatch(d.name)
        if not m or m[1] not in arms:
            continue
        name, mix, core, effort = m.groups()
        host = (d / "HOST").read_text().strip() if (d / "HOST").exists() else "unknown host"
        state = (d / "RAN").read_text().strip() if (d / "RAN").exists() else "not finished"
        if state != "result":
            notes.append(f"{host} {d.name}: {state}")
            continue
        if (d / "ARM").read_text() != arms[name][0]:
            notes.append(f"{host} {d.name}: made with another line of arms.tsv, left out")
            continue
        r = json.loads((d / "result.jsonl").read_text())
        if r["setting"] != int(effort):
            notes.append(f"{host} {d.name}: ran at effort {r['setting']}, left out")
        elif r["n"] != int(os.environ["N"]) or r["ops"] != int(os.environ["WRITE_OPS" if mix == "write" else "AGING_OPS"]):
            notes.append(f"{host} {d.name}: another size ({r['n']} vectors, {r['ops']} operations), left out")
        elif r["aborted_at_op"] or r["ops_done"] < r["ops"]:
            notes.append(f"{host} {d.name}: stopped early at {r['ops_done']} of {r['ops']} operations")
        else:
            load = [float(x.split("\t")[1]) for x in (d / "load.tsv").read_text().splitlines()]
            r["_other"] = max(load, default=None)
            groups.setdefault((mix, host, core), {}).setdefault(name, {}).setdefault(int(effort), []).append(r)
    return groups, notes


def curve_table(runs, names):
    print("| arm, effort | runs | met the limits | " + " | ".join(t for t, _, _ in CURVE) + " |\n|---|---|---|" + "---|" * len(CURVE))
    for n in names:
        for effort, rs in sorted(runs[n].items()):
            cells = [cell(values(rs, get), digits) for _, get, digits in CURVE]
            print(f"| {n} f{effort} | {len(rs)} | {sum(bool(r['meets_limits']) for r in rs)} | " + " | ".join(cells) + " |")
    print()


def detail_table(runs, name, other):
    efforts = sorted(runs[name])
    ref = runs.get(other, {})
    print(f"### {name} against {other}, each at the same effort\n")
    print("| | " + " | ".join(f"f{e} ({len(runs[name][e])} runs, {other} {len(ref.get(e, []))})" for e in efforts) + " |")
    print("|---|" + "---|" * len(efforts))
    for title, get, digits in ROWS:
        cells = []
        for e in efforts:
            a, b = values(runs[name][e], get), values(ref.get(e, []), get)
            diff = compare(a, b)
            cells.append(cell(a, digits) + (f" vs {cell(b, digits)}" if b else "") + (f": {diff}" if diff else ""))
        print(f"| {title} | " + " | ".join(cells) + " |")
    print()


def equal_table(runs, name, other):
    print(f"### {name} against {other}, at equal mean recall\n")
    print(f"| | recall | {name} | {other} | difference |\n|---|---|---|---|---|")
    for title, get, digits in [*SPEEDS, ("CPU s per 1,000 operations", ROWS[len(CURVE)][1], 3)]:
        mine, ref = curve(runs[name], get), curve(runs.get(other, {}), get)
        if len(mine) < 2 or len(ref) < 2:
            print(f"| {title} | needs two efforts on both sides | | | |")
            continue
        target, outside = equal_recall(mine, ref)
        a, b = at_recall(mine, target), at_recall(ref, target)
        if a is None or b is None or not b:
            print(f"| {title} | {target:.4f}: the two efforts give the same recall | | | |")
            continue
        note = " (EXTRAPOLATED: the recalls of the two arms do not overlap)" if outside else ""
        print(f"| {title} | {target:.4f}{note} | {a:.{digits}f} | {b:.{digits}f} | {(a / b - 1) * 100:+.1f}% |")
    print()


def main():
    kit, seed2 = Path(sys.argv[1]), sys.argv[2]
    arms = read_arms(kit)
    groups, notes = read_runs(kit, seed2, arms)
    cores = {"p": "performance cores", "e": "efficiency cores"}
    for (mix, host, core), runs in sorted(groups.items()):
        print(f"## {mix} stream, seed {'2' if seed2 else '1'}, {host}, {cores[core]}\n")
        names = [n for n in arms if n in runs]
        curve_table(runs, names)
        for name in names:
            other = arms[name][1]
            if other != name and name != "base":
                equal_table(runs, name, other)
                detail_table(runs, name, other)
    if notes:
        print("Not counted: " + "; ".join(notes) + ".")


main()
