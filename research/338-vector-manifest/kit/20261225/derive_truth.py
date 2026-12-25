"""Our own exact answers for a prefix of a base file that has no published ground truth (tiervec#338: the 3 million size).

    uv run --no-project --python 3.12 --with numpy python bench/vectors/derive_truth.py BASE QUERIES OUT --rows 3000000 [--k 100] [--metric ip|l2]

The tool is NumPy 2 matrix products in float32 over blocks of the first `--rows` rows of BASE, for every vector of QUERIES. A float32 product has a
rounding error of at most gamma(dim + 4) * |q| * |x|, so the tool keeps, for each query, every row that this bound cannot exclude from the best `k`
(however many tie), and scores only those rows again in float64 from the stored float32 values. It sorts them by (score, id): the fixed tie-break is
the LOWEST id first. The answer is the first `k`. Metrics: `ip` is the negated inner product (the convention of the published files wikipedia-1M and
wikipedia-10M, smaller is better) and `l2` the squared distance. OUT is a ground truth file in the layout of vectors.py: uint32 queries, uint32 k, then
queries x k uint32 ids best first, then queries x k float32 scores. The stdout line gives the largest pool of any query. `--check TRUTH` compares the result
with a published file, scores for the same id, prints how many queries have the same id set and the same order, and exits 3 unless every query has the
same id set (the order may differ in near ties) and the scores of equal ids differ by a finite amount of at most 1e-3.
Standard library and NumPy.
"""

import argparse
import struct
import sys
from pathlib import Path

import numpy as np

sys.path.insert(0, str(Path(__file__).parent))
import vectors  # noqa: E402


def prune(s, b, ids, k):
    """keep the entries that can still be among the k best: the true score lies in [s - b, s + b], so an entry with s - b above the k-th smallest
    s + b has at least k entries that are surely better"""
    if len(s) <= k:
        return s, b, ids
    upper = np.partition(s + b, k - 1)[k - 1]
    keep = (s - b) <= upper
    return s[keep], b[keep], ids[keep]


def derive(base, queries, rows, k, metric, block=50_000, qblock=200):
    """(ids, scores, largest pool): the exact k best of the first `rows` rows for every query, lowest id first on ties. The coarse scores are
    float32 products, so each carries the rounding bound gamma(dim + 4) * |q| * |x| (twice that bound for l2, which adds the squared norms); the
    pool of a query keeps every row that the bound cannot exclude, however many tie, and only those pools are scored again in float64."""
    nq, dim = queries.shape
    if not 1 <= k <= rows:
        raise ValueError(f"k={k} needs 1 <= k <= rows ({rows})")
    n_ops = dim + 4
    gamma = 2.0 * n_ops * 2.0**-24 / (1 - n_ops * 2.0**-24)
    q64 = queries.astype(np.float64)
    qnorm = np.sqrt((q64**2).sum(axis=1))
    qsq = qnorm**2
    pools = [(np.empty(0), np.empty(0), np.empty(0, dtype=np.int64)) for _ in range(nq)]
    for start in range(0, rows, block):
        chunk = np.ascontiguousarray(base[start : min(start + block, rows)])
        n = len(chunk)
        xnorm = np.sqrt((chunk.astype(np.float64) ** 2).sum(axis=1))
        ids = np.arange(start, start + n, dtype=np.int64)
        for q0 in range(0, nq, qblock):
            dots = queries[q0 : q0 + qblock] @ chunk.T
            for r in range(len(dots)):
                q = q0 + r
                if metric == "ip":
                    sc = -dots[r].astype(np.float64)
                    bd = gamma * qnorm[q] * xnorm
                else:
                    sc = (xnorm**2) - 2 * dots[r].astype(np.float64) + qsq[q]
                    bd = gamma * (qnorm[q] + xnorm) ** 2
                bs, bb, bi = prune(sc, bd, ids, k)
                ps, pb, pi = pools[q]
                pools[q] = prune(np.concatenate([ps, bs]), np.concatenate([pb, bb]), np.concatenate([pi, bi]), k)
    out_ids = np.zeros((nq, k), dtype=np.uint32)
    out_scores = np.zeros((nq, k), dtype=np.float32)
    biggest = 0
    for q in range(nq):
        pi = pools[q][2]
        biggest = max(biggest, len(pi))
        rowsel = base[pi].astype(np.float64)
        qv = q64[q]
        sc = -(rowsel @ qv) if metric == "ip" else ((rowsel - qv) ** 2).sum(axis=1)
        order = np.lexsort((pi, sc))  # score first, then the lowest id
        out_ids[q] = pi[order[:k]]
        out_scores[q] = sc[order[:k]].astype(np.float32)
    return out_ids, out_scores, biggest


