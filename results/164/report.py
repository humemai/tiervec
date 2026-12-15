"""Reads the STAGE lines of a run of the #164 harness and prints the tables: memory per vector, recall, and the reads of the search loop.

usage: report.py OUT_DIR [--check] [--reps N]

OUT_DIR holds one folder per arm, each with measure-r1.log, measure-r2.log, ... (the output of `MemRss measure` or `mem164 measure`, one
process per repeat). Every figure is the median over the repeats of its arm. The repeats of an arm must have been run in one configuration
(same arm, rows, dimension, k, queries, beam, memory limit, JVM arguments, SQLite page size): the tool refuses to mix them.

--check  exit 1 unless every log has a warm stage with an RSS above 0 and a default recall above 0.5
--reps N exit 1 unless every arm has exactly N repeats (3 for a run that is to be posted)
"""

import json
import statistics
import sys
from pathlib import Path

# these must be equal across the repeats of one arm
CONFIG_KEYS = (
    "arm",
    "rows",
    "dim",
    "k",
    "queries",
    "efSearch",
    "compactEfSearch",
    "cgroup_memory_max",
    "cgroup_cpu_max",
    "jvm_args",
    "java",
    "sqlite_page_size",
    "sqlite_cache_size",
    "sqlite_mmap_size",
)


class Refused(Exception):
    pass


def read_logs(out: Path) -> dict[str, list[dict]]:
    """arm folder -> repeats, each {"stages": {name: dict}, "log": path}"""
    arms: dict[str, list[dict]] = {}
    for log in sorted(out.glob("*/measure-r*.log"), key=lambda p: (p.parent.name, int(p.stem.rsplit("-r", 1)[1]))):
        stages: dict[str, dict] = {}
        for line in log.read_text().splitlines():
            if line.startswith("STAGE "):
                d = json.loads(line[6:])
                stages[d["stage"]] = d
        if stages:
            arms.setdefault(log.parent.name, []).append({"stages": stages, "log": str(log)})
    return arms


def refuse_mixed(arms: dict[str, list[dict]]) -> None:
    for arm, reps in arms.items():
        for key in CONFIG_KEYS:
            seen = {json.dumps(r["stages"].get("warm", {}).get(key)) for r in reps}
            if len(seen) > 1:
                raise Refused(f"arm {arm}: the repeats differ in {key}: {sorted(seen)}")


def check_logs(arms: dict[str, list[dict]]) -> list[str]:
    bad = []
    for reps in arms.values():
        for r in reps:
            warm = r["stages"].get("warm")
            recall = r["stages"].get("after-recall", {}).get("recall_default", 0)
            if not warm or warm.get("smaps_rollup_Rss", 0) <= 0 or recall <= 0.5:
                bad.append(r["log"])
    return bad


def med(xs: list[float]) -> float:
    return statistics.median(xs) if xs else float("nan")


def per_row(reps: list[dict], key: str, stage: str = "warm", minus_baseline: bool = False) -> float:
    n = reps[0]["stages"]["warm"]["rows"]
    v = []
    for r in reps:
        x = r["stages"][stage].get(key)
        if x is None or x == "unavailable":
            continue
        x = float(x)
        if minus_baseline:
            x -= float(r["stages"]["baseline"][key])
        v.append(x / n)
    return med(v)


