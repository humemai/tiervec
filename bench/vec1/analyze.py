"""Tables of the tiervec against vec1 head-to-head (humemai/tiervec#502), generated from the result files of cell.sh.
usage: uv run python -I analyze.py RESULTS_DIR [--label LABEL]
RESULTS_DIR holds the *.jsonl of the cells (cell.sh writes one file per cell, <ds>-<size>-<arm>-r<rep>.jsonl; one JSON object per line, kinds load, build, size, restart, query, peak). Every number printed is computed
here from those lines: nothing is typed. Matched recall: for each arm and run, the query setting with the smallest median latency among those whose
recall at 10 reaches the target (0.95, 0.99); the table gives the median over runs, the spread (max-min over median) of that latency, and says
`not reached` when a run's sweep never reaches the target. A spread over 5% in the first three runs asks for runs 4 and 5 (issue #502)."""

import glob
import json
import statistics
import sys
from collections import defaultdict

TARGETS = (0.95, 0.99)


def load(folder, label):
    rows = []
    for p in sorted(glob.glob(f"{folder}/**/*.jsonl", recursive=True)):
        with open(p) as f:
            for line in f:
                line = line.strip()
                if line:
                    d = json.loads(line)
                    if label is None or d.get("label") == label:
                        rows.append(d)
    return rows


def med(xs):
    return statistics.median(xs) if xs else None


def gib(kib):
    return None if kib is None else kib / 1024 / 1024


def gb(b):
    return None if b is None else b / 2**30


def fmt(x, digits=1):
    return "n/a" if x is None else f"{x:,.{digits}f}"


CONFIG = ("dim", "metric", "threads", "nq", "cache_kib", "sqlite")


def check(rows):
    """Refuse input that would mix runs: two records for one (label, n, arm, rep, kind, setting), or one (label, n) with different configurations."""
    seen, config = {}, {}
    for d in rows:
        key = (d["label"], d["n"], d["arm"], d["rep"], d["kind"], d.get("param"), d.get("value"))
        if key in seen:
            sys.exit(
                f"error: duplicate record {key}: a cell was run twice into one result folder; remove the failed attempt"
            )
        seen[key] = d
        cfg = tuple(d[k] for k in CONFIG)
        first = config.setdefault((d["label"], d["n"]), (cfg, d["arm"], d["rep"]))
        if first[0] != cfg:
            sys.exit(
                f"error: {d['label']} n={d['n']} mixes configurations ({dict(zip(CONFIG, first[0]))} from {first[1]} rep {first[2]} "
                f"against {dict(zip(CONFIG, cfg))} from {d['arm']} rep {d['rep']}): aggregate each configuration in its own folder"
            )


def main(argv):
    if len(argv) < 2:
        print(__doc__)
        return 2
    label = argv[argv.index("--label") + 1] if "--label" in argv else None
    rows = load(argv[1], label)
    check(rows)
    cells = defaultdict(lambda: defaultdict(list))  # (label, n, arm) -> kind -> rows
    for d in rows:
        cells[(d["label"], d["n"], d["arm"])][d["kind"]].append(d)
    out = []
    for lab, n in sorted({(k[0], k[1]) for k in cells}):
        arms = sorted(k[2] for k in cells if k[:2] == (lab, n))
        first = cells[(lab, n, arms[0])]["load"][0]
        out.append(f"### {lab}, {n:,} rows, {first['dim']} dimensions, {first['metric']}, SQLite {first['sqlite']}\n")
        out.append(
            f"Settings: {first['threads']} build threads, {first['nq']} queries, one query thread, SQLite page cache {first['cache_kib'] // 1024} MiB, WAL, warm file cache.\n"
        )
        out.append(
            "| arm | runs | load s | build s | train s | rebuild s | db size GiB | peak RSS build GiB | resting RSS GiB | peak RSS query GiB | restart to first query s |"
        )
        out.append("|---|---|---|---|---|---|---|---|---|---|---|")
        for arm in arms:
            c = cells[(lab, n, arm)]

            def g(kind, key, c=c):
                return med([r[key] for r in c[kind]])

            out.append(
                f"| {arm} | {len(c['build'])} | {fmt(g('load', 'load_s'))} | {fmt(g('build', 'build_s'))} | {fmt(g('build', 'train_s'))} | {fmt(g('build', 'rebuild_s'))} "
                f"| {fmt(gb(g('size', 'db_bytes')), 2)} | {fmt(gib(g('build', 'hwm_load_build_kib')), 2)} | {fmt(gib(g('restart', 'rss_resting_kib')), 2)} "
                f"| {fmt(gib(g('peak', 'hwm_query_kib')), 2)} | {fmt(g('restart', 'restart_to_first_query_s'), 3)} |"
            )
        sz = cells[(lab, n, arms[0])]["size"][0]["raw_vectors_bytes"]
        out.append(f"\nRaw float32 vectors: {sz / 2**30:.2f} GiB.\n")
        out.append(
            "Latency (microseconds) at matched recall at 10, median over runs; spread = (max - min) / median of the p50 over runs.\n"
        )
        out.append("| arm | target | setting | recall | p50 us | p99 us | spread of p50 | runs reaching |")
        out.append("|---|---|---|---|---|---|---|---|")
        for arm in arms:
            runs = defaultdict(list)
            for q in cells[(lab, n, arm)]["query"]:
                runs[q["rep"]].append(q)
            for t in TARGETS:
                picks = []
                for rep, qs in sorted(runs.items()):
                    ok = [q for q in qs if q["recall_at_10"] >= t]
                    if ok:
                        picks.append(min(ok, key=lambda q: q["p50_us"]))
                if not picks:
                    out.append(f"| {arm} | {t} | not reached | | | | | 0 of {len(runs)} |")
                    continue
                p50 = [q["p50_us"] for q in picks]
                spread = (max(p50) - min(p50)) / med(p50) if len(p50) > 1 and med(p50) else 0.0
                setting = ", ".join(sorted({f"{q['param']}={q['value']:g}" for q in picks}))
                out.append(
                    f"| {arm} | {t} | {setting} | {fmt(med([q['recall_at_10'] for q in picks]), 4)} | {fmt(med(p50))} | {fmt(med([q['p99_us'] for q in picks]))} "
                    f"| {spread * 100:.1f}% | {len(picks)} of {len(runs)} |"
                )
        out.append("\nSweep (median over runs):\n")
        out.append("| arm | setting | recall at 10 | p50 us | p99 us | queries per second (one thread) |")
        out.append("|---|---|---|---|---|---|")
        for arm in arms:
            by = defaultdict(list)
            for q in cells[(lab, n, arm)]["query"]:
                by[(q["param"], q["value"])].append(q)
            for (param, value), qs in sorted(by.items(), key=lambda kv: kv[0][1]):
                out.append(
                    f"| {arm} | {param}={value:g} | {fmt(med([q['recall_at_10'] for q in qs]), 4)} | {fmt(med([q['p50_us'] for q in qs]))} "
                    f"| {fmt(med([q['p99_us'] for q in qs]))} | {fmt(med([q['qps_one_thread'] for q in qs]))} |"
                )
        out.append("")
    print("\n".join(out))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
