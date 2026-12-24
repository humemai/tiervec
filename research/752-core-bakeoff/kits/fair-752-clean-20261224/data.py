"""The files of the main runs: uv run --no-project python -I data.py --pool P --queries Q --start S --rows R --used a:b,c:d --out-pool F --out-queries G

The pool: R rows of the source pool from row S on. The queries: the same 5,000 queries in another order: the --scored ones in the first places
(the driver scores from place 0), the --effort ones in the last places (they choose the effort). Both are checked against --used-queries.
Rows and queries are checked against those, by place and by content, and no file takes its name until every check has passed.
"""

import argparse
import hashlib
import os
import struct
import sys
from pathlib import Path

def places(text):
    """"a:b,c:d" as a list of row numbers."""
    return [i for part in text.split(",") for i in range(*map(int, part.split(":")))]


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
    for name in ("pool", "queries", "out-pool", "out-queries", "used", "scored", "effort", "used-queries"):
        ap.add_argument(f"--{name}", required=True)
    for name in ("start", "rows", "scored-count"):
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
    scored, effort = places(a.scored), places(a.effort)
    mine = scored + effort
    if len(scored) < a.scored_count or len(effort) != 1000 or len(set(mine)) != len(mine) or max(mine) >= nq:
        sys.exit(f"queries: {len(scored)} scored (at least {a.scored_count}) and {len(effort)} effort queries (1,000), no query twice, all below {nq}")
    contents = {digest(old[i]) for i in mine}
    for part in a.used_queries.split(","):
        taken = places(part)
        by_place = len(set(mine) & set(taken))
        by_content = sum(digest(old[i]) in contents for i in taken)
        print(f"queries: scored or effort queries of this kit among the used {part}: {by_place} by place, {by_content} byte for byte")
        if by_place or by_content:
            sys.exit("a scored or effort query is used elsewhere")
    others = [i for i in range(nq) if i not in set(mine)]
    order = [*scored, *others, *effort]
    if sorted(order) != list(range(nq)):
        sys.exit("the new order is not a permutation of the queries")
    write(a.out_queries, nq, d, (old[i] for i in order))
    for path, n in ((a.out_pool, a.rows), (a.out_queries, nq)):
        os.replace(f"{path}.tmp", path)
        if header(path) != (n, d):
            sys.exit(f"{path}: wrong header")
        print(f"sha256 {sha256(path)}  {path} ({n} rows of {d})")


main()
