"""Our own exact answers for a prefix of a base file that has no published ground truth (tiervec#338: the 3 million size).

    uv run --no-project --python 3.12 --with numpy python bench/vectors/derive_truth.py BASE QUERIES OUT --rows 3000000 [--k 100] [--metric ip|l2]

The tool is NumPy 2 matrix products in float32 over blocks of the first `--rows` rows of BASE, for every vector of QUERIES. It keeps the best
`k + margin` candidates of each query (`--margin`, default 200), then scores those candidates again in float64 from the stored float32 values and
sorts them by (score, id): the fixed tie-break is the LOWEST id first. The answer is the first `k`. Metrics: `ip` is the negated inner product (the
convention of the published files wikipedia-1M and wikipedia-10M, smaller is better) and `l2` the squared distance. OUT is a ground truth file in the
layout of vectors.py: uint32 queries, uint32 k, then queries x k uint32 ids best first, then queries x k float32 scores. The stdout line `risk` gives
the smallest gap, over all queries, between the float64 score of the k-th answer and that of the best candidate that was left out; a candidate cut
off by float32 rounding could only change the answer if that gap were below about 1e-4, so the tool exits 1 when it is smaller than 1e-3 (a larger
`--margin` then fixes it). Cutoff ties are exact: all candidates below the cutoff score are kept, and of those that tie with it the lowest ids. `--check TRUTH`
compares the result with a published file, prints how many queries have the same id set and the same order, and exits 3 unless every query has the same
id set (the order may differ in near ties) and the scores differ by at most 1e-3.
Standard library and NumPy.
"""
import argparse
import struct
import sys
from pathlib import Path

import numpy as np

sys.path.insert(0, str(Path(__file__).parent))
import vectors  # noqa: E402


def select(scores, ids, keep):
    """the `keep` best entries by (score, id): every entry below the cutoff score, then the lowest ids among those that tie with it"""
    if len(scores) <= keep:
        return scores, ids
    cutoff = np.partition(scores, keep - 1)[keep - 1]
    inside = np.nonzero(scores <= cutoff)[0]
    order = np.lexsort((ids[inside], scores[inside]))[:keep]
    return scores[inside[order]], ids[inside[order]]


def derive(base, queries, rows, k, metric, margin, block=50_000, qblock=500):
    nq, dim = queries.shape
    if not 1 <= k <= rows:
        raise ValueError(f"k={k} needs 1 <= k <= rows ({rows})")
    keep = min(k + margin, rows)  # every one of the `keep` slots is then filled by a real row once all rows are seen
    cand_scores = np.full((nq, keep), np.inf, dtype=np.float32)
    cand_ids = np.zeros((nq, keep), dtype=np.int64)
    qnorm = (queries.astype(np.float64) ** 2).sum(axis=1).astype(np.float32)
    for start in range(0, rows, block):
        chunk = np.ascontiguousarray(base[start:min(start + block, rows)])
        n = len(chunk)
        cnorm = (chunk ** 2).sum(axis=1) if metric == "l2" else None
        ids = np.arange(start, start + n, dtype=np.int64)
        for q0 in range(0, nq, qblock):
            sc = queries[q0:q0 + qblock] @ chunk.T
            sc = -sc if metric == "ip" else (cnorm[None, :] - 2 * sc + qnorm[q0:q0 + qblock, None])
            merged_s = np.concatenate([cand_scores[q0:q0 + qblock], sc], axis=1)
            merged_i = np.concatenate([cand_ids[q0:q0 + qblock], np.broadcast_to(ids, sc.shape)], axis=1)
            for r in range(len(merged_s)):
                cand_scores[q0 + r], cand_ids[q0 + r] = select(merged_s[r], merged_i[r], keep)
    out_ids = np.zeros((nq, k), dtype=np.uint32)
    out_scores = np.zeros((nq, k), dtype=np.float32)
    gap = np.inf
    for q in range(nq):
        rowsel = base[cand_ids[q]].astype(np.float64)
        qv = queries[q].astype(np.float64)
        s = -(rowsel @ qv) if metric == "ip" else ((rowsel - qv) ** 2).sum(axis=1)
        order = np.lexsort((cand_ids[q], s))  # score first, then the lowest id
        out_ids[q] = cand_ids[q][order[:k]]
        out_scores[q] = s[order[:k]].astype(np.float32)
        if keep > k:
            gap = min(gap, float(s[order[k]] - s[order[k - 1]]))
    return out_ids, out_scores, gap


def write_truth(path, ids, scores):
    nq, k = ids.shape
    with open(path, "wb") as f:
        f.write(struct.pack("<II", nq, k))
        f.write(ids.astype("<u4").tobytes())
        f.write(scores.astype("<f4").tobytes())


def compare(ids, scores, truth_path):
    t_ids, t_scores, nq, k = vectors.read_truth(truth_path)
    t_ids = np.frombuffer(t_ids, dtype=np.uint32).reshape(nq, k)[:len(ids)]
    t_scores = np.frombuffer(t_scores, dtype=np.float32).reshape(nq, k)[:len(ids)]
    nq = len(ids)
    same_set = int(sum(set(ids[q].tolist()) == set(t_ids[q].tolist()) for q in range(nq)))
    same_order = int((ids == t_ids).all(axis=1).sum())
    return nq, same_set, same_order, float(np.abs(scores - t_scores).max())


def main(argv=None):
    p = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    p.add_argument("base", type=Path)
    p.add_argument("queries", type=Path)
    p.add_argument("out", type=Path)
    p.add_argument("--rows", type=int, required=True)
    p.add_argument("--k", type=int, default=100)
    p.add_argument("--metric", choices=["ip", "l2"], default="ip")
    p.add_argument("--margin", type=int, default=200)
    p.add_argument("--queries-limit", type=int, default=None, help="only the first N queries (tests)")
    p.add_argument("--check", type=Path, help="a published ground truth file to compare with")
    a = p.parse_args(argv)
    count, dim = vectors.header(a.base)
    have = vectors.rows_in_file(a.base)
    if a.rows > have:
        p.error(f"{a.base} holds {have} rows, {a.rows} asked")
    base = np.memmap(a.base, dtype="<f4", mode="r", offset=8, shape=(have, dim))
    nq = vectors.rows_in_file(a.queries)
    q = np.array(np.memmap(a.queries, dtype="<f4", mode="r", offset=8, shape=(nq, vectors.header(a.queries)[1])))
    if a.queries_limit:
        q = q[:a.queries_limit]
    ids, scores, gap = derive(base, q, a.rows, a.k, a.metric, a.margin)
    write_truth(a.out, ids, scores)
    print(f"derived {len(q)} queries x k={a.k} over {a.rows} rows, metric {a.metric}, margin {a.margin}")
    print(f"risk smallest gap beyond the k-th answer {gap:.3e}")
    if a.check:
        nq_c, same_set, same_order, dmax = compare(ids, scores, a.check)
        n = len(q)
        print(f"check against {a.check.name}: {n} queries, same id set {same_set}, same order {same_order}, largest score difference {dmax:.3e}")
        if same_set != n or not np.isfinite(dmax) or dmax > 1e-3:
            print("MISMATCH: every query must have the published id set (order may differ in near ties) and scores within 1e-3", file=sys.stderr)
            return 3
    return 1 if gap < 1e-3 else 0


if __name__ == "__main__":
    sys.exit(main())
