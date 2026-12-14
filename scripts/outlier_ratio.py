#!/usr/bin/env python3
# /// script
# requires-python = ">=3.10"
# dependencies = ["numpy>=1.26"]
# ///
"""The outlier ratio of an embedding set (issue #562): per vector ``max |x_i| / rms(x)`` with ``rms(x) = sqrt(mean(x_i^2))``, then its median, mean,
p99 and maximum over the base. The ratio is the same for a vector and for its unit-length copy. SQ8 of tiervec has one minimum and one step per
vector, so a high ratio means a few components stretch the range of the 255 steps.

    uv run --python 3.12 scripts/outlier_ratio.py DATA_DIR [--dim D] [--name NAME] [--out FILE.json]

DATA_DIR is the output of ``prep_real_dataset.py`` (``vectors.f32`` and ``meta.properties``). ``--dim D`` keeps the first D components and rescales
each vector to unit length, as ``OneBitScreen --dim`` does (dbpedia768). One JSON line is printed, and written to ``--out``.
"""

from __future__ import annotations

import argparse
import json
from pathlib import Path

import numpy as np


def meta(directory: Path) -> dict[str, str]:
    out = {}
    for line in (directory / "meta.properties").read_text().splitlines():
        key, eq, value = line.partition("=")
        if eq:
            out[key] = value
    return out


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("data", type=Path)
    ap.add_argument("--dim", type=int, default=0)
    ap.add_argument("--name", default="")
    ap.add_argument("--out", type=Path)
    args = ap.parse_args()
    m = meta(args.data)
    count, full = int(m["count"]), int(m["dim"])
    dim = args.dim or full
    if dim > full:
        raise SystemExit(f"--dim {dim} is above the dimension {full} of the data")
    mm = np.memmap(args.data / "vectors.f32", dtype="<f4", mode="r", shape=(count, full))
    ratios = np.empty(count)
    for start in range(0, count, 10000):
        x = np.asarray(mm[start : start + 10000, :dim], dtype=np.float64)
        rms = np.sqrt((x * x).mean(axis=1))
        ratios[start : start + 10000] = np.abs(x).max(axis=1) / rms
    row = {
        "name": args.name or args.data.name,
        "dim": dim,
        "rows": count,
        "median": float(np.median(ratios)),
        "mean": float(ratios.mean()),
        "p99": float(np.percentile(ratios, 99)),
        "max": float(ratios.max()),
    }
    print(json.dumps(row))
    if args.out:
        args.out.write_text(json.dumps(row) + "\n")


if __name__ == "__main__":
    main()
