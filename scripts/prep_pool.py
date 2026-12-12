#!/usr/bin/env python3
# /// script
# requires-python = ">=3.10"
# dependencies = ["numpy>=1.26", "pyarrow>=15"]
# ///
"""Make a pool of real vectors from parquet shards of an embedding set: the pool of screen S23 (issue #161) and of the compactor
comparison (#249, CompactorMerges --data, which reads pool.f32 and meta.properties only).

usage: prep_pool.py SHARDS_DIR OUT_DIR --revision REV

Of every embedding the first --dim coordinates are kept and scaled to length 1. A vector that is bit for bit equal to an earlier one is
dropped. The rest are clustered into --clusters clusters by spherical k-means (k-means++ start on a sample, then Lloyd on every vector until
no label changes or --iterations is reached). OUT_DIR gets pool.f32 (little endian float32), cluster.u8 (one label per vector), centres.f32,
and meta.properties.
"""

from __future__ import annotations

import argparse
import hashlib
from pathlib import Path

import numpy as np
import pyarrow.parquet as pq

COLUMN = "text-embedding-3-large-1536-embedding"


def unit(m: np.ndarray) -> np.ndarray:
    return m / np.linalg.norm(m, axis=1, keepdims=True)


def assign(x: np.ndarray, centres: np.ndarray) -> np.ndarray:
    """The centre with the largest dot product, in float64, in blocks."""
    c = centres.astype(np.float64)
    return np.concatenate(
        [np.argmax(x[s : s + 50_000].astype(np.float64) @ c.T, axis=1) for s in range(0, len(x), 50_000)]
    )


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("src", type=Path)
    ap.add_argument("out", type=Path)
    ap.add_argument("--revision", required=True)
    ap.add_argument("--dim", type=int, default=768)
    ap.add_argument("--clusters", type=int, default=8)
    ap.add_argument("--iterations", type=int, default=100)
    ap.add_argument("--seed", type=int, default=42)
    args = ap.parse_args()

    shards = sorted(args.src.glob("*.parquet"))
    if not shards:
        raise SystemExit(f"no *.parquet file in {args.src}")
    seen: set[bytes] = set()
    parts, read = [], 0
    for shard in shards:
        for batch in pq.ParquetFile(shard).iter_batches(batch_size=4096, columns=[COLUMN]):
            column = batch.column(0)
            m = np.asarray(column.flatten().to_numpy(zero_copy_only=False), dtype=np.float64).reshape(len(column), -1)
            m = unit(m[:, : args.dim]).astype("<f4")
            read += len(m)
            keep = []
            for i, row in enumerate(m):
                key = hashlib.blake2b(row.tobytes(), digest_size=16).digest()
                if key not in seen:
                    seen.add(key)
                    keep.append(i)
            parts.append(m[keep])
        print(f"{shard.name}: {read} rows read", flush=True)
    x = np.concatenate(parts)
    del parts

    rng = np.random.default_rng(args.seed)
    sample = x[rng.choice(len(x), size=min(50_000, len(x)), replace=False)].astype(np.float64)
    centres = [sample[rng.integers(len(sample))]]
    for _ in range(args.clusters - 1):
        far = np.maximum(
            0.0, 1.0 - np.max(sample @ np.asarray(centres).T, axis=1)
        )  # half the squared distance to the nearest centre
        centres.append(sample[rng.choice(len(sample), p=far / far.sum())])
    c = unit(np.asarray(centres)).astype("<f4")
    labels = assign(x, c)
    rounds, changed = 0, len(x)
    while rounds < args.iterations and changed > 0:
        sums = np.zeros((args.clusters, args.dim))
        for k in range(args.clusters):
            mine = x[labels == k]
            if len(mine) == 0:
                raise SystemExit(f"cluster {k} is empty")
            sums[k] = mine.sum(axis=0, dtype=np.float64)
        c = unit(sums).astype("<f4")
        new = assign(x, c)
        changed = int((new != labels).sum())
        labels = new
        rounds += 1
    sizes = np.bincount(labels, minlength=args.clusters)

    args.out.mkdir(parents=True, exist_ok=True)
    x.tofile(args.out / "pool.f32")
    labels.astype(np.uint8).tofile(args.out / "cluster.u8")
    c.tofile(args.out / "centres.f32")
    digest = hashlib.sha256((args.out / "pool.f32").read_bytes()).hexdigest()
    meta = {
        "count": len(x),
        "dim": args.dim,
        "clusters": args.clusters,
        "source": "Qdrant/dbpedia-entities-openai3-text-embedding-3-large-1536-1M",
        "revision": args.revision,
        "shards": len(shards),
        "rowsRead": read,
        "duplicatesDropped": read - len(x),
        "kmeansSeed": args.seed,
        "kmeansRounds": rounds,
        "labelsChangedInTheLastRound": changed,
        "clusterSizes": ",".join(map(str, sizes)),
        "poolSha256": digest,
    }
    (args.out / "meta.properties").write_text("".join(f"{k}={v}\n" for k, v in meta.items()))
    print("".join(f"{k}={v}\n" for k, v in meta.items()), end="")


if __name__ == "__main__":
    main()
