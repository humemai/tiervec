"""A pool of real vectors for the churn runbooks (humemai/tiervec#632), from a `.bin` file of the vector data sets (8 header bytes: int32 rows,
int32 dimension, then little-endian float32 rows): the first --rows rows, each scaled to length 1 (cosine), bit-for-bit duplicates dropped, then
8 clusters by spherical k-means (k-means++ start on a sample, Lloyd on every vector until no label changes or --iterations). OUT gets pool.f32,
cluster.u8, centres.f32 and meta.properties, the layout that `AgentMemoryTimed --pool` (RealPool) reads. Same method as scripts/prep_pool.py,
which reads parquet shards instead. Usage: uv run --no-project --with numpy python -I prep_pool_bin.py SRC.bin OUT --rows N"""

import argparse
import hashlib
from pathlib import Path

import numpy as np


def unit(m):
    return m / np.linalg.norm(m, axis=1, keepdims=True)


def assign(x, centres):
    c = centres.astype(np.float32)
    return np.concatenate([np.argmax(x[s : s + 50_000] @ c.T, axis=1) for s in range(0, len(x), 50_000)])


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("src", type=Path)
    ap.add_argument("out", type=Path)
    ap.add_argument("--rows", type=int, required=True)
    ap.add_argument("--clusters", type=int, default=8)
    ap.add_argument("--iterations", type=int, default=100)
    ap.add_argument("--seed", type=int, default=42)
    a = ap.parse_args()
    with open(a.src, "rb") as f:
        n, dim = np.frombuffer(f.read(8), dtype="<i4")
        raw = np.fromfile(f, dtype="<f4", count=a.rows * int(dim)).reshape(-1, int(dim))
    if len(raw) < a.rows:
        raise SystemExit(f"{a.src} has {len(raw)} rows, --rows asks for {a.rows}")
    x = np.empty_like(raw)
    for s in range(0, len(raw), 100_000):
        x[s : s + 100_000] = unit(raw[s : s + 100_000].astype(np.float64)).astype("<f4")
    del raw
    seen, keep = set(), []
    for i in range(len(x)):
        k = hashlib.blake2b(x[i].tobytes(), digest_size=16).digest()
        if k not in seen:
            seen.add(k)
            keep.append(i)
    read = len(x)
    if len(keep) < read:
        x = x[keep]
    rng = np.random.default_rng(a.seed)
    sample = x[rng.choice(len(x), size=min(50_000, len(x)), replace=False)].astype(np.float64)
    centres = [sample[rng.integers(len(sample))]]
    for _ in range(a.clusters - 1):
        far = np.maximum(0.0, 1.0 - np.max(sample @ np.asarray(centres).T, axis=1))
        centres.append(sample[rng.choice(len(sample), p=far / far.sum())])
    c = unit(np.asarray(centres)).astype("<f4")
    labels = assign(x, c)
    rounds, changed = 0, len(x)
    while rounds < a.iterations and changed > 0:
        sums = np.zeros((a.clusters, int(dim)))
        for k in range(a.clusters):
            mine = x[labels == k]
            if len(mine) == 0:
                raise SystemExit(f"cluster {k} is empty")
            sums[k] = mine.sum(axis=0, dtype=np.float64)
        c = unit(sums).astype("<f4")
        new = assign(x, c)
        changed = int((new != labels).sum())
        labels = new
        rounds += 1
    a.out.mkdir(parents=True, exist_ok=True)
    x.tofile(a.out / "pool.f32")
    labels.astype(np.uint8).tofile(a.out / "cluster.u8")
    c.tofile(a.out / "centres.f32")
    h = hashlib.sha256()
    with open(a.out / "pool.f32", "rb") as f:
        for blk in iter(lambda: f.read(1 << 24), b""):
            h.update(blk)
    meta = {
        "count": len(x),
        "dim": int(dim),
        "clusters": a.clusters,
        "source": a.src.name,
        "rowsRead": read,
        "duplicatesDropped": read - len(x),
        "kmeansSeed": a.seed,
        "kmeansRounds": rounds,
        "clusterSizes": ",".join(map(str, np.bincount(labels, minlength=a.clusters))),
        "poolSha256": h.hexdigest(),
    }
    (a.out / "meta.properties").write_text("".join(f"{k}={v}\n" for k, v in meta.items()))
    print("".join(f"{k}={v}\n" for k, v in meta.items()), end="")


if __name__ == "__main__":
    main()
