"""Tables of the store-once kit of humemai/tiervec#502: tiervec with its own copy of the vectors (tv-own), tiervec over the host column
(tv-over, store-once) and SQLite vec1, each in two cache states, generated from the result files of cell.sh. Nothing is typed.
usage: uv run python -I analyze_store_once.py CLAIM_DIR [--label LABEL]
CLAIM_DIR holds *.jsonl (searched recursively) and optionally rounds.tsv (host load per round, a description only). Lines: kind build, load, size
(phase build, state none) and prep, restart, query, peak (phase search, state warm or cold, rep = the round). Latency is compared at equal recall:
for each arm, state and round the p50 at a target recall is interpolated linearly between the two neighbouring points of the fixed search grid (recall
against p50), and "not reached" when the grid never gets there. Ratios are per round (the arms of a round ran on the same cores at the same time of
the claim), then the median over rounds with the lowest and highest round. A setting of one arm is never set against another setting."""

import glob
import json
import statistics
import sys
from collections import defaultdict

TARGETS = (0.90, 0.95, 0.99)
PAIRS = (("tv-over", "tv-own"), ("tv-over", "vec1-opq"), ("tv-own", "vec1-opq"), ("tv-over", "vec1-ivf"))
STATES = ("warm", "cold")
WARM_READ_LIMIT = (
    0.05  # a warm sweep that read more than 5 percent of the bytes per query of the cold one was not cached
)


def med(xs):
    xs = [x for x in xs if x is not None]
    return statistics.median(xs) if xs else None


def fmt(x, digits=1):
    return "n/a" if x is None else f"{x:,.{digits}f}"


def load(folder, label):
    rows = []
    for p in sorted(glob.glob(f"{folder}/**/*.jsonl", recursive=True)):
        for line in open(p):
            line = line.strip()
            if line:
                d = json.loads(line)
                if label is None or d.get("label") == label:
                    rows.append(d)
    return rows


def at_recall(points, target):
    """p50 at the target recall from (recall, p50) grid points: the point itself on an exact hit, linear between the two points that bracket the
    target, None otherwise (never a point of another recall in its place)"""
    pts = sorted(points)
    for r, lat in pts:
        if r == target:
            return lat
    for (r0, l0), (r1, l1) in zip(pts, pts[1:]):
        if r0 < target < r1:
            return l0 + (l1 - l0) * (target - r0) / (r1 - r0)
    return None


def why_none(points, target):
    """the word for a missing value: the grid starts above the target (a latency below the first point), or never gets there"""
    return "below grid" if points and min(r for r, _ in points) > target else "not reached"


