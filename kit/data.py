"""Checks the vector files before anything is computed from them.

    uv run --no-project python -I data.py --pool P --queries Q --start S --rows R --scored first:count --effort first:count

A file is a u32 row count, a u32 dimension, and float32 rows. The pool must hold the rows S to S+R-1, both files must have the same dimension, and the scored
queries and the effort queries must not share a query. Prints what the files are, so that two machines can be compared.
"""

import argparse
import hashlib
import struct
import sys
from pathlib import Path


def header(path):
    """(rows the file holds, dimension). A cut of a larger file may keep its header, so rows are counted from the size."""
    with open(path, "rb") as f:
        n, d = struct.unpack("<II", f.read(8))
    held = (Path(path).stat().st_size - 8) // (d * 4)
    if held > n:
        sys.exit(f"{Path(path).name}: the header says {n} rows of {d}, the file holds more")
    return held, d


def sample(path, start, count, d):
    """sha256 of up to 4096 rows spread evenly from `start` to `start + count - 1`."""
    k, h = min(count, 4096), hashlib.sha256()
    with open(path, "rb") as f:
        for i in range(k):
            f.seek(8 + (start + i * (count - 1) // max(k - 1, 1)) * d * 4)
            h.update(f.read(d * 4))
    return h.hexdigest()


def main():
    ap = argparse.ArgumentParser()
    for name in ("pool", "queries", "scored", "effort"):
        ap.add_argument(f"--{name}", required=True)
    for name in ("start", "rows"):
        ap.add_argument(f"--{name}", type=int, required=True)
    a = ap.parse_args()
    total, d = header(a.pool)
    nq, qd = header(a.queries)
    if qd != d:
        sys.exit(f"the queries have dimension {qd}, the pool {d}")
    if a.start + a.rows > total:
        sys.exit(f"rows {a.start} to {a.start + a.rows - 1} are not inside the {total} rows of the pool")
    scored, effort = (range(f, f + c) for f, c in (map(int, x.split(":")) for x in (a.scored, a.effort)))
    if (
        not scored
        or not effort
        or max(scored.stop, effort.stop) > nq
        or max(scored.start, effort.start) < min(scored.stop, effort.stop)
    ):
        sys.exit(f"the scored and effort queries must be two separate ranges below {nq}")
    print(f"pool: {total} rows of {d}, sample of the rows used sha256 {sample(a.pool, a.start, a.rows, d)}")
    print(f"queries: {nq} rows, sample sha256 {sample(a.queries, 0, nq, d)}")


if __name__ == "__main__":
    main()
