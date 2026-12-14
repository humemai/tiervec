## 1-bit code screen, dim 1024, rows 100000, seed 2

| Arm | Bar | Target | Value | Bound | Holds |
|---|---|---|---|---|---|
| `sq8-only` | 1 reach | 0.95 | ef 20 | an ef of the grid | yes |
| `sq8-only` | 2 code distances over sq8 | 0.95 | 1.0187 | at most 1.5 | yes |
| `sq8-only` | 1 reach | 0.99 | ef 100 | an ef of the grid | yes |
| `sq8-only` | 2 code distances over sq8 | 0.99 | 1.5537 | at most 1.5 | no |
| `rabitq` | 1 reach | 0.99 | ef 60 | an ef of the grid | yes |
| `rabitq` | 2 bytes over sq8 | - | 0.2634 | at most 0.5 | yes |
| `rabitq` | 3 fp32 reads over sq8 | 0.95 | 1.3154 | at most 3.0 | yes |
| `rabitq` | 4 fp32 reads over fp32 | 0.95 | 0.0480 | at most 0.25 | yes |
| `rabitq` | 5 code distances over sq8 | 0.95 | 1.1988 | at most 3.0 | yes |
| `rabitq` | 3 fp32 reads over sq8 | 0.99 | 1.1150 | at most 3.0 | yes |
| `rabitq` | 4 fp32 reads over fp32 | 0.99 | 0.0604 | at most 0.25 | yes |
| `rabitq` | 5 code distances over sq8 | 0.99 | 1.0994 | at most 3.0 | yes |
| `rabitq` | 6 recall of rabitq-a minus rabitq on outsideA at ef 20 | 0.95 | 0.00837 | at least -0.01 | yes |
| `rabitq` | 6 recall of rabitq-a minus rabitq on outsideA at ef 60 | 0.99 | 0.00022 | at least -0.01 | yes |
| `rabitq` | 6 recall of rabitq-one minus rabitq on outsideOne at ef 20 | 0.95 | -0.00122 | at least -0.01 | yes |
| `rabitq` | 6 recall of rabitq-one minus rabitq on outsideOne at ef 60 | 0.99 | -0.00156 | at least -0.01 | yes |
| `rabitq-bound` | 1 reach | 0.99 | ef 60 | an ef of the grid | yes |
| `rabitq-bound` | 2 bytes over sq8 | - | 0.2634 | at most 0.5 | yes |
| `rabitq-bound` | 3 fp32 reads over sq8 | 0.95 | 1.1701 | at most 3.0 | yes |
| `rabitq-bound` | 4 fp32 reads over fp32 | 0.95 | 0.0427 | at most 0.25 | yes |
| `rabitq-bound` | 5 code distances over sq8 | 0.95 | 1.1994 | at most 3.0 | yes |
| `rabitq-bound` | 3 fp32 reads over sq8 | 0.99 | 0.5224 | at most 3.0 | yes |
| `rabitq-bound` | 4 fp32 reads over fp32 | 0.99 | 0.0283 | at most 0.25 | yes |
| `rabitq-bound` | 5 code distances over sq8 | 0.99 | 1.1548 | at most 3.0 | yes |
| `rabitq-bound` | 6 recall of rabitq-bound-a minus rabitq-bound on outsideA at ef 20 | 0.95 | 0.00837 | at least -0.01 | yes |
| `rabitq-bound` | 6 recall of rabitq-bound-a minus rabitq-bound on outsideA at ef 60 | 0.99 | 0.00066 | at least -0.01 | yes |
| `rabitq-bound` | 6 recall of rabitq-bound-one minus rabitq-bound on outsideOne at ef 30 | 0.95 | -0.00256 | at least -0.01 | yes |
| `rabitq-bound` | 6 recall of rabitq-bound-one minus rabitq-bound on outsideOne at ef 60 | 0.99 | -0.00122 | at least -0.01 | yes |
