## 1-bit code screen, dim 1536, rows 100000, seed 2

| Arm | Bar | Target | Value | Bound | Holds |
|---|---|---|---|---|---|
| `rabitq` | 1 reach | 0.99 | ef 200 | an ef of the grid | yes |
| `rabitq` | 2 bytes over sq8 | - | 0.2555 | at most 0.5 | yes |
| `rabitq` | 3 fp32 reads over sq8 | 0.95 | 1.0362 | at most 3.0 | yes |
| `rabitq` | 4 fp32 reads over fp32 | 0.95 | 0.0473 | at most 0.25 | yes |
| `rabitq` | 5 code distances over sq8 | 0.95 | 1.0377 | at most 3.0 | yes |
| `rabitq` | 3 fp32 reads over sq8 | 0.99 | 1.0823 | at most 3.0 | yes |
| `rabitq` | 4 fp32 reads over fp32 | 0.99 | 0.0652 | at most 0.25 | yes |
| `rabitq` | 5 code distances over sq8 | 0.99 | 1.0782 | at most 3.0 | yes |
| `rabitq` | 6 recall of rabitq-a minus rabitq on outsideA at ef 40 | 0.95 | -0.00274 | at least -0.01 | yes |
| `rabitq` | 6 recall of rabitq-a minus rabitq on outsideA at ef 140 | 0.99 | 0.00075 | at least -0.01 | yes |
| `rabitq` | 6 recall of rabitq-one minus rabitq on outsideOne at ef 60 | 0.95 | 0.00134 | at least -0.01 | yes |
| `rabitq` | 6 recall of rabitq-one minus rabitq on outsideOne at ef 200 | 0.99 | 0.00045 | at least -0.01 | yes |
| `rabitq-bound` | 1 reach | 0.99 | ef 200 | an ef of the grid | yes |
| `rabitq-bound` | 2 bytes over sq8 | - | 0.2555 | at most 0.5 | yes |
| `rabitq-bound` | 3 fp32 reads over sq8 | 0.95 | 0.6048 | at most 3.0 | yes |
| `rabitq-bound` | 4 fp32 reads over fp32 | 0.95 | 0.0276 | at most 0.25 | yes |
| `rabitq-bound` | 5 code distances over sq8 | 0.95 | 1.0614 | at most 3.0 | yes |
| `rabitq-bound` | 3 fp32 reads over sq8 | 0.99 | 0.1902 | at most 3.0 | yes |
| `rabitq-bound` | 4 fp32 reads over fp32 | 0.99 | 0.0115 | at most 0.25 | yes |
| `rabitq-bound` | 5 code distances over sq8 | 0.99 | 1.2623 | at most 3.0 | yes |
| `rabitq-bound` | 6 recall of rabitq-bound-a minus rabitq-bound on outsideA at ef 40 | 0.95 | -0.00249 | at least -0.01 | yes |
| `rabitq-bound` | 6 recall of rabitq-bound-a minus rabitq-bound on outsideA at ef 200 | 0.99 | -0.00050 | at least -0.01 | yes |
| `rabitq-bound` | 6 recall of rabitq-bound-one minus rabitq-bound on outsideOne at ef 60 | 0.95 | 0.00212 | at least -0.01 | yes |
| `rabitq-bound` | 6 recall of rabitq-bound-one minus rabitq-bound on outsideOne at ef 200 | 0.99 | 0.00112 | at least -0.01 | yes |
