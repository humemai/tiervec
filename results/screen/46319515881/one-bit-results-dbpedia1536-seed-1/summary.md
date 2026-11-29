## 1-bit code screen, dim 1536, rows 100000, seed 1

| Arm | Bar | Target | Value | Bound | Holds |
|---|---|---|---|---|---|
| `rabitq` | 1 reach | 0.99 | ef 200 | an ef of the grid | yes |
| `rabitq` | 2 bytes over sq8 | - | 0.2555 | at most 0.5 | yes |
| `rabitq` | 3 fp32 reads over sq8 | 0.95 | 1.1134 | at most 3.0 | yes |
| `rabitq` | 4 fp32 reads over fp32 | 0.95 | 0.0501 | at most 0.25 | yes |
| `rabitq` | 5 code distances over sq8 | 0.95 | 1.0916 | at most 3.0 | yes |
| `rabitq` | 3 fp32 reads over sq8 | 0.99 | 1.0813 | at most 3.0 | yes |
| `rabitq` | 4 fp32 reads over fp32 | 0.99 | 0.0643 | at most 0.25 | yes |
| `rabitq` | 5 code distances over sq8 | 0.99 | 1.0757 | at most 3.0 | yes |
| `rabitq` | 6 recall of rabitq-a minus rabitq on outsideA at ef 40 | 0.95 | -0.00133 | at least -0.01 | yes |
| `rabitq` | 6 recall of rabitq-a minus rabitq on outsideA at ef 140 | 0.99 | -0.00088 | at least -0.01 | yes |
| `rabitq` | 6 recall of rabitq-one minus rabitq on outsideOne at ef 60 | 0.95 | -0.00077 | at least -0.01 | yes |
| `rabitq` | 6 recall of rabitq-one minus rabitq on outsideOne at ef 200 | 0.99 | -0.00011 | at least -0.01 | yes |
| `rabitq-bound` | 1 reach | 0.99 | ef 200 | an ef of the grid | yes |
| `rabitq-bound` | 2 bytes over sq8 | - | 0.2555 | at most 0.5 | yes |
| `rabitq-bound` | 3 fp32 reads over sq8 | 0.95 | 0.6477 | at most 3.0 | yes |
| `rabitq-bound` | 4 fp32 reads over fp32 | 0.95 | 0.0292 | at most 0.25 | yes |
| `rabitq-bound` | 5 code distances over sq8 | 0.95 | 1.1125 | at most 3.0 | yes |
| `rabitq-bound` | 3 fp32 reads over sq8 | 0.99 | 0.2149 | at most 3.0 | yes |
| `rabitq-bound` | 4 fp32 reads over fp32 | 0.99 | 0.0128 | at most 0.25 | yes |
| `rabitq-bound` | 5 code distances over sq8 | 0.99 | 1.2911 | at most 3.0 | yes |
| `rabitq-bound` | 6 recall of rabitq-bound-a minus rabitq-bound on outsideA at ef 60 | 0.95 | 0.00133 | at least -0.01 | yes |
| `rabitq-bound` | 6 recall of rabitq-bound-a minus rabitq-bound on outsideA at ef 200 | 0.99 | 0.00155 | at least -0.01 | yes |
| `rabitq-bound` | 6 recall of rabitq-bound-one minus rabitq-bound on outsideOne at ef 60 | 0.95 | -0.00055 | at least -0.01 | yes |
| `rabitq-bound` | 6 recall of rabitq-bound-one minus rabitq-bound on outsideOne at ef 200 | 0.99 | -0.00055 | at least -0.01 | yes |
