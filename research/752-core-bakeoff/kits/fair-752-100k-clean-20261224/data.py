"""The files of the main runs: uv run --no-project python -I data.py --pool P --queries Q --start S --rows R --used a:b,c:d --out-pool F --out-queries G

The pool: R rows of the source pool from row S on. The queries: the same 5,000 queries in another order. Places 0..499 (scored: the write stream
scores 0..99, the aging stream 0..499) hold old queries 500..999. The last 1,000 places (they choose the effort) hold old queries 1000..1999.
Earlier runs scored old queries 0..499 and chose the effort on 4000..4999; the 1,000,000 final scores 2000..2099 and chooses on 3000..3999.
Rows and queries are checked against those, by place and by content, and no file takes its name until every check has passed.
"""

import argparse
import hashlib
import os
import struct
import sys
from pathlib import Path

SCORED_NOW, EFFORT_NOW = range(500, 1000), range(1000, 2000)
TAKEN = {
    "scored by earlier runs": range(0, 500),
    "chose the effort in earlier runs": range(4000, 5000),
    "scored by the 1,000,000 final": range(2000, 2100),
    "chooses the effort in the 1,000,000 final": range(3000, 4000),
}


def header(path):
    """(rows, dimension). A source file may be a cut of a larger one that kept its header, so its rows are counted from its size."""
    with open(path, "rb") as f:
        n, d = struct.unpack("<II", f.read(8))
    held = (Path(path).stat().st_size - 8) // (d * 4)
    if held > n:
        sys.exit(f"{path}: the header says {n} rows of {d}, the file holds more")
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
    with open(f"{path}.tmp", "wb") as f:
        f.write(struct.pack("<II", n, d))
        for b in chunks:
            f.write(b)


def sha256(path):
    with open(path, "rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def main():
    ap = argparse.ArgumentParser()
    for name in ("pool", "queries", "out-pool", "out-queries", "used"):
        ap.add_argument(f"--{name}", required=True)
    for name in ("start", "rows"):
        ap.add_argument(f"--{name}", type=int, required=True)
    a = ap.parse_args()
    total, d = header(a.pool)
    nq, qd = header(a.queries)
    if qd != d or nq != 5000:
        sys.exit(f"the query file has {nq} rows of {qd}, expected 5000 of {d}")
    end = a.start + a.rows
    if end > total:
        sys.exit(f"rows {a.start} to {end - 1} are not inside the {total} rows of the pool")
    used = [tuple(map(int, x.split(":"))) for x in a.used.split(",")]
    for first, last in used:
        print(f"rows: {a.start} to {end - 1} against {first} to {last - 1}: {'OVERLAP' if a.start < last and first < end else 'no overlap'}")
        if a.start < last and first < end:
            sys.exit("the new rows overlap used rows")
    seen = set()
    for first, last in used:
        seen.update(digest(r) for r in rows(a.pool, first, max(0, min(last, total) - first), d))
    copies = 0

    def new_rows():
        nonlocal copies
        for r in rows(a.pool, a.start, a.rows, d):
            copies += digest(r) in seen
            yield r

    write(a.out_pool, a.rows, d, new_rows())
    print(f"rows: {copies} of {a.rows} new rows are byte for byte equal to a used row (duplicates in the source)")
    if copies > a.rows // 1000:
        sys.exit("more than 0.1 percent of the new rows are copies of used rows: take another start")

    old = list(rows(a.queries, 0, nq, d))
    mine = [*SCORED_NOW, *EFFORT_NOW]
    contents = {digest(old[i]) for i in mine}
    for what, places in TAKEN.items():
        by_place = len(set(mine) & set(places))
        by_content = sum(digest(old[i]) in contents for i in places)
        print(f"queries: scored or effort queries of this kit that were {what}: {by_place} by place, {by_content} byte for byte")
        if by_place or by_content:
            sys.exit("a scored or effort query is used elsewhere")
    others = [i for i in range(nq) if i not in SCORED_NOW and i not in EFFORT_NOW]
    order = [*SCORED_NOW, *others, *EFFORT_NOW]
    if sorted(order) != list(range(nq)):
        sys.exit("the new order is not a permutation of the queries")
    write(a.out_queries, nq, d, (old[i] for i in order))
    for path, n in ((a.out_pool, a.rows), (a.out_queries, nq)):
        os.replace(f"{path}.tmp", path)
        if header(path) != (n, d):
            sys.exit(f"{path}: wrong header")
        print(f"sha256 {sha256(path)}  {path} ({n} rows of {d})")


main()
