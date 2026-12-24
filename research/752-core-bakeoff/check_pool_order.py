"""Is the order of the pool file clustered, and does it drift? (tiervec#752, the `aging` workload)

  uv run --no-project --with numpy python -I check_pool_order.py <pool.bin> [<aging-pool.bin> <n> <rows>]

Part 1, on the first 200,000 rows of the pool file: the mean cosine between rows that are `gap` rows apart (against two random rows), and the
mean vector of ten windows spread over the file against the first window. Part 2 (with a derived pool file made by `bakeoff aging-pool`): the
best cosine of a row to half of the load, from the other half of the load and from the last `n` rows that the stream adds, for the original
order of the file and for the derived order. If the stream's arrival drifts, the second number falls well below the first.
"""
import os
import sys

import numpy as np


def load(p):
    d = int(np.fromfile(p, dtype=np.uint32, count=2)[1])
    rows = (os.path.getsize(p) - 8) // (4 * d)
    return np.memmap(p, dtype=np.float32, mode="r", offset=8, shape=(rows, d))


def unit(x):
    x = np.asarray(x)
    return x / np.linalg.norm(x, axis=1, keepdims=True)


def best_cos(a, b):
    return float((unit(a) @ unit(b).T).max(1).mean())


def main(argv):
    rng = np.random.default_rng(1)
    src = load(argv[1])
    X = unit(src[:200_000])
    print(f"rows in the file {len(src)}, dimension {src.shape[1]}")
    i, j = rng.integers(0, len(X), 100_000), rng.integers(0, len(X), 100_000)
    print(f"two random rows: mean cosine {(X[i] * X[j]).sum(1).mean():.3f}")
    for gap in (1, 10, 100, 1000, 10_000):
        a = rng.integers(0, len(X) - gap, 50_000)
        print(f"rows {gap} apart: mean cosine {(X[a] * X[a + gap]).sum(1).mean():.3f}")
    Y = unit(src[:: max(1, len(src) // 100_000)][:100_000])
    first = unit(Y[:10_000].mean(0, keepdims=True))
    for s in range(0, 100_000, 10_000):
        c = unit(Y[s : s + 10_000].mean(0, keepdims=True))
        print(f"window {s // 10_000} of 10 over the file: cosine of its mean vector to the first window's {(c * first).sum():.3f}")
    if len(argv) >= 5:
        der, n, m = load(argv[2]), int(argv[3]), int(argv[4])
        for name, pool in (("original order", src), ("derived order", der)):
            half_a, half_b, last = pool[: n // 2], pool[n // 2 : n], pool[m - n : m]
            sb = np.sort(rng.choice(len(half_b), 1000, replace=False))
            se = np.sort(rng.choice(len(last), 1000, replace=False))
            print(
                f"{name}: best cosine to {len(half_a)} rows of the load: from the rest of the load {best_cos(np.asarray(half_b)[sb], half_a):.3f},"
                f" from the last {n} rows added {best_cos(np.asarray(last)[se], half_a):.3f}"
            )


if __name__ == "__main__":
    if len(sys.argv) < 2:
        sys.exit(__doc__)
    main(sys.argv)
