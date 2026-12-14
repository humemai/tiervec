## 1-bit code screen, dim 384, rows 100000, seed 2

| Arm | Bar | Target | Value | Bound | Holds |
|---|---|---|---|---|---|
| `sq8-only` | 1 reach | 0.95 | ef 60 | an ef of the grid | yes |
| `sq8-only` | 2 code distances over sq8 | 0.95 | 1.0682 | at most 1.5 | yes |
| `sq8-only` | 1 reach | 0.99 | ef 280 | an ef of the grid | yes |
| `sq8-only` | 2 code distances over sq8 | 0.99 | 1.3786 | at most 1.5 | yes |
| `rabitq` | 1 reach | 0.99 | ef 280 | an ef of the grid | yes |
| `rabitq` | 2 bytes over sq8 | - | 0.3701 | at most 0.5 | yes |
| `rabitq` | 3 fp32 reads over sq8 | 0.95 | 1.5440 | at most 3.0 | yes |
| `rabitq` | 4 fp32 reads over fp32 | 0.95 | 0.0715 | at most 0.25 | yes |
| `rabitq` | 5 code distances over sq8 | 0.95 | 1.4134 | at most 3.0 | yes |
| `rabitq` | 3 fp32 reads over sq8 | 0.99 | 1.1940 | at most 3.0 | yes |
| `rabitq` | 4 fp32 reads over fp32 | 0.99 | 0.0803 | at most 0.25 | yes |
| `rabitq` | 5 code distances over sq8 | 0.99 | 1.1956 | at most 3.0 | yes |
| `rabitq` | 6 recall of rabitq-a minus rabitq on outsideA at ef 80 | 0.95 | 0.00261 | at least -0.01 | yes |
| `rabitq` | 6 recall of rabitq-a minus rabitq on outsideA at ef 200 | 0.99 | -0.00152 | at least -0.01 | yes |
| `rabitq` | 6 recall of rabitq-one minus rabitq on outsideOne at ef 60 | 0.95 | -0.00895 | at least -0.01 | yes |
| `rabitq` | 6 recall of rabitq-one minus rabitq on outsideOne at ef 200 | 0.99 | -0.00022 | at least -0.01 | yes |
| `rabitq-bound` | 1 reach | 0.99 | ef 400 | an ef of the grid | yes |
| `rabitq-bound` | 2 bytes over sq8 | - | 0.3701 | at most 0.5 | yes |
| `rabitq-bound` | 3 fp32 reads over sq8 | 0.95 | 1.3265 | at most 3.0 | yes |
| `rabitq-bound` | 4 fp32 reads over fp32 | 0.95 | 0.0615 | at most 0.25 | yes |
| `rabitq-bound` | 5 code distances over sq8 | 0.95 | 1.4435 | at most 3.0 | yes |
| `rabitq-bound` | 3 fp32 reads over sq8 | 0.99 | 0.4816 | at most 3.0 | yes |
| `rabitq-bound` | 4 fp32 reads over fp32 | 0.99 | 0.0324 | at most 0.25 | yes |
| `rabitq-bound` | 5 code distances over sq8 | 0.99 | 1.5101 | at most 3.0 | yes |
| `rabitq-bound` | 6 recall of rabitq-bound-a minus rabitq-bound on outsideA at ef 80 | 0.95 | 0.00326 | at least -0.01 | yes |
| `rabitq-bound` | 6 recall of rabitq-bound-a minus rabitq-bound on outsideA at ef 280 | 0.99 | 0.00065 | at least -0.01 | yes |
| `rabitq-bound` | 6 recall of rabitq-bound-one minus rabitq-bound on outsideOne at ef 60 | 0.95 | -0.00839 | at least -0.01 | yes |
| `rabitq-bound` | 6 recall of rabitq-bound-one minus rabitq-bound on outsideOne at ef 280 | 0.99 | 0.00067 | at least -0.01 | yes |
