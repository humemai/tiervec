## 1-bit code screen, dim 384, rows 100000, seed 3

| Arm | Bar | Target | Value | Bound | Holds |
|---|---|---|---|---|---|
| `sq8-only` | 1 reach | 0.95 | ef 60 | an ef of the grid | yes |
| `sq8-only` | 2 code distances over sq8 | 0.95 | 1.0609 | at most 1.5 | yes |
| `sq8-only` | 1 reach | 0.99 | ef 400 | an ef of the grid | yes |
| `sq8-only` | 2 code distances over sq8 | 0.99 | 1.5846 | at most 1.5 | no |
| `rabitq` | 1 reach | 0.99 | ef 280 | an ef of the grid | yes |
| `rabitq` | 2 bytes over sq8 | - | 0.3701 | at most 0.5 | yes |
| `rabitq` | 3 fp32 reads over sq8 | 0.95 | 1.6221 | at most 3.0 | yes |
| `rabitq` | 4 fp32 reads over fp32 | 0.95 | 0.0757 | at most 0.25 | yes |
| `rabitq` | 5 code distances over sq8 | 0.95 | 1.4591 | at most 3.0 | yes |
| `rabitq` | 3 fp32 reads over sq8 | 0.99 | 1.3119 | at most 3.0 | yes |
| `rabitq` | 4 fp32 reads over fp32 | 0.99 | 0.0863 | at most 0.25 | yes |
| `rabitq` | 5 code distances over sq8 | 0.99 | 1.2859 | at most 3.0 | yes |
| `rabitq` | 6 recall of rabitq-a minus rabitq on outsideA at ef 80 | 0.95 | -0.00177 | at least -0.01 | yes |
| `rabitq` | 6 recall of rabitq-a minus rabitq on outsideA at ef 280 | 0.99 | -0.00044 | at least -0.01 | yes |
| `rabitq` | 6 recall of rabitq-one minus rabitq on outsideOne at ef 60 | 0.95 | -0.00267 | at least -0.01 | yes |
| `rabitq` | 6 recall of rabitq-one minus rabitq on outsideOne at ef 200 | 0.99 | -0.00044 | at least -0.01 | yes |
| `rabitq-bound` | 1 reach | 0.99 | ef 400 | an ef of the grid | yes |
| `rabitq-bound` | 2 bytes over sq8 | - | 0.3701 | at most 0.5 | yes |
| `rabitq-bound` | 3 fp32 reads over sq8 | 0.95 | 1.3494 | at most 3.0 | yes |
| `rabitq-bound` | 4 fp32 reads over fp32 | 0.95 | 0.0630 | at most 0.25 | yes |
| `rabitq-bound` | 5 code distances over sq8 | 0.95 | 1.4785 | at most 3.0 | yes |
| `rabitq-bound` | 3 fp32 reads over sq8 | 0.99 | 0.5137 | at most 3.0 | yes |
| `rabitq-bound` | 4 fp32 reads over fp32 | 0.99 | 0.0338 | at most 0.25 | yes |
| `rabitq-bound` | 5 code distances over sq8 | 0.99 | 1.6031 | at most 3.0 | yes |
| `rabitq-bound` | 6 recall of rabitq-bound-a minus rabitq-bound on outsideA at ef 80 | 0.95 | -0.00155 | at least -0.01 | yes |
| `rabitq-bound` | 6 recall of rabitq-bound-a minus rabitq-bound on outsideA at ef 560 | 0.99 | 0.00022 | at least -0.01 | yes |
| `rabitq-bound` | 6 recall of rabitq-bound-one minus rabitq-bound on outsideOne at ef 80 | 0.95 | -0.00211 | at least -0.01 | yes |
| `rabitq-bound` | 6 recall of rabitq-bound-one minus rabitq-bound on outsideOne at ef 280 | 0.99 | -0.00089 | at least -0.01 | yes |
