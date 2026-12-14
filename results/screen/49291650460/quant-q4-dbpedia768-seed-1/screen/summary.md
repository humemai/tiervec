# Quantization screen q4, dim 768, rows 100000, seed 1

Error of the code distance as a share of the spread of the exact distance: sq8 0.0032, q4 0.0411.

## S35, 4-bit codes, static graph, dim 768, rows 100000, seed 1

| Arm | Bar | Target | Value | Bound | Holds |
|---|---|---|---|---|---|
| `q4` | 1 reach | 0.95 | ef 60 | at an ef of the grid | yes |
| `q4` | 2 code distances over sq8 | 0.95 | 1.0009 | at most 1.5 | yes |
| `q4` | 1 reach | 0.99 | ef 140 | at an ef of the grid | yes |
| `q4` | 2 code distances over sq8 | 0.99 | 1.0352 | at most 1.5 | yes |
| `q4` | 3 code bytes over sq8 | - | 0.5026 | at most 0.55 | yes |
| `q4-only` | 1 reach | 0.95 | ef 200 | at an ef of the grid | yes |
| `q4-only` | 2 code distances over sq8-only | 0.95 | 2.5449 | at most 1.5 | no |
| `q4-only` | 1 reach | 0.99 | not reached | at an ef of the grid | no |
| `q4-only` | 2 code distances over sq8-only | 0.99 | not reached | at most 1.5 | no |
| `q4-only` | 3 code bytes over sq8 | - | 0.5026 | at most 0.55 | yes |

## S35, 4-bit codes after 3 rounds of updates and merges, kind same, dim 768, rows 100000, seed 1

| Arm | Bar | Target | Value | Bound | Holds |
|---|---|---|---|---|---|
| `q4-stale` | 4 reach after churn | 0.95 | ef 40 | at an ef of the grid | yes |
| `q4-stale` | 5 code distances over sq8 after churn | 0.95 | 1.0018 | at most 1.5 | yes |
| `q4-stale` | 4 reach after churn | 0.99 | ef 160 | at an ef of the grid | yes |
| `q4-stale` | 5 code distances over sq8 after churn | 0.99 | 0.9865 | at most 1.5 | yes |
| `q4-stale-only` | 4 reach after churn | 0.95 | ef 320 | at an ef of the grid | yes |
| `q4-stale-only` | 5 code distances over sq8-only after churn | 0.95 | 3.1463 | at most 1.5 | no |
| `q4-stale-only` | 4 reach after churn | 0.99 | not reached | at an ef of the grid | no |
| `q4-stale-only` | 5 code distances over sq8-only after churn | 0.99 | not reached | at most 1.5 | no |
| `q4-refit` | 4 reach after churn | 0.95 | ef 40 | at an ef of the grid | yes |
| `q4-refit` | 5 code distances over sq8 after churn | 0.95 | 1.0052 | at most 1.5 | yes |
| `q4-refit` | 4 reach after churn | 0.99 | ef 160 | at an ef of the grid | yes |
| `q4-refit` | 5 code distances over sq8 after churn | 0.99 | 0.9916 | at most 1.5 | yes |
| `q4-refit-only` | 4 reach after churn | 0.95 | ef 160 | at an ef of the grid | yes |
| `q4-refit-only` | 5 code distances over sq8-only after churn | 0.95 | 2.8789 | at most 1.5 | no |
| `q4-refit-only` | 4 reach after churn | 0.99 | not reached | at an ef of the grid | no |
| `q4-refit-only` | 5 code distances over sq8-only after churn | 0.99 | not reached | at most 1.5 | no |

## S35, 4-bit codes after 3 rounds of updates and merges, kind shift, dim 768, rows 100000, seed 1

| Arm | Bar | Target | Value | Bound | Holds |
|---|---|---|---|---|---|
| `q4-stale` | 4 reach after churn | 0.95 | ef 40 | at an ef of the grid | yes |
| `q4-stale` | 5 code distances over sq8 after churn | 0.95 | 1.0050 | at most 1.5 | yes |
| `q4-stale` | 4 reach after churn | 0.99 | ef 160 | at an ef of the grid | yes |
| `q4-stale` | 5 code distances over sq8 after churn | 0.99 | 1.0150 | at most 1.5 | yes |
| `q4-stale-only` | 4 reach after churn | 0.95 | ef 160 | at an ef of the grid | yes |
| `q4-stale-only` | 5 code distances over sq8-only after churn | 0.95 | 2.9660 | at most 1.5 | no |
| `q4-stale-only` | 4 reach after churn | 0.99 | not reached | at an ef of the grid | no |
| `q4-stale-only` | 5 code distances over sq8-only after churn | 0.99 | not reached | at most 1.5 | no |
| `q4-refit` | 4 reach after churn | 0.95 | ef 40 | at an ef of the grid | yes |
| `q4-refit` | 5 code distances over sq8 after churn | 0.95 | 1.0062 | at most 1.5 | yes |
| `q4-refit` | 4 reach after churn | 0.99 | ef 160 | at an ef of the grid | yes |
| `q4-refit` | 5 code distances over sq8 after churn | 0.99 | 0.9924 | at most 1.5 | yes |
| `q4-refit-only` | 4 reach after churn | 0.95 | ef 160 | at an ef of the grid | yes |
| `q4-refit-only` | 5 code distances over sq8-only after churn | 0.95 | 2.5730 | at most 1.5 | no |
| `q4-refit-only` | 4 reach after churn | 0.99 | not reached | at an ef of the grid | no |
| `q4-refit-only` | 5 code distances over sq8-only after churn | 0.99 | not reached | at most 1.5 | no |
