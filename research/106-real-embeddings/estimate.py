#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.10"
# dependencies = []
# ///
"""Runtime and memory estimates of study 106, computed from the result files of the synthetic runs of 2026-11-12 (tvm-h1m, tvm-diag1m, tvm-h100k-smoke), never typed.

    uv run --no-project python -I estimate.py [--ref-dir DIR] [--queries 1000] [--reps 3] [--load-seconds 60]

An arm's wall time is estimated as: the load of the files (an assumption, no real file has been read yet) + the settled seconds of the synthetic arm that has the same build + the
search cells (the sum over the ef values of the synthetic p50, times 1 warm-up pass plus --reps timed passes, times --queries) + the harness's own exact scan for the one filtered cell
(the synthetic run's exactScanSeconds, scaled from its 200 queries to --queries). The synthetic runs were on the laptop cores 12-15 (4 low-power cores, 3 build threads); the mini's
bulk cores 12-17 are different cores, so this is a laptop-core figure and a guide, not a measurement of the mini.
"""
from __future__ import annotations

import argparse
from pathlib import Path


def kv(line: str) -> dict[str, str]:
    return dict(t.split("=", 1) for t in line.split() if "=" in t)


def read(path: Path) -> dict:
    d: dict = {"p50": {}, "settled": None, "rss": None, "wall": None, "scan": None, "q": None}
    for line in path.read_text(errors="replace").splitlines():
        tag = line.split(" ", 1)[0]
        r = kv(line)
        if tag == "SEARCH" and r.get("kind") == "unfiltered":
            d["p50"][int(r["ef"])] = int(r["p50us"]) / 1e6
        elif tag == "BUILD":
            d["settled"] = float(r["settledSeconds"])
        elif tag == "MEMORY" and "rssPeakMB" in r:
            d["rss"] = max(d["rss"] or 0, float(r["rssPeakMB"]))
        elif tag == "BENCH-SUMMARY":
            d["wall"] = float(r["wallSeconds"])
        elif tag == "DATA" and "exactScanSeconds" in r:
            d["scan"] = float(r["exactScanSeconds"])
            d["q"] = int(r["queries"])
    return d


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--ref-dir", type=Path, default=Path.home() / "repos/humemai/mmdbbench/.notes/bench/repros/tiervec-measure-20261112/results")
    ap.add_argument("--queries", type=int, default=1000)
    ap.add_argument("--reps", type=int, default=3)
    ap.add_argument("--load-seconds", type=float, default=60.0)
    a = ap.parse_args()
    files = {k: read(a.ref_dir / f) for k, f in {"d1": "h1m-diag-d1-jdk25.txt", "d2": "h1m-diag-d2-jdk25.txt", "d3": "h1m-diag-d3-jdk25.txt", "s100k": "h100k-smoke-jdk25.txt"}.items()}
    sweep = (20, 50, 100, 200, 400, 800, 1600, 3200)
    # arm: (build source, p50 source). a0 has no synthetic p50 above ef=400 at 100k, so the 1M p50 of the same build stands in (at ef=100 the 100k p50 is the larger of the two, 6.47 against 5.71 ms in issue #106)
    arms = {"a0 real 100k, M16 efc200": ("s100k", "d1"), "a1 real 1M, M16 efc200": ("d1", "d1"), "a2 real 1M, M32 efc400": ("d2", "d2"), "a3 real 1M, one rebuild (conditional)": ("d3", "d3")}
    print("| arm | settled s | search cells s | exact scan s | load s | wall estimate min | peak resident GB (synthetic run) |\n|---|---:|---:|---:|---:|---:|---:|")
    total = 0.0
    for name, (bsrc, psrc) in arms.items():
        b, p = files[bsrc], files[psrc]
        search = sum(p["p50"][ef] for ef in sweep) * (1 + a.reps) * a.queries
        scan = (files["d1"]["scan"] or 0) * a.queries / (files["d1"]["q"] or a.queries) if bsrc != "s100k" else (files["d1"]["scan"] or 0) * a.queries / (files["d1"]["q"] or a.queries) / 10
        wall = a.load_seconds + b["settled"] + search + scan
        if not name.startswith("a3"):
            total += wall
        rss = files[bsrc]["rss"]
        print(f"| {name} | {b['settled']:.0f} | {search:.0f} | {scan:.0f} | {a.load_seconds:.0f} | {wall / 60:.0f} | {'' if rss is None else f'{rss / 1000:.1f}'} |")
    print(f"\nA0 + A1 + A2 in one chain: about {total / 3600:.1f} hours of wall time on the laptop's 4 low-power cores; a3 adds the line above.")
    print(f"Assumed: {a.queries} queries, {a.reps} timed passes, the 8 ef values {sweep}, the load of the files {a.load_seconds:.0f} s.")


if __name__ == "__main__":
    main()