def main(argv):
    if len(argv) < 2:
        print(__doc__)
        return 2
    label = argv[argv.index("--label") + 1] if "--label" in argv else None
    rows = load(argv[1], label)
    if not rows:
        sys.exit("error: no result lines")
    seen = set()
    for d in rows:
        key = (d["label"], d["arm"], d["phase"], d["state"], d["rep"], d["kind"], d.get("param"), d.get("value"))
        if key in seen:
            sys.exit(f"error: duplicate record {key}: two attempts in one folder; keep only the counting attempt")
        seen.add(key)
    out = []
    for lab in sorted({d["label"] for d in rows}):
        rs = [d for d in rows if d["label"] == lab]
        arms = sorted({d["arm"] for d in rs})
        first = rs[0]
        out.append(
            f"### {lab}, {first['n']:,} rows, {first['dim']} dimensions, {first['metric']}, SQLite {first['sqlite']}\n"
        )
        out.append(
            f"{first['threads']} build threads, {first['nq']} queries, one query thread, SQLite page cache {first['cache_kib'] // 1024} MiB, WAL, mmap off.\n"
        )
        out.append("Build (once per arm in this claim):\n")
        out.append(
            "| arm | load s | build s | database GiB | raw vectors GiB | peak RSS GiB | claim cgroup peak so far GiB | restart cold s | restart warm s |"
        )
        out.append("|---|---|---|---|---|---|---|---|---|")
        for arm in arms:

            def one(kind, key, arm=arm, phase="build", state="none"):
                return med(
                    [
                        d.get(key)
                        for d in rs
                        if d["arm"] == arm and d["kind"] == kind and d["phase"] == phase and d["state"] == state
                    ]
                )

            def rst(state, arm=arm):
                return med(
                    [
                        d["restart_to_first_query_s"]
                        for d in rs
                        if d["arm"] == arm and d["kind"] == "restart" and d["state"] == state
                    ]
                )

            gib = lambda v: None if v is None else v / 2**30  # noqa: E731
            kib = lambda v: None if not v else v / 2**20  # noqa: E731
            out.append(
                f"| {arm} | {fmt(one('load', 'load_s'))} | {fmt(one('build', 'build_s'))} | {fmt(gib(one('size', 'db_bytes')), 2)} | {fmt(gib(one('size', 'raw_vectors_bytes')), 2)} "
                f"| {fmt(kib(one('build', 'hwm_load_build_kib')), 2)} | {fmt(kib(one('build', 'cgroup_peak_kib')), 2)} | {fmt(rst('cold'), 3)} | {fmt(rst('warm'), 3)} |"
            )
        # per (arm, state, round): grid points
        grid = defaultdict(list)  # (arm, state, round) -> [(recall, p50, point row)]
        for d in rs:
            if d["kind"] == "query":
                grid[(d["arm"], d["state"], d["rep"])].append((d["recall_at_10"], d["p50_us"], d))
        rounds = sorted({k[2] for k in grid})
        out.append(f"\nRounds with scored rows: {rounds}\n")
        # proof of the cache state: bytes the process read from the disk per query (read_bytes of /proc/self/io)
        out.append(
            "Cache state proof: bytes read from the disk per query by the timed sweep (/proc/self/io read_bytes, median over rounds and grid points).\n"
        )
        out.append("| arm | warm KiB per query | cold KiB per query | warm over cold | warm state holds |")
        out.append("|---|---|---|---|---|")
        # a warm sweep is valid only when every one of its grid points read at most 5 percent of the bytes that the cold sweep of the same arm, round
        # and setting read; a failed one is rejected whole and does not enter the equal-recall tables (a median must not hide it)
        bad_warm = set()
        for (arm, st, r), g in grid.items():
            if st != "warm":
                continue
            cold = {(d["param"], d["value"]): d["io_read_bytes"] for _, _, d in grid.get((arm, "cold", r), [])}
            for _, _, d in g:
                c = cold.get((d["param"], d["value"]))
                if c is None or d["io_read_bytes"] > WARM_READ_LIMIT * c:
                    bad_warm.add((arm, r))
                    break
        for arm in arms:
            per = {}
            for st in STATES:
                v = [
                    d["io_read_bytes"] / d["nq"] / 1024
                    for k, g in grid.items()
                    if k[0] == arm and k[1] == st
                    for _, _, d in g
                ]
                per[st] = med(v)
            ratio = None if not per["cold"] or per["warm"] is None else per["warm"] / per["cold"]
            ok = ratio is not None and ratio <= WARM_READ_LIMIT and not any(a == arm for a, _ in bad_warm)
            out.append(
                f"| {arm} | {fmt(per['warm'], 2)} | {fmt(per['cold'], 2)} | {'n/a' if ratio is None else f'{ratio:.3f}'} | {'yes' if ok else 'NO (cached state not shown)'} |"
            )
        out.append(
            "\nWarm sweeps rejected (a grid point read more than 5 percent of the cold bytes, or has no cold twin): "
            + (", ".join(f"{a} r{r}" for a, r in sorted(bad_warm)) or "none")
            + "\n"
        )
        for a, r in bad_warm:
            del grid[(a, "warm", r)]
        for st in STATES:
            out.append(f"\n#### {st}: latency against recall over the fixed grid (median over rounds)\n")
            out.append("| arm | setting | recall at 10 | p50 us | p99 us | KiB read per query |")
            out.append("|---|---|---|---|---|---|")
            for arm in arms:
                by = defaultdict(list)
                for (a, s, _), g in grid.items():
                    if a == arm and s == st:
                        for _, _, d in g:
                            by[(d["param"], d["value"])].append(d)
                for (param, value), ds in sorted(by.items(), key=lambda kv: kv[0][1]):
                    out.append(
                        f"| {arm} | {param}={value:g} | {fmt(med([d['recall_at_10'] for d in ds]), 4)} | {fmt(med([d['p50_us'] for d in ds]))} "
                        f"| {fmt(med([d['p99_us'] for d in ds]))} | {fmt(med([d['io_read_bytes'] / d['nq'] / 1024 for d in ds]), 2)} |"
                    )
            out.append(f"\n#### {st}: p50 (us) at equal recall, interpolated on the grid, per round\n")
            out.append("| arm | recall | " + " | ".join(f"r{r}" for r in rounds) + " | median |")
            out.append("|---|---|" + "---|" * (len(rounds) + 1))
            at = {}
            for arm in arms:
                for t in TARGETS:
                    vals, why = [], []
                    for r in rounds:
                        g = [(x[0], x[1]) for x in grid.get((arm, st, r), [])]
                        vals.append(at_recall(g, t) if g else None)
                        why.append(why_none(g, t) if g else "no sweep")
                    at[(arm, t)] = vals
                    out.append(
                        f"| {arm} | {t} | "
                        + " | ".join(why[i] if v is None else fmt(v) for i, v in enumerate(vals))
                        + f" | {fmt(med(vals))} |"
                    )
            out.append(f"\n#### {st}: paired ratio of p50 at equal recall (numerator over denominator, per round)\n")
            out.append(
                "| pair | recall | " + " | ".join(f"r{r}" for r in rounds) + " | median | lowest | highest | spread |"
            )
            out.append("|---|---|" + "---|" * (len(rounds) + 4))
            for num, den in PAIRS:
                if num not in arms or den not in arms:
                    continue
                for t in TARGETS:
                    a, b = at[(num, t)], at[(den, t)]
                    rat = [x / y if x is not None and y else None for x, y in zip(a, b)]
                    ok = [x for x in rat if x is not None]
                    if ok:
                        m = med(ok)
                        tail = f"{fmt(m, 3)} | {fmt(min(ok), 3)} | {fmt(max(ok), 3)} | {(max(ok) - min(ok)) / m * 100:.1f}%"
                    else:
                        tail = "n/a | | | "
                    out.append(
                        f"| {num} / {den} | {t} | "
                        + " | ".join("n/a" if v is None else f"{v:.3f}" for v in rat)
                        + f" | {tail} |"
                    )
        out.append("")
    print("\n".join(out))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
