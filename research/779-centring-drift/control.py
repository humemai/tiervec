"""The control: the static rows and queries of research/779-sq8-mean (first 100,000 rows, 500 queries of the query file). usage: control.py OUT.tsv

Stops with exit 1 if the coding error without and with the mean is not the one published there."""

import sys

import numpy as np

from coding import decode, mean_of, scores, top
from data import VECTORS, bigann, unit

SETS = {
    "wiki-cohere-768": (
        "wiki-cohere-768/wikipedia_base_prefix1M.bin",
        "wiki-cohere-768/wikipedia_query.bin",
        3.990e-04,
        1.778e-05,
    ),
    "caselaw-1536": (
        "caselaw-1536/caselaw_base_prefix1M.bin",
        "caselaw-1536/caselaw_query_embeddings.bin",
        9.187e-05,
        2.928e-05,
    ),
}

bad = 0
with open(sys.argv[1], "w") as f:
    f.write("set\trule\terror\tpublished_error\trecall_dot_score\trecall_l2_score\n")
    for name, (base, query, *published) in SETS.items():
        x, q = unit(bigann(VECTORS / base, 100_000)), unit(bigann(VECTORS / query, 500))
        truth = [set(t) for t in top(q @ x.T, 10)]
        for rule, mean, want in zip(("off", "fresh"), (None, mean_of(x)), published):
            r = decode(x, mean)
            err = ((r - x) ** 2).sum(1).mean()
            rec = [
                np.mean([len(truth[i] & set(t)) / 10 for i, t in enumerate(top(scores(q, r, m), 10))])
                for m in ("cos", "l2")
            ]
            f.write(f"{name}\t{rule}\t{err:.3e}\t{want:.3e}\t{rec[0]:.4f}\t{rec[1]:.4f}\n")
            bad += abs(err / want - 1) > 0.01
sys.exit(1 if bad else 0)
