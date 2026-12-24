"""How many rows make the mean good enough. usage: first_n.py OUT.tsv

The mean of the first N rows, against the mean of all 100,000, for rows in random order (`random`) and for rows that all come from one topic
(`one-topic`, up to the size of that topic). 5 seeds."""

import sys

import numpy as np

from coding import decode, mean_of, scores, top
from data import N_NEW, pool, clusters

SIZES = [1, 10, 30, 100, 300, 1000, 3000, 10_000, 100_000]


def main():
    with open(sys.argv[1], "w") as f:
        f.write("set\tfirst_rows_from\tseed\tn\terror\trecall\n")
        for name in ("wiki", "caselaw", "dbpedia", "sift"):
            metric = "l2" if name == "sift" else "cos"
            p = pool(name)
            for seed in range(1, 6):
                rng = np.random.default_rng(seed)
                order = rng.permutation(len(p))
                q = p[order[:N_NEW]]
                x = p[order[N_NEW : N_NEW + 100_000]]
                truth = [set(t) for t in top(scores(q, x, metric), 10)]

                def line(source, n, mean):
                    r = decode(x, mean)
                    found = top(scores(q, r, metric), 10)
                    rec = np.mean([len(truth[i] & set(found[i])) / 10 for i in range(len(q))])
                    f.write(f"{name}\t{source}\t{seed}\t{n}\t{((r - x) ** 2).sum(1).mean():.4e}\t{rec:.4f}\n")
                    f.flush()

                line("random", 0, None)  # no mean
                for n in SIZES:
                    line("random", min(n, len(x)), mean_of(x[:n]))
                if name != "sift":
                    lab, _ = clusters(name, 1)
                    topic = rng.permutation(np.flatnonzero(lab == rng.integers(20)))
                    for n in SIZES[:-1]:
                        if n <= len(topic):
                            line("one-topic", n, mean_of(p[topic[:n]]))
                print(name, seed, flush=True)


if __name__ == "__main__":
    main()
