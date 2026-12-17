# Construction precision screen, 100000 rows, dim 1536, seed 2

| Arm | Bar | Value | Bound | Holds |
|---|---|---|---|---|
| `fp16` | 1 largest recall@10 deficit to fp32 over the grid | 0.0001 | at most 0.005 | true |
| `fp16` | 2 build time over fp32 | 4.57 | at most 2.00 | false |
| `fp16` | 3 bytes per vector that construction reads, over fp32 | 0.500 | at most 0.51 | true |
| `sq8` | 1 largest recall@10 deficit to fp32 over the grid | 0.0028 | at most 0.005 | true |
| `sq8` | 2 build time over fp32 | 2.03 | at most 2.00 | false |
| `sq8` | 3 bytes per vector that construction reads, over fp32 | 0.252 | at most 0.30 | true |

Reported, not judged: the first `ef` that reaches recall 0.95 and 0.99 (`-1`: not reached) and the heap.

| Arm | ef at 0.95 | ef at 0.99 | build s | heap after build | heap peak during build |
|---|---|---|---|---|---|
| `fp32` | 60 | 200 | 247.48 | 1186501752 | 2595725312 |
| `fp16` | 60 | 200 | 1132.14 | 1496322608 | 3214513152 |
| `sq8` | 60 | 200 | 502.48 | 1187311400 | 2562390040 |
