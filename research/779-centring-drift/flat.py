"""Exact scan over the codes at growing sizes, for every rule about the mean. usage: flat.py OUT.tsv SCENARIO... (seeds 1,2,3)

Rules: off (no mean), fresh (the mean of the rows present), never (the mean of the first 1,000 rows, for ever), double (a new mean when the
rows have doubled since the last one, all rows coded again from their fp16 copy), seg2k and seg10k (one mean per segment of that many rows).
recall: top 10 by code score. rescored: the best 20 by code score, ranked again in fp32."""

import sys
from concurrent.futures import ThreadPoolExecutor

import numpy as np

from coding import decode, mean_of, scores, top
from data import FIRST, scenario

CHECKPOINTS = [1000, 1500, 1999, 3000, 3999, 6000, 7999, 12000, 15999, 24000, 31999, 48000, 63999, 80000, 100_000]
COLUMNS = "scenario seed rows rule error worse_rows recall_old recall_new rescored_old rescored_new".split()


def double_point(n):
    """the size at which the last mean was taken, from 1,000 by doubling"""
    p = FIRST
    while 2 * p <= n:
        p *= 2
    return min(p, n)


THREADS = ThreadPoolExecutor(3)
BLOCK = 5000  # rows decoded at a time, so that no decoded copy of all rows is ever held


def scan(q, x, metric, mean, source=None):
    """scores of the rows of x coded about mean, and the squared error of each row. source: the rows that are coded, when not x itself"""
    s = np.empty((len(q), len(x)), "f4")
    err = np.empty(len(x), "f4")

    def block(a):
        v = x[a : a + BLOCK] if source is None else source(x[a : a + BLOCK])
        r = decode(v, mean)
        s[:, a : a + len(r)] = scores(q, r, metric)
        err[a : a + len(r)] = ((r - x[a : a + BLOCK]) ** 2).sum(1)

    list(THREADS.map(block, range(0, len(x), BLOCK)))
    return s, err


def scan_segments(q, x, metric, size):
    s = np.empty((len(q), len(x)), "f4")
    err = np.empty(len(x), "f4")
    for a in range(0, len(x), size):
        part = x[a : a + size]
        s[:, a : a + len(part)], err[a : a + len(part)] = scan(q, part, metric, mean_of(part))
    return s, err


def as_fp16(v):
    return v.astype("f2").astype("f4")


def main():
    out, names = sys.argv[1], sys.argv[2:]
    with open(out, "w") as f:
        f.write("\t".join(COLUMNS) + "\n")
        for name in names:
            for seed in (1, 2, 3):
                run(f, name, seed)
                f.flush()
                print(name, seed, flush=True)


def run(f, name, seed):
    d = scenario(name, seed)
    x, metric = d["rows"], d["metric"]
    q = np.concatenate([d["q_old"], d["q_new"]])
    n_old = len(d["q_old"])
    # the arms whose codes do not change as rows arrive are scanned once
    fixed = {"off": scan(q, x, metric, None), "never": scan(q, x, metric, mean_of(x[:FIRST]))}
    sizes = {"seg2k": 2000, "seg10k": 10_000}
    for k, size in sizes.items():
        fixed[k] = scan_segments(q, x, metric, size)
    exact_all = scores(q, x, metric)
    points = [n for n in CHECKPOINTS if n < len(x)] + [len(x)]
    for n in points:
        exact = exact_all[:, :n]
        sets = [set(t) for t in top(exact, 10)]
        err_off = fixed["off"][1][:n]
        for rule in ["off", "fresh", "never", "double", *sizes]:
            if rule == "fresh":
                s, err = scan(q, x[:n], metric, mean_of(x[:n]))
            elif rule == "double":
                s, err = scan(q, x[:n], metric, mean_of(x[: double_point(n)]), as_fp16)
            else:
                s, err = fixed[rule][0][:, :n], fixed[rule][1][:n]
                # the last segment is not full yet: its mean is of the rows that it has
                if rule in sizes and n % sizes[rule]:
                    start = n // sizes[rule] * sizes[rule]
                    tail_s, tail_err = scan(q, x[start:n], metric, mean_of(x[start:n]))
                    s, err = np.concatenate([s[:, :start], tail_s], 1), np.concatenate([err[:start], tail_err])
            found = top(s, 10)
            cand = top(s, 20)
            again = np.take_along_axis(cand, top(np.take_along_axis(exact, cand, 1), 10), 1)
            rec = [np.array([len(sets[i] & set(a[i])) / 10 for i in range(len(q))]) for a in (found, again)]
            vals = [f"{err.mean():.4e}", f"{(err > err_off).mean():.4f}"]
            vals += [f"{part.mean():.4f}" for a in rec for part in (a[:n_old], a[n_old:])]
            f.write("\t".join([name, str(seed), str(n), rule, *vals]) + "\n")


if __name__ == "__main__":
    main()
