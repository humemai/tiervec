# The five codings of issue #779, as an exact scan over the codes (no graph). Cosine: unit vectors, L2 on them.
# Usage: offline.py NAME BASE QUERY OUT.tsv. Files: u32 n, u32 d, then f32.
import sys
import numpy as np

N, Q, K, L = 100_000, 500, 10, 255


def read(path, n):
    h = np.fromfile(path, dtype="<u4", count=2)
    d = int(h[1])
    n = min(n, int(h[0]))
    return np.fromfile(path, dtype="<f4", count=n * d, offset=8).reshape(n, d)


def unit(a):
    return a / np.linalg.norm(a, axis=1, keepdims=True)


def per_vector(a):
    lo = a.min(1, keepdims=True)
    d = (a.max(1, keepdims=True) - lo) / L
    d[d == 0] = 1  # a row of one value decodes to itself
    return (lo + d * np.floor((a - lo) / d + 0.5)).astype("f4")


def main():
    name, base, query, out = sys.argv[1:5]
    x, q = unit(read(base, N)), unit(read(query, Q))
    dim = x.shape[1]

    def top(s):
        return np.argpartition(-s, K, axis=1)[:, :K]

    truth = [set(r) for r in top(q @ x.T)]

    def recall(r, qq):
        found = top(2 * (qq @ r.T) - (r * r).sum(1))
        return np.mean([len(truth[i] & set(found[i])) for i in range(len(q))]) / K

    rot = np.linalg.qr(np.random.default_rng(1).normal(size=(dim, dim)))[0].astype("f4")
    mean = x.mean(0)
    lo, hi = x[:20000].min(0), x[:20000].max(0)

    def per_dimension(a):
        return (lo + (hi - lo) / L * np.clip(np.floor((a - lo) / (hi - lo) * L + 0.5), 0, L)).astype("f4")

    arms = {
        "one range per vector (today)": (x, q, per_vector),
        "one range per dimension (20,000-row sample)": (x, q, per_dimension),
        "rotated, per vector": (x @ rot, q @ rot, per_vector),
        "mean subtracted, per vector": (x - mean, q - mean, per_vector),
        "mean subtracted and rotated, per vector": ((x - mean) @ rot, (q - mean) @ rot, per_vector),
    }
    with open(out, "w") as f:
        f.write("set\trows\tdim\tqueries\tcoding\terror\trecall_query_float\trecall_query_coded\n")
        for coding, (a, b, code) in arms.items():
            r = code(a)
            err = ((r - a) ** 2).sum(1).mean()
            f.write(
                f"{name}\t{len(x)}\t{dim}\t{len(q)}\t{coding}\t{err:.3e}\t{recall(r, b):.4f}\t{recall(r, code(b)):.4f}\n"
            )
            f.flush()

    # a merge that rebuilds a codes-only index decodes the rows and codes them again, with the mean of its own rows. Here each round draws
    # the mean from a random half of the rows (seeded), which is more drift than a merge of like data has
    rng = np.random.default_rng(2)
    with open(out.replace(".tsv", "-recode.tsv"), "w") as f:
        f.write("set\tcodings\terror\trecall_query_float\n")
        r = x
        for k in range(1, 9):
            half = rng.choice(len(x), len(x) // 2, replace=False)
            m = r[half].mean(0)
            r = per_vector(r - m) + m
            f.write(f"{name}\t{k}\t{((r - x) ** 2).sum(1).mean():.3e}\t{recall(r, q):.4f}\n")
            f.flush()

    # the same rounds about one kept mean, that of all rows, as a merge that rebuilds a codes-only index takes it from its largest input
    with open(out.replace(".tsv", "-recode-kept.tsv"), "w") as f:
        f.write("set\tcodings\terror\trecall_query_float\n")
        r = x
        for k in range(1, 9):
            r = per_vector(r - mean) + mean
            f.write(f"{name}\t{k}\t{((r - x) ** 2).sum(1).mean():.3e}\t{recall(r, q):.4f}\n")
            f.flush()


main()
