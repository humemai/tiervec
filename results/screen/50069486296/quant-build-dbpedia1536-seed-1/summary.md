# Construction precision screen, 100000 rows, dim 1536, seed 1

| Arm | Bar | Value | Bound | Holds |
|---|---|---|---|---|
| `fp16` | 1 largest recall@10 deficit to fp32 over the grid | 0.0001 | at most 0.005 | true |
| `fp16` | 2 build time over fp32 | 2.78 | at most 2.00 | false |
| `fp16` | 3 bytes per vector that construction reads, over fp32 | 0.500 | at most 0.51 | true |
| `sq8` | 1 largest recall@10 deficit to fp32 over the grid | 0.0006 | at most 0.005 | true |
| `sq8` | 2 build time over fp32 | 1.98 | at most 2.00 | true |
| `sq8` | 3 bytes per vector that construction reads, over fp32 | 0.252 | at most 0.30 | true |

Reported, not judged: the first `ef` that reaches recall 0.95 and 0.99 (`-1`: not reached) and the heap.

| Arm | ef at 0.95 | ef at 0.99 | build s | heap after build | heap peak during build |
|---|---|---|---|---|---|
| `fp32` | 60 | 140 | 250.98 | 1187843120 | 2587646928 |
| `fp16` | 60 | 140 | 698.36 | 1501001920 | 3435952192 |
| `sq8` | 60 | 140 | 497.96 | 1187005024 | 2599911120 |
