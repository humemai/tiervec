"""The SQ8 coding of rust/src/build.rs (`quantize`) and sq8mean.rs (`quantize_about`), vectorised, and the scores of a scan over codes."""

import numpy as np


def decode(x, mean=None, block=20_000):
    """what a row is after coding: base + delta * code, plus the mean that was subtracted"""
    out = np.empty_like(x, dtype="f4")
    for s in range(0, len(x), block):
        v = x[s : s + block]
        if mean is not None:
            v = v - mean
        lo = v.min(1, keepdims=True)
        delta = (v.max(1, keepdims=True) - lo) / np.float32(255)
        delta[~(delta > 0)] = 1
        code = np.clip(np.floor((v - lo) / delta + np.float32(0.5)), 0, 255) - 128
        r = lo + np.float32(128) * delta + delta * code
        out[s : s + block] = r if mean is None else r + mean
    return out


def mean_of(x):
    return x.mean(0, dtype="f8").astype("f4")


def scores(q, r, metric):
    """larger is nearer: the dot with the decoded row (cosine), or minus the squared distance to it (L2)"""
    s = q @ r.T
    if metric == "l2":
        s = 2 * s - (r * r).sum(1)
    return s


def top(s, k):
    # a few queries at a time: argpartition makes eight bytes of index per score
    return np.concatenate([np.argpartition(-s[a : a + 50], k - 1, axis=1)[:, :k].copy() for a in range(0, len(s), 50)])
