# Quantization screen q4, dim 768, rows 100000, seed 2

Error of the code distance as a share of the spread of the exact distance: sq8 0.0032, q4 0.0411.

## S35, 4-bit codes, static graph, dim 768, rows 100000, seed 2

| Arm | Bar | Target | Value | Bound | Holds |
|---|---|---|---|---|---|
| `q4` | 1 reach | 0.95 | ef 60 | at an ef of the grid | yes |
| `q4` | 2 code distances over sq8 | 0.95 | 1.0042 | at most 1.5 | yes |
| `q4` | 1 reach | 0.99 | ef 140 | at an ef of the grid | yes |
| `q4` | 2 code distances over sq8 | 0.99 | 1.0006 | at most 1.5 | yes |
| `q4` | 3 code bytes over sq8 | - | 0.5026 | at most 0.55 | yes |
| `q4-only` | 1 reach | 0.95 | ef 140 | at an ef of the grid | yes |
| `q4-only` | 2 code distances over sq8-only | 0.95 | 2.1980 | at most 1.5 | no |
| `q4-only` | 1 reach | 0.99 | not reached | at an ef of the grid | no |
| `q4-only` | 2 code distances over sq8-only | 0.99 | not reached | at most 1.5 | no |
| `q4-only` | 3 code bytes over sq8 | - | 0.5026 | at most 0.55 | yes |

## S35, 4-bit codes after 3 rounds of updates and merges, kind same, dim 768, rows 100000, seed 2

| Arm | Bar | Target | Value | Bound | Holds |
|---|---|---|---|---|---|
| `q4-stale` | 4 reach after churn | 0.95 | ef 80 | at an ef of the grid | yes |
| `q4-stale` | 5 code distances over sq8 after churn | 0.95 | 1.0452 | at most 1.5 | yes |
| `q4-stale` | 4 reach after churn | 0.99 | ef 160 | at an ef of the grid | yes |
| `q4-stale` | 5 code distances over sq8 after churn | 0.99 | 1.0060 | at most 1.5 | yes |
| `q4-stale-only` | 4 reach after churn | 0.95 | ef 160 | at an ef of the grid | yes |
| `q4-stale-only` | 5 code distances over sq8-only after churn | 0.95 | 2.7657 | at most 1.5 | no |
| `q4-stale-only` | 4 reach after churn | 0.99 | not reached | at an ef of the grid | no |
| `q4-stale-only` | 5 code distances over sq8-only after churn | 0.99 | not reached | at most 1.5 | no |
| `q4-refit` | 4 reach after churn | 0.95 | ef 80 | at an ef of the grid | yes |
| `q4-refit` | 5 code distances over sq8 after churn | 0.95 | 1.0171 | at most 1.5 | yes |
| `q4-refit` | 4 reach after churn | 0.99 | ef 160 | at an ef of the grid | yes |
| `q4-refit` | 5 code distances over sq8 after churn | 0.99 | 1.0059 | at most 1.5 | yes |
| `q4-refit-only` | 4 reach after churn | 0.95 | ef 160 | at an ef of the grid | yes |
| `q4-refit-only` | 5 code distances over sq8-only after churn | 0.95 | 2.7952 | at most 1.5 | no |
| `q4-refit-only` | 4 reach after churn | 0.99 | not reached | at an ef of the grid | no |
| `q4-refit-only` | 5 code distances over sq8-only after churn | 0.99 | not reached | at most 1.5 | no |

## S35, 4-bit codes after 3 rounds of updates and merges, kind shift, dim 768, rows 100000, seed 2

| Arm | Bar | Target | Value | Bound | Holds |
|---|---|---|---|---|---|
| `q4-stale` | 4 reach after churn | 0.95 | ef 40 | at an ef of the grid | yes |
| `q4-stale` | 5 code distances over sq8 after churn | 0.95 | 0.9984 | at most 1.5 | yes |
| `q4-stale` | 4 reach after churn | 0.99 | ef 160 | at an ef of the grid | yes |
| `q4-stale` | 5 code distances over sq8 after churn | 0.99 | 1.0271 | at most 1.5 | yes |
| `q4-stale-only` | 4 reach after churn | 0.95 | ef 160 | at an ef of the grid | yes |
| `q4-stale-only` | 5 code distances over sq8-only after churn | 0.95 | 2.7117 | at most 1.5 | no |
| `q4-stale-only` | 4 reach after churn | 0.99 | not reached | at an ef of the grid | no |
| `q4-stale-only` | 5 code distances over sq8-only after churn | 0.99 | not reached | at most 1.5 | no |
| `q4-refit` | 4 reach after churn | 0.95 | ef 40 | at an ef of the grid | yes |
| `q4-refit` | 5 code distances over sq8 after churn | 0.95 | 0.9936 | at most 1.5 | yes |
| `q4-refit` | 4 reach after churn | 0.99 | ef 160 | at an ef of the grid | yes |
| `q4-refit` | 5 code distances over sq8 after churn | 0.99 | 1.0212 | at most 1.5 | yes |
| `q4-refit-only` | 4 reach after churn | 0.95 | ef 160 | at an ef of the grid | yes |
| `q4-refit-only` | 5 code distances over sq8-only after churn | 0.95 | 2.7633 | at most 1.5 | no |
| `q4-refit-only` | 4 reach after churn | 0.99 | not reached | at an ef of the grid | no |
| `q4-refit-only` | 5 code distances over sq8-only after churn | 0.99 | not reached | at most 1.5 | no |
