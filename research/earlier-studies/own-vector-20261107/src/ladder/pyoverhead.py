"""The Python call floor of the yardstick: the per-query cost of `idx.knn_query(q[None, :], k=...)[0][0]` (Python call, pybind11 boundary, numpy arrays) with
a search that does almost nothing, because the index holds two vectors. The yardstick p50 of hnswlib contains this cost; a JVM arm does not, so the ladder
report subtracts it from the hnswlib reference H (README, 2026-11-07 section) and shows the raw number next to it.
Same wrapper and same timer as yardstick.py (time.perf_counter_ns around the call and the [0][0] indexing, one query at a time, one thread).
Run: uv run --no-project --with numpy --with hnswlib python -I pyoverhead.py --dim 128 --rep 1 --results FILE
"""
import argparse
import json
import os
import time

os.environ.setdefault("OMP_NUM_THREADS", "1")

import hnswlib  # noqa: E402
import numpy as np  # noqa: E402


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--dim", type=int, default=128)
    ap.add_argument("--rep", type=int, default=1)
    ap.add_argument("--passes", type=int, default=5)
    ap.add_argument("--nq", type=int, default=1000)
    ap.add_argument("--results", default="pyoverhead.jsonl")
    a = ap.parse_args()
    rng = np.random.default_rng(7)
    data = rng.standard_normal((2, a.dim)).astype(np.float32)
    queries = rng.standard_normal((a.nq, a.dim)).astype(np.float32)
    idx = hnswlib.Index(space="l2", dim=a.dim)
    idx.init_index(max_elements=16, ef_construction=16, M=16)
    idx.add_items(data)
    idx.set_ef(10)
    idx.set_num_threads(1)
    for q in queries:  # warm
        idx.knn_query(q[None, :], k=2)[0][0]
    lat = []
    for _ in range(a.passes):
        for q in queries:
            t = time.perf_counter_ns()
            idx.knn_query(q[None, :], k=2)[0][0]
            lat.append(time.perf_counter_ns() - t)
    lat.sort()
    row = {
        "cmd": "pyoverhead", "dim": a.dim, "rep": a.rep, "k": 2, "n": 2, "nq": a.nq, "passes": a.passes,
        "p50_us": round(lat[max(0, -(-len(lat) // 2) - 1)] / 1e3, 4),
        "p99_us": round(lat[max(0, -(-len(lat) * 99 // 100) - 1)] / 1e3, 4),
        "hnswlib": getattr(hnswlib, "__version__", "unknown"), "numpy": np.__version__,
        "ts": time.strftime("%Y-%m-%dT%H:%M:%S%z"),
    }
    print(json.dumps(row))
    with open(a.results, "a") as f:
        f.write(json.dumps(row) + "\n")


if __name__ == "__main__":
    main()
