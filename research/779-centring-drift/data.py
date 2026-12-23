"""The scenarios: rows in arrival order and two query sets, from local embedding files (humemai/tiervec#779).

Each scenario returns a dict: rows (arrival order), first (rows of the first distribution), q_old, q_new (rows held out of the index, drawn
from the first and from the later distribution), metric. Under cosine every row is scaled to length 1, as the library does."""

import os
from functools import lru_cache
from pathlib import Path

import numpy as np

HOME = Path.home()
VECTORS = Path(os.environ.get("DRIFT_VECTORS", HOME / "build-scratch/mmdb-data/vectors"))
PREPARED = Path(os.environ.get("DRIFT_PREPARED", HOME / "build-scratch/tiervec72-sq8-20261211/data"))
N_OLD, N_NEW = 200, 300  # queries held out from each side
FIRST = 1000  # rows of the first distribution in a drift scenario


def unit(a):
    return (a / np.linalg.norm(a, axis=1, keepdims=True)).astype("f4")


def bigann(path, n):
    head = np.fromfile(path, dtype="<u4", count=2)
    return np.fromfile(path, dtype="<f4", count=n * int(head[1]), offset=8).reshape(n, int(head[1]))


@lru_cache(maxsize=1)
def pool(name):
    if name == "wiki":  # Cohere Wikipedia, 768 dimensions
        return unit(bigann(VECTORS / "wiki-cohere-768/wikipedia_base_prefix1M.bin", 200_000))
    if name == "caselaw":  # 1536 dimensions
        return unit(bigann(VECTORS / "caselaw-1536/caselaw_base_prefix1M.bin", 110_000))
    if name == "dbpedia":  # OpenAI text-embedding-3-large, first 768 coordinates
        return unit(np.fromfile(PREPARED / "dbpedia768-100k/vectors.f32", dtype="<f4").reshape(-1, 768))
    if (
        name == "sift"
    ):  # SIFT descriptors, 128 dimensions, scaled to length 1 as prepared, scored by L2 (the L2 path of the codes)
        return np.fromfile(PREPARED / "sift1m/vectors.f32", dtype="<f4", count=110_000 * 128).reshape(-1, 128)
    raise ValueError(name)


@lru_cache(maxsize=4)
def clusters(name, seed, k=20, iters=8):
    """spherical k-means: labels and unit centres"""
    x = pool(name)
    rng = np.random.default_rng(seed)
    c = x[rng.choice(len(x), k, replace=False)].copy()
    for _ in range(iters):
        lab = np.argmax(x @ c.T, 1)
        for j in range(k):
            if (lab == j).any():
                c[j] = x[lab == j].mean(0)
        c = unit(c)
    return np.argmax(x @ c.T, 1), c


def build(first_part, later_part, rng, total):
    """first_part and later_part are already shuffled; queries are the tail of each, never indexed"""
    first = min(FIRST, len(first_part) - N_OLD)
    later = min(total - first, len(later_part) - N_NEW)
    return dict(
        rows=np.concatenate([first_part[:first], later_part[:later]]),
        first=first,
        q_old=first_part[-N_OLD:],
        q_new=later_part[-N_NEW:],
        metric="cos",
    )


def scenario(name, seed, total=100_000):
    rng = np.random.default_rng(1000 + seed)

    def shuffled(a):
        return a[rng.permutation(len(a))]

    kind, _, arg = name.partition(":")
    if kind == "static":  # one distribution in random order: the control
        x = shuffled(pool(arg))
        d = build(x[: FIRST + N_OLD], x[FIRST + N_OLD :], rng, total)
        d["metric"] = "l2" if arg == "sift" else "cos"
        return d
    if kind in ("topic-first", "topic-to-topic", "topic-sorted"):
        x = pool(arg)
        lab, c = clusters(arg, seed)
        size = np.bincount(lab, minlength=len(c))
        big = np.flatnonzero(size >= FIRST + N_OLD + 300)
        centre = unit(x.mean(0, keepdims=True))[0]
        # the topic farthest from the mean of everything
        a = big[np.argmin(c[big] @ centre)]
        if kind == "topic-first":
            return build(shuffled(x[lab == a]), shuffled(x[lab != a]), rng, total)
        if kind == "topic-to-topic":  # then only the topic farthest from the first
            others = big[big != a]
            b = others[np.argmin(c[others] @ c[a])]
            return build(shuffled(x[lab == a]), shuffled(x[lab == b]), rng, total)
        # topic-sorted: topics one after another, in the order of the first principal axis of their centres
        axis = np.linalg.svd(c - c.mean(0), full_matrices=False)[2][0]
        order = np.argsort(c @ axis)
        held = rng.permutation(len(x))[:N_NEW]
        keep = np.ones(len(x), bool)
        keep[held] = False
        ids = np.concatenate([rng.permutation(np.flatnonzero((lab == j) & keep)) for j in order])[:total]
        first_q = rng.permutation(ids[:5000])[:N_OLD]
        ids = ids[~np.isin(ids, first_q)]
        return dict(rows=x[ids], first=FIRST, q_old=x[first_q], q_new=x[held], metric="cos")
    if kind == "then":  # one embedding model, then another of the same dimension
        a, b = arg.split("+")
        return build(shuffled(pool(a))[: FIRST + N_OLD], shuffled(pool(b)), rng, total)
    if kind == "made-opposite":  # MADE: later rows are negated rows, so their mean is the opposite of the first mean
        x = shuffled(pool(arg))
        return build(x[: FIRST + N_OLD], -x[FIRST + N_OLD :], rng, total)
    if kind == "made-isotropic":  # MADE: later rows are random unit vectors, with no common part at all
        x = shuffled(pool(arg))
        g = unit(rng.standard_normal((total + N_NEW, x.shape[1])).astype("f4"))
        return build(x[: FIRST + N_OLD], g, rng, total)
    raise ValueError(name)
