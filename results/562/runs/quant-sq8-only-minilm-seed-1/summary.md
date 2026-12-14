## 1-bit code screen, dim 384, rows 100000, seed 1

| Arm | Bar | Target | Value | Bound | Holds |
|---|---|---|---|---|---|
| `sq8-only` | 1 reach | 0.95 | ef 60 | an ef of the grid | yes |
| `sq8-only` | 2 code distances over sq8 | 0.95 | 1.0535 | at most 1.5 | yes |
| `sq8-only` | 1 reach | 0.99 | ef 400 | an ef of the grid | yes |
| `sq8-only` | 2 code distances over sq8 | 0.99 | 1.8164 | at most 1.5 | no |
| `rabitq` | 1 reach | 0.99 | ef 280 | an ef of the grid | yes |
| `rabitq` | 2 bytes over sq8 | - | 0.3700 | at most 0.5 | yes |
| `rabitq` | 3 fp32 reads over sq8 | 0.95 | 1.5679 | at most 3.0 | yes |
| `rabitq` | 4 fp32 reads over fp32 | 0.95 | 0.0750 | at most 0.25 | yes |
| `rabitq` | 5 code distances over sq8 | 0.95 | 1.4368 | at most 3.0 | yes |
| `rabitq` | 3 fp32 reads over sq8 | 0.99 | 1.3294 | at most 3.0 | yes |
| `rabitq` | 4 fp32 reads over fp32 | 0.99 | 0.0896 | at most 0.25 | yes |
| `rabitq` | 5 code distances over sq8 | 0.99 | 1.3021 | at most 3.0 | yes |
| `rabitq` | 6 recall of rabitq-a minus rabitq on outsideA at ef 100 | 0.95 | -0.00148 | at least -0.01 | yes |
| `rabitq` | 6 recall of rabitq-a minus rabitq on outsideA at ef 400 | 0.99 | 0.00064 | at least -0.01 | yes |
| `rabitq` | 6 recall of rabitq-one minus rabitq on outsideOne at ef 80 | 0.95 | -0.00334 | at least -0.01 | yes |
| `rabitq` | 6 recall of rabitq-one minus rabitq on outsideOne at ef 280 | 0.99 | 0.00056 | at least -0.01 | yes |
| `rabitq-bound` | 1 reach | 0.99 | ef 400 | an ef of the grid | yes |
| `rabitq-bound` | 2 bytes over sq8 | - | 0.3700 | at most 0.5 | yes |
| `rabitq-bound` | 3 fp32 reads over sq8 | 0.95 | 1.2837 | at most 3.0 | yes |
| `rabitq-bound` | 4 fp32 reads over fp32 | 0.95 | 0.0614 | at most 0.25 | yes |
| `rabitq-bound` | 5 code distances over sq8 | 0.95 | 1.4530 | at most 3.0 | yes |
| `rabitq-bound` | 3 fp32 reads over sq8 | 0.99 | 0.4832 | at most 3.0 | yes |
| `rabitq-bound` | 4 fp32 reads over fp32 | 0.99 | 0.0326 | at most 0.25 | yes |
| `rabitq-bound` | 5 code distances over sq8 | 0.99 | 1.7871 | at most 3.0 | yes |
| `rabitq-bound` | 6 recall of rabitq-bound-a minus rabitq-bound on outsideA at ef 100 | 0.95 | -0.00233 | at least -0.01 | yes |
| `rabitq-bound` | 6 recall of rabitq-bound-a minus rabitq-bound on outsideA at ef 800 | 0.99 | 0.00021 | at least -0.01 | yes |
| `rabitq-bound` | 6 recall of rabitq-bound-one minus rabitq-bound on outsideOne at ef 80 | 0.95 | -0.00311 | at least -0.01 | yes |
| `rabitq-bound` | 6 recall of rabitq-bound-one minus rabitq-bound on outsideOne at ef 400 | 0.99 | 0.00022 | at least -0.01 | yes |
