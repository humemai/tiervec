# Construction precision screen, 100000 rows, dim 768, seed 3

| Arm | Bar | Value | Bound | Holds |
|---|---|---|---|---|
| `fp16` | 1 largest recall@10 deficit to fp32 over the grid | 0.0009 | at most 0.005 | true |
| `fp16` | 2 build time over fp32 | 3.22 | at most 2.00 | false |
| `fp16` | 3 bytes per vector that construction reads, over fp32 | 0.500 | at most 0.51 | true |
| `sq8` | 1 largest recall@10 deficit to fp32 over the grid | 0.0011 | at most 0.005 | true |
| `sq8` | 2 build time over fp32 | 1.97 | at most 2.00 | true |
| `sq8` | 3 bytes per vector that construction reads, over fp32 | 0.254 | at most 0.30 | true |

Reported, not judged: the first `ef` that reaches recall 0.95 and 0.99 (`-1`: not reached) and the heap.

| Arm | ef at 0.95 | ef at 0.99 | build s | heap after build | heap peak during build |
|---|---|---|---|---|---|
| `fp32` | 60 | 140 | 144.46 | 517879416 | 1448613808 |
| `fp16` | 60 | 140 | 465.73 | 676957552 | 1942715120 |
| `sq8` | 60 | 140 | 284.09 | 518395912 | 1447971888 |
