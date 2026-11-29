# /// script
# requires-python = ">=3.11"
# dependencies = ["numpy>=2"]
# ///
"""dbpedia768 for tv217m: the first 768 of 1536 dimensions, scaled to length 1. Rows: shards 0 and 1 of the 1M set (200,000); queries: the first 1,000 rows of shard 9."""
import sys
from pathlib import Path
import numpy as np

src, out = Path(sys.argv[1]), Path(sys.argv[2])
out.mkdir(parents=True, exist_ok=True)

def load(shard, rows=None):
    a = np.memmap(src / f"dbpedia-openai3-1536-1000000.shard{shard:04d}.f32", dtype="<f4", mode="r").reshape(-1, 1536)
    a = np.array(a[:rows, :768], dtype=np.float64)
    a /= np.linalg.norm(a, axis=1, keepdims=True)
    return a.astype("<f4")

v = np.concatenate([load(0), load(1)])
q = load(9, 1000)
v.tofile(out / "vectors.f32")
q.tofile(out / "queries.f32")
truth = np.empty((len(q), 10), dtype="<i4")
for i in range(0, len(q), 100):
    s = q[i:i + 100] @ v.T
    top = np.argpartition(-s, 10, axis=1)[:, :10]
    order = np.argsort(-np.take_along_axis(s, top, 1), axis=1, kind="stable")
    truth[i:i + 100] = np.take_along_axis(top, order, 1)
truth.tofile(out / "truth.i32")
dup = int((np.max(q[:100] @ v.T, axis=1) > 0.99999).sum())
(out / "meta.properties").write_text(f"format=1\ndim=768\ncount={len(v)}\nqueries={len(q)}\ntruth-k=10\nmetric=cosine\nnormalized=true\nsource=dbpedia-openai3-1536-1000000 shards 0,1 truncated to 768; queries shard 9\n")
print("rows", len(v), "queries", len(q), "of the first 100 queries found among the rows:", dup)
