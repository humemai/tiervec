## 1-bit code screen, dim 1024, rows 100000, seed 1

| Arm | Bar | Target | Value | Bound | Holds |
|---|---|---|---|---|---|
| `sq8-only` | 1 reach | 0.95 | ef 20 | an ef of the grid | yes |
| `sq8-only` | 2 code distances over sq8 | 0.95 | 1.0196 | at most 1.5 | yes |
| `sq8-only` | 1 reach | 0.99 | ef 80 | an ef of the grid | yes |
| `sq8-only` | 2 code distances over sq8 | 0.99 | 1.2957 | at most 1.5 | yes |
| `rabitq` | 1 reach | 0.99 | ef 60 | an ef of the grid | yes |
| `rabitq` | 2 bytes over sq8 | - | 0.2634 | at most 0.5 | yes |
| `rabitq` | 3 fp32 reads over sq8 | 0.95 | 1.2685 | at most 3.0 | yes |
| `rabitq` | 4 fp32 reads over fp32 | 0.95 | 0.0468 | at most 0.25 | yes |
| `rabitq` | 5 code distances over sq8 | 0.95 | 1.1706 | at most 3.0 | yes |
| `rabitq` | 3 fp32 reads over sq8 | 0.99 | 1.0604 | at most 3.0 | yes |
| `rabitq` | 4 fp32 reads over fp32 | 0.99 | 0.0604 | at most 0.25 | yes |
| `rabitq` | 5 code distances over sq8 | 0.99 | 1.0626 | at most 3.0 | yes |
| `rabitq` | 6 recall of rabitq-a minus rabitq on outsideA at ef 20 | 0.95 | 0.00208 | at least -0.01 | yes |
| `rabitq` | 6 recall of rabitq-a minus rabitq on outsideA at ef 60 | 0.99 | -0.00104 | at least -0.01 | yes |
| `rabitq` | 6 recall of rabitq-one minus rabitq on outsideOne at ef 20 | 0.95 | -0.01084 | at least -0.01 | no |
| `rabitq` | 6 recall of rabitq-one minus rabitq on outsideOne at ef 60 | 0.99 | -0.00077 | at least -0.01 | yes |
| `rabitq-bound` | 1 reach | 0.99 | ef 80 | an ef of the grid | yes |
| `rabitq-bound` | 2 bytes over sq8 | - | 0.2634 | at most 0.5 | yes |
| `rabitq-bound` | 3 fp32 reads over sq8 | 0.95 | 1.1286 | at most 3.0 | yes |
| `rabitq-bound` | 4 fp32 reads over fp32 | 0.95 | 0.0416 | at most 0.25 | yes |
| `rabitq-bound` | 5 code distances over sq8 | 0.95 | 1.1706 | at most 3.0 | yes |
| `rabitq-bound` | 3 fp32 reads over sq8 | 0.99 | 0.4539 | at most 3.0 | yes |
| `rabitq-bound` | 4 fp32 reads over fp32 | 0.99 | 0.0258 | at most 0.25 | yes |
| `rabitq-bound` | 5 code distances over sq8 | 0.99 | 1.1047 | at most 3.0 | yes |
| `rabitq-bound` | 6 recall of rabitq-bound-a minus rabitq-bound on outsideA at ef 20 | 0.95 | 0.00188 | at least -0.01 | yes |
| `rabitq-bound` | 6 recall of rabitq-bound-a minus rabitq-bound on outsideA at ef 60 | 0.99 | -0.00146 | at least -0.01 | yes |
| `rabitq-bound` | 6 recall of rabitq-bound-one minus rabitq-bound on outsideOne at ef 20 | 0.95 | -0.01106 | at least -0.01 | no |
| `rabitq-bound` | 6 recall of rabitq-bound-one minus rabitq-bound on outsideOne at ef 80 | 0.99 | -0.00122 | at least -0.01 | yes |
