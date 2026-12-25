# tiervec (Python)

Python binding of the Rust build of [tiervec](https://github.com/humemai/tiervec): a flat index, an IVF index, and a tiered index (a flat tail, graph segments, seal, merge, checkpoint). A directory that the last Java build (branch `java-final`) wrote opens here. Pre-release; not published.

```python
from tiervec import FlatIndex, TieredIndex

flat = FlatIndex(3, "l2")
flat.add(7, [1.0, 0.0, 0.0])
flat.search([1.0, 0.1, 0.0], k=1)  # [(7, -0.01...)]

with TieredIndex.create(3, "cosine") as tier:
    tier.add(1, [0.0, 1.0, 0.0])
    tier.seal_now()
    tier.checkpoint("index-dir")
    tier.await_idle(30)  # True when no seal or merge is due; `timeout` in seconds, the GIL is released
    tier.health()  # "ok", "degraded" or "failed"; also last_error(), await_capacity(timeout), maintain()
    tier.metrics()["tiervec.seals"]  # a dict of the counters and gauges by their Java names
```

A score is higher for a better match under every metric (`"cosine"`, `"dot"`, `"l2"`; the score of L2 is the negative squared distance). A vector is any sequence of floats or a buffer of `float32` (a NumPy row, an `array.array("f")`). A filter is a callable `id -> bool`. A tiered index runs its seals and merges on a worker thread of its own, started by `create` and `open` and stopped by `close`. `close` stops a seal or merge that is running instead of waiting for it to finish. Build a wheel with `uvx maturin build --release -m rust/py/Cargo.toml`.