def write_truth(path, ids, scores):
    nq, k = ids.shape
    with open(path, "wb") as f:
        f.write(struct.pack("<II", nq, k))
        f.write(ids.astype("<u4").tobytes())
        f.write(scores.astype("<f4").tobytes())


def compare(ids, scores, truth_path):
    """(queries, same id set, same order, largest score difference): scores are compared for the same id, so a swap of two ids with different
    scores is a difference, while the order of near ties may differ"""
    t_ids, t_scores, nq, k = vectors.read_truth(truth_path)
    if k != ids.shape[1] or nq < len(ids):
        raise ValueError(
            f"{truth_path} has {nq} queries x k={k}, the derived answers are {len(ids)} x k={ids.shape[1]}: the first N queries of a longer file can be compared, nothing else"
        )
    t_ids = np.frombuffer(t_ids, dtype=np.uint32).reshape(nq, k)[: len(ids)]
    t_scores = np.frombuffer(t_scores, dtype=np.float32).reshape(nq, k)[: len(ids)]
    nq = len(ids)
    same_set, dmax = 0, 0.0
    for q in range(nq):
        a, b = np.argsort(ids[q]), np.argsort(t_ids[q])
        if np.array_equal(ids[q][a], t_ids[q][b]):
            same_set += 1
            d = float(np.abs(scores[q][a] - t_scores[q][b]).max())
            dmax = max(dmax, d) if np.isfinite(d) else float("inf")
        else:
            dmax = float("inf")
    same_order = int((ids == t_ids).all(axis=1).sum())
    return nq, same_set, same_order, dmax


def main(argv=None):
    p = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    p.add_argument("base", type=Path)
    p.add_argument("queries", type=Path)
    p.add_argument("out", type=Path)
    p.add_argument("--rows", type=int, required=True)
    p.add_argument("--k", type=int, default=100)
    p.add_argument("--metric", choices=["ip", "l2"], default="ip")
    p.add_argument("--queries-limit", type=int, default=None, help="only the first N queries (tests)")
    p.add_argument("--check", type=Path, help="a published ground truth file to compare with")
    a = p.parse_args(argv)
    count, dim = vectors.header(a.base)
    have = vectors.rows_in_file(a.base)
    if a.rows > have:
        p.error(f"{a.base} holds {have} rows, {a.rows} asked")
    base = np.memmap(a.base, dtype="<f4", mode="r", offset=8, shape=(have, dim))
    nq, qdim = vectors.header(a.queries)
    if a.queries.stat().st_size != 8 + nq * qdim * 4:
        p.error(
            f"{a.queries} is not whole: its header says {nq} queries x {qdim}, the size is {a.queries.stat().st_size} bytes (a query file is never a prefix)"
        )
    if qdim != dim:
        p.error(f"the queries have {qdim} dimensions, the base {dim}")
    for other in [a.base, a.queries] + ([a.check] if a.check else []):
        if a.out.exists() and other.exists() and a.out.resolve() == other.resolve():
            p.error(f"the output {a.out} is the input {other}: give another path")
    q = np.array(np.memmap(a.queries, dtype="<f4", mode="r", offset=8, shape=(nq, qdim)))
    if a.queries_limit:
        q = q[: a.queries_limit]
    ids, scores, biggest = derive(base, q, a.rows, a.k, a.metric)
    write_truth(a.out, ids, scores)
    print(f"derived {len(q)} queries x k={a.k} over {a.rows} rows, metric {a.metric}, largest pool {biggest}")
    if a.check:
        try:
            nq_c, same_set, same_order, dmax = compare(ids, scores, a.check)
        except ValueError as e:
            print(f"MISMATCH: {e}", file=sys.stderr)
            return 3
        n = len(q)
        print(
            f"check against {a.check.name}: {n} queries, same id set {same_set}, same order {same_order}, largest score difference {dmax:.3e}"
        )
        if same_set != n or not np.isfinite(dmax) or dmax > 1e-3:
            print(
                "MISMATCH: every query must have the published id set (order may differ in near ties) and scores within 1e-3",
                file=sys.stderr,
            )
            return 3
    return 0


if __name__ == "__main__":
    sys.exit(main())
