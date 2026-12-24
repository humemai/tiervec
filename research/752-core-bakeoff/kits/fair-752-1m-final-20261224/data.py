"""The held-out files of the last comparison: uv run --no-project python -I data.py --pool P --queries Q --start S --rows R ...

The pool: R rows of the source pool from row S on. The queries: the same queries in another order: places 0..99 (scored) hold old queries
2000..2099, the last 1,000 places (they choose the effort) hold old queries 3000..3999, and the others fill the rest, in an order drawn from the seed.
Earlier runs of the bake-off loaded and wrote rows below --used-rows, scored old queries 0..499, and chose the effort on old queries 4000..4999.
Both new files are checked against that, by place and by content, and nothing is written over an existing file until every check has passed.
"""

import argparse
import hashlib
import os
import random
import struct
import sys
from pathlib import Path

SCORED_BEFORE, EFFORT_BEFORE = range(0, 500), range(4000, 5000)
SCORED_NOW, EFFORT_NOW = range(2000, 2100), range(3000, 4000)


def header(path, exact=True):
    """(rows, dimension). A source file may be a cut of a larger one that kept its header, so its rows are counted from its size."""
    with open(path, "rb") as f:
        n, d = struct.unpack("<II", f.read(8))
    held = (Path(path).stat().st_size - 8) // (d * 4)
    if (exact and Path(path).stat().st_size != 8 + n * d * 4) or held > n:
        sys.exit(f"{path}: the header says {n} rows of {d}, the size does not fit")
    if held != n:
        print(f"note: {path} holds {held} rows, its header says {n}: the header of the file it was cut from")
    return held, d


def rows(path, first, count, d):
    with open(path, "rb") as f:
        f.seek(8 + first * d * 4)
        for _ in range(count):
            row = f.read(d * 4)
            if len(row) != d * 4:
                sys.exit(f"{path}: ends early")
            yield row


def digest(b):
    return hashlib.blake2b(b, digest_size=16).digest()


def write(path, n, d, chunks):
    sha = hashlib.sha256()
    with open(f"{path}.tmp", "wb") as f:
        head = struct.pack("<II", n, d)
        f.write(head)
        sha.update(head)
        for b in chunks:
            f.write(b)
            sha.update(b)
    return sha.hexdigest()


def main():
    ap = argparse.ArgumentParser()
    for name in ("pool", "queries", "out-pool", "out-queries"):
        ap.add_argument(f"--{name}", required=True)
    for name in ("start", "rows", "used-rows", "seed"):
        ap.add_argument(f"--{name}", type=int, required=True)
    a = ap.parse_args()
    total, d = header(a.pool, exact=False)
    nq, qd = header(a.queries, exact=False)
    if qd != d or nq != 5000:
        sys.exit(f"the query file has {nq} rows of {qd}, expected 5000 of {d}")
    if a.start < a.used_rows or a.start + a.rows > total:
        sys.exit(f"rows {a.start} to {a.start + a.rows} must lie past the {a.used_rows} used rows and inside the {total} of the pool")

    used = {digest(r) for r in rows(a.pool, 0, a.used_rows, d)}
    copies = 0

    def new_rows():
        nonlocal copies
        for r in rows(a.pool, a.start, a.rows, d):
            copies += digest(r) in used
            yield r

    pool_sha = write(a.out_pool, a.rows, d, new_rows())
    print(f"pool: rows {a.start} to {a.start + a.rows - 1} of the source, none of the places 0 to {a.used_rows - 1} that earlier runs used")
    print(f"pool: {copies} of {a.rows} rows are byte for byte equal to a row that earlier runs used (duplicates in the source)")
    if copies > a.rows // 1000:
        sys.exit("more than 0.1 percent of the new rows are copies of used rows: take another start")

    old = list(rows(a.queries, 0, nq, d))
    others = [i for i in range(nq) if i not in SCORED_NOW and i not in EFFORT_NOW]
    random.Random(a.seed).shuffle(others)
    order = [*SCORED_NOW, *others, *EFFORT_NOW]
    if sorted(order) != list(range(nq)):
        sys.exit("the new order is not a permutation of the queries")
    before = {digest(old[i]) for i in (*SCORED_BEFORE, *EFFORT_BEFORE)}
    scored, effort = order[:100], order[-1000:]
    by_place = set(scored + effort) & set(SCORED_BEFORE) | set(scored + effort) & set(EFFORT_BEFORE)
    by_content = sum(digest(old[i]) in before for i in scored + effort)
    print(f"queries: scored or effort queries that were scored or chose the effort before: {len(by_place)} by place, {by_content} byte for byte")
    if by_place or by_content:
        sys.exit("a scored or effort query was used before")
    query_sha = write(a.out_queries, nq, d, (old[i] for i in order))
    # only now, with every check passed, do the files take their names
    for path in (a.out_pool, a.out_queries):
        os.replace(f"{path}.tmp", path)
    for path, n in ((a.out_pool, a.rows), (a.out_queries, nq)):
        if header(path) != (n, d):
            sys.exit(f"{path}: wrong header")
        print(f"header: {path} holds {n} rows of {d}")
    print(f"sha256 {pool_sha}  {a.out_pool}")
    print(f"sha256 {query_sha}  {a.out_queries}")


main()
