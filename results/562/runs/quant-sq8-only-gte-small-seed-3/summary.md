## 1-bit code screen, dim 384, rows 100000, seed 3

| Arm | Bar | Target | Value | Bound | Holds |
|---|---|---|---|---|---|
| `sq8-only` | 1 reach | 0.95 | not reached | an ef of the grid | no |
| `sq8-only` | 2 code distances over sq8 | 0.95 | not reached | at most 1.5 | no |
| `sq8-only` | 1 reach | 0.99 | not reached | an ef of the grid | no |
| `sq8-only` | 2 code distances over sq8 | 0.99 | not reached | at most 1.5 | no |
| `rabitq` | 1 reach | 0.99 | ef 140 | an ef of the grid | yes |
| `rabitq` | 2 bytes over sq8 | - | 0.3263 | at most 0.5 | yes |
| `rabitq` | 3 fp32 reads over sq8 | 0.95 | 2.4796 | at most 3.0 | yes |
| `rabitq` | 4 fp32 reads over fp32 | 0.95 | 0.1300 | at most 0.25 | yes |
| `rabitq` | 5 code distances over sq8 | 0.95 | 1.7675 | at most 3.0 | yes |
| `rabitq` | 3 fp32 reads over sq8 | 0.99 | 2.2545 | at most 3.0 | yes |
| `rabitq` | 4 fp32 reads over fp32 | 0.99 | 0.1749 | at most 0.25 | yes |
| `rabitq` | 5 code distances over sq8 | 0.99 | 1.7860 | at most 3.0 | yes |
| `rabitq` | 6 recall of rabitq-a minus rabitq on outsideA at ef 60 | 0.95 | 0.00433 | at least -0.01 | yes |
| `rabitq` | 6 recall of rabitq-a minus rabitq on outsideA at ef 100 | 0.99 | -0.00020 | at least -0.01 | yes |
| `rabitq` | 6 recall of rabitq-one minus rabitq on outsideOne at ef 60 | 0.95 | -0.01622 | at least -0.01 | no |
| `rabitq` | 6 recall of rabitq-one minus rabitq on outsideOne at ef 140 | 0.99 | -0.00389 | at least -0.01 | yes |
| `rabitq-bound` | 1 reach | 0.99 | ef 140 | an ef of the grid | yes |
| `rabitq-bound` | 2 bytes over sq8 | - | 0.3263 | at most 0.5 | yes |
| `rabitq-bound` | 3 fp32 reads over sq8 | 0.95 | 2.2836 | at most 3.0 | yes |
| `rabitq-bound` | 4 fp32 reads over fp32 | 0.95 | 0.1197 | at most 0.25 | yes |
| `rabitq-bound` | 5 code distances over sq8 | 0.95 | 1.7693 | at most 3.0 | yes |
| `rabitq-bound` | 3 fp32 reads over sq8 | 0.99 | 1.5290 | at most 3.0 | yes |
| `rabitq-bound` | 4 fp32 reads over fp32 | 0.99 | 0.1186 | at most 0.25 | yes |
| `rabitq-bound` | 5 code distances over sq8 | 0.99 | 1.8517 | at most 3.0 | yes |
| `rabitq-bound` | 6 recall of rabitq-bound-a minus rabitq-bound on outsideA at ef 60 | 0.95 | 0.00453 | at least -0.01 | yes |
| `rabitq-bound` | 6 recall of rabitq-bound-a minus rabitq-bound on outsideA at ef 140 | 0.99 | 0.00138 | at least -0.01 | yes |
| `rabitq-bound` | 6 recall of rabitq-bound-one minus rabitq-bound on outsideOne at ef 60 | 0.95 | -0.01611 | at least -0.01 | no |
| `rabitq-bound` | 6 recall of rabitq-bound-one minus rabitq-bound on outsideOne at ef 140 | 0.99 | -0.00311 | at least -0.01 | yes |
