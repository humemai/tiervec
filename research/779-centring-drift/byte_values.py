"""Rows of small integers: SIFT descriptors as published (byte values, L2), where one range per vector is close to lossless. usage:
byte_values.py OUT.tsv. 100,000 rows, 500 queries; the mean is that of all rows."""

import sys

import h5py
import numpy as np

from coding import decode, mean_of, scores, top
from data import VECTORS

with h5py.File(VECTORS / "sift1m/sift-128-euclidean.hdf5") as h:
    x = h["train"][:100_000].astype("f4")
    q = h["test"][:500].astype("f4")


def exact(q, x):
    return 2 * (q.astype("f8") @ x.T.astype("f8")) - (x.astype("f8") ** 2).sum(1)


truth = [set(t) for t in top(exact(q, x), 10)]
with open(sys.argv[1], "w") as f:
    f.write("rule\terror\trecall\n")
    for rule, mean in (("off", None), ("fresh", mean_of(x))):
        r = decode(x, mean)
        rec = np.mean([len(truth[i] & set(t)) / 10 for i, t in enumerate(top(scores(q, r, "l2"), 10))])
        f.write(f"{rule}\t{((r - x) ** 2).sum(1).mean():.4e}\t{rec:.4f}\n")
