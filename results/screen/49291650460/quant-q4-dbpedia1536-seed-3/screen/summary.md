# Quantization screen q4, dim 1536, rows 100000, seed 3

Error of the code distance as a share of the spread of the exact distance: sq8 0.0028, q4 0.0325.

## S35, 4-bit codes, static graph, dim 1536, rows 100000, seed 3

| Arm | Bar | Target | Value | Bound | Holds |
|---|---|---|---|---|---|
| `q4` | 1 reach | 0.95 | ef 60 | at an ef of the grid | yes |
| `q4` | 2 code distances over sq8 | 0.95 | 1.0075 | at most 1.5 | yes |
| `q4` | 1 reach | 0.99 | ef 200 | at an ef of the grid | yes |
| `q4` | 2 code distances over sq8 | 0.99 | 1.0376 | at most 1.5 | yes |
| `q4` | 3 code bytes over sq8 | - | 0.5013 | at most 0.55 | yes |
| `q4-only` | 1 reach | 0.95 | ef 100 | at an ef of the grid | yes |
| `q4-only` | 2 code distances over sq8-only | 0.95 | 1.5752 | at most 1.5 | no |
| `q4-only` | 1 reach | 0.99 | not reached | at an ef of the grid | no |
| `q4-only` | 2 code distances over sq8-only | 0.99 | not reached | at most 1.5 | no |
| `q4-only` | 3 code bytes over sq8 | - | 0.5013 | at most 0.55 | yes |

## S35, 4-bit codes after 3 rounds of updates and merges, kind same, dim 1536, rows 100000, seed 3

| Arm | Bar | Target | Value | Bound | Holds |
|---|---|---|---|---|---|
| `q4-stale` | 4 reach after churn | 0.95 | ef 40 | at an ef of the grid | yes |
| `q4-stale` | 5 code distances over sq8 after churn | 0.95 | 0.9855 | at most 1.5 | yes |
| `q4-stale` | 4 reach after churn | 0.99 | ef 160 | at an ef of the grid | yes |
| `q4-stale` | 5 code distances over sq8 after churn | 0.99 | 0.9808 | at most 1.5 | yes |
| `q4-stale-only` | 4 reach after churn | 0.95 | ef 80 | at an ef of the grid | yes |
| `q4-stale-only` | 5 code distances over sq8-only after churn | 0.95 | 1.4918 | at most 1.5 | yes |
| `q4-stale-only` | 4 reach after churn | 0.99 | not reached | at an ef of the grid | no |
| `q4-stale-only` | 5 code distances over sq8-only after churn | 0.99 | not reached | at most 1.5 | no |
| `q4-refit` | 4 reach after churn | 0.95 | ef 40 | at an ef of the grid | yes |
| `q4-refit` | 5 code distances over sq8 after churn | 0.95 | 0.9878 | at most 1.5 | yes |
| `q4-refit` | 4 reach after churn | 0.99 | ef 160 | at an ef of the grid | yes |
| `q4-refit` | 5 code distances over sq8 after churn | 0.99 | 0.9742 | at most 1.5 | yes |
| `q4-refit-only` | 4 reach after churn | 0.95 | ef 80 | at an ef of the grid | yes |
| `q4-refit-only` | 5 code distances over sq8-only after churn | 0.95 | 1.4938 | at most 1.5 | yes |
| `q4-refit-only` | 4 reach after churn | 0.99 | not reached | at an ef of the grid | no |
| `q4-refit-only` | 5 code distances over sq8-only after churn | 0.99 | not reached | at most 1.5 | no |

## S35, 4-bit codes after 3 rounds of updates and merges, kind shift, dim 1536, rows 100000, seed 3

| Arm | Bar | Target | Value | Bound | Holds |
|---|---|---|---|---|---|
| `q4-stale` | 4 reach after churn | 0.95 | ef 40 | at an ef of the grid | yes |
| `q4-stale` | 5 code distances over sq8 after churn | 0.95 | 0.9982 | at most 1.5 | yes |
| `q4-stale` | 4 reach after churn | 0.99 | ef 160 | at an ef of the grid | yes |
| `q4-stale` | 5 code distances over sq8 after churn | 0.99 | 0.9918 | at most 1.5 | yes |
| `q4-stale-only` | 4 reach after churn | 0.95 | ef 80 | at an ef of the grid | yes |
| `q4-stale-only` | 5 code distances over sq8-only after churn | 0.95 | 1.5337 | at most 1.5 | no |
| `q4-stale-only` | 4 reach after churn | 0.99 | not reached | at an ef of the grid | no |
| `q4-stale-only` | 5 code distances over sq8-only after churn | 0.99 | not reached | at most 1.5 | no |
| `q4-refit` | 4 reach after churn | 0.95 | ef 40 | at an ef of the grid | yes |
| `q4-refit` | 5 code distances over sq8 after churn | 0.95 | 0.9968 | at most 1.5 | yes |
| `q4-refit` | 4 reach after churn | 0.99 | ef 160 | at an ef of the grid | yes |
| `q4-refit` | 5 code distances over sq8 after churn | 0.99 | 0.9966 | at most 1.5 | yes |
| `q4-refit-only` | 4 reach after churn | 0.95 | ef 80 | at an ef of the grid | yes |
| `q4-refit-only` | 5 code distances over sq8-only after churn | 0.95 | 1.5597 | at most 1.5 | no |
| `q4-refit-only` | 4 reach after churn | 0.99 | not reached | at an ef of the grid | no |
| `q4-refit-only` | 5 code distances over sq8-only after churn | 0.99 | not reached | at most 1.5 | no |
