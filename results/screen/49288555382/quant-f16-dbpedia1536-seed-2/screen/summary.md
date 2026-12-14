# Quantization screen f16, dim 1536, rows 100000, seed 2

## S34, fp16 full copy, dim 1536, rows 100000, seed 2

| Arm | Bar | Target | Value | Bound | Holds |
|---|---|---|---|---|---|
| `sq8-f16` | 1 reach | 0.95 | ef 60 | at an ef of the grid when sq8 does | yes |
| `sq8-f16` | 2 code distances over sq8 | 0.95 | 1.0000 | at most 1.05 | yes |
| `sq8-f16` | 1 reach | 0.99 | ef 200 | at an ef of the grid when sq8 does | yes |
| `sq8-f16` | 2 code distances over sq8 | 0.99 | 1.0000 | at most 1.05 | yes |
| `sq8-f16` | 3 largest recall difference to sq8 over the grid | - | 0.00000 | at most 0.002 | yes |
| `sq8-f16` | 4 bytes of code and copy over sq8 | - | 0.6004 | at most 0.61 | yes |

Reported, not judged: `sq8-bf16`, see matched.tsv and curve.tsv.