def tables(arms: dict[str, list[dict]]) -> list[str]:
    out = ["# Resting memory per vector (bytes), median over repeats; stage `warm` = after the warm search set", ""]
    out.append(
        "| arm | reps | rows | RSS/row | RSS minus baseline/row | PSS/row | anon RSS/row | file RSS/row | segment-file RSS/row "
        "| heap used after GC/row | bytesHeld/row | cgroup file/row | cgroup peak/row |"
    )
    out.append("|---|---|---|---|---|---|---|---|---|---|---|---|---|")
    for a, rs in arms.items():
        n = rs[0]["stages"]["warm"]["rows"]
        rss, anon = per_row(rs, "smaps_rollup_Rss"), per_row(rs, "smaps_rollup_Anonymous")
        out.append(
            f"| {a} | {len(rs)} | {n} | {rss:.1f} | {per_row(rs, 'smaps_rollup_Rss', minus_baseline=True):.1f} "
            f"| {per_row(rs, 'smaps_rollup_Pss'):.1f} | {anon:.1f} | {rss - anon:.1f} | {per_row(rs, 'segfiles_rss'):.1f} "
            f"| {per_row(rs, 'heap_used'):.1f} | {per_row(rs, 'bytesHeld'):.1f} | {per_row(rs, 'cgroup_stat_file'):.1f} "
            f"| {per_row(rs, 'cgroup_memory_peak'):.1f} |"
        )
    out += ["", "RSS of stage `loaded` (after the open, before any search), per row", ""]
    out += ["| arm | RSS/row | PSS/row | anon RSS/row | file RSS/row |", "|---|---|---|---|---|"]
    for a, rs in arms.items():
        rss, anon = per_row(rs, "smaps_rollup_Rss", "loaded"), per_row(rs, "smaps_rollup_Anonymous", "loaded")
        out.append(
            f"| {a} | {rss:.1f} | {per_row(rs, 'smaps_rollup_Pss', 'loaded'):.1f} | {anon:.1f} | {rss - anon:.1f} |"
        )
    out += [
        "",
        "File RSS is Rss minus Anonymous (mapped files and shared text). Per-row figures divide by the rows of the claim.",
        "",
    ]

    out += [
        "# Reads of the default-beam search loop (hosted arms, SQLite), per query",
        "",
        "`/proc/self/io` and the host-row counter are sampled at the two ends of the loop, with no stage reporting between them. "
        "`read() bytes` is all read traffic of the loop (SQLite's snapshot reads of the index tables and the rescore reads), "
        "not the rescore alone. `host rows` is the rows that the rescore fetched from the host column (counted by SQLite's row trace).",
        "",
        "| arm | read() bytes | read() calls | disk bytes (read_bytes) | host rows | host-row bytes |",
        "|---|---|---|---|---|---|",
    ]
    for a, rs in arms.items():
        rs = [r for r in rs if "loop_io_rchar" in r["stages"].get("default-pass", {})]
        if not rs:
            continue
        nq = rs[0]["stages"]["warm"]["queries"]
        dim = rs[0]["stages"]["warm"]["dim"]

        def f(key: str, rs: list[dict] = rs, nq: int = nq) -> float:
            return med([r["stages"]["default-pass"][key] / nq for r in rs])

        out.append(
            f"| {a} | {f('loop_io_rchar'):.0f} | {f('loop_io_syscr'):.1f} | {f('loop_io_read_bytes'):.0f} "
            f"| {f('loop_host_rows'):.1f} | {f('loop_host_rows') * dim * 4:.0f} |"
        )
    out += ["", "# recall@10 against the published exact answers (median over repeats)", ""]
    keys = [k for k in next(iter(arms.values()))[0]["stages"]["after-recall"] if k.startswith("recall_")]
    out += ["| arm | " + " | ".join(keys) + " |", "|---|" + "---|" * len(keys)]
    for a, rs in arms.items():
        out.append(
            f"| {a} | " + " | ".join(f"{med([r['stages']['after-recall'][k] for r in rs]):.4f}" for k in keys) + " |"
        )
    out += ["", "# where it ran (first log of each arm)", ""]
    out += ["| arm | cgroup | memory.max | cpu.max | JVM args | segments |", "|---|---|---|---|---|---|"]
    for a, rs in arms.items():
        h = rs[0]["stages"]["warm"]
        out.append(
            f"| {a} | `{h['cgroup']}` | {h['cgroup_memory_max']} | {h['cgroup_cpu_max']} | `{h['jvm_args']}` | `{str(h.get('segments', ''))[:80]}` |"
        )
    return out


def main(argv: list[str]) -> int:
    args = [a for a in argv if not a.startswith("--")]
    reps_want = None
    if "--reps" in argv:
        i = argv.index("--reps")
        reps_want = int(argv[i + 1])
        args.remove(argv[i + 1])
    if len(args) != 1:
        print(__doc__, file=sys.stderr)
        return 2
    arms = read_logs(Path(args[0]))
    try:
        if not arms:
            raise Refused("no measure log with a STAGE line under " + args[0])
        refuse_mixed(arms)
        if reps_want is not None:
            for a, rs in arms.items():
                if len(rs) != reps_want:
                    raise Refused(f"arm {a} has {len(rs)} repeats, not {reps_want}")
        if "--check" in argv:
            bad = check_logs(arms)
            if bad:
                raise Refused("no warm RSS or a recall at or below 0.5 in: " + ", ".join(bad))
    except Refused as e:
        print(f"report.py: refused: {e}", file=sys.stderr)
        return 1
    print("\n".join(tables(arms)))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
