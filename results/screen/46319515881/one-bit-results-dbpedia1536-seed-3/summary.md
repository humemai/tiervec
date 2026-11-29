## 1-bit code screen, dim 1536, rows 100000, seed 3

| Arm | Bar | Target | Value | Bound | Holds |
|---|---|---|---|---|---|
| `rabitq` | 1 reach | 0.99 | ef 200 | an ef of the grid | yes |
| `rabitq` | 2 bytes over sq8 | - | 0.2555 | at most 0.5 | yes |
| `rabitq` | 3 fp32 reads over sq8 | 0.95 | 0.9945 | at most 3.0 | yes |
| `rabitq` | 4 fp32 reads over fp32 | 0.95 | 0.0464 | at most 0.25 | yes |
| `rabitq` | 5 code distances over sq8 | 0.95 | 1.0077 | at most 3.0 | yes |
| `rabitq` | 3 fp32 reads over sq8 | 0.99 | 1.0727 | at most 3.0 | yes |
| `rabitq` | 4 fp32 reads over fp32 | 0.99 | 0.0632 | at most 0.25 | yes |
| `rabitq` | 5 code distances over sq8 | 0.99 | 1.0679 | at most 3.0 | yes |
| `rabitq` | 6 recall of rabitq-a minus rabitq on outsideA at ef 60 | 0.95 | -0.00088 | at least -0.01 | yes |
| `rabitq` | 6 recall of rabitq-a minus rabitq on outsideA at ef 200 | 0.99 | 0.00022 | at least -0.01 | yes |
| `rabitq` | 6 recall of rabitq-one minus rabitq on outsideOne at ef 60 | 0.95 | 0.00082 | at least -0.01 | yes |
| `rabitq` | 6 recall of rabitq-one minus rabitq on outsideOne at ef 200 | 0.99 | 0.00047 | at least -0.01 | yes |
| `rabitq-bound` | 1 reach | 0.99 | ef 200 | an ef of the grid | yes |
| `rabitq-bound` | 2 bytes over sq8 | - | 0.2555 | at most 0.5 | yes |
| `rabitq-bound` | 3 fp32 reads over sq8 | 0.95 | 0.5639 | at most 3.0 | yes |
| `rabitq-bound` | 4 fp32 reads over fp32 | 0.95 | 0.0263 | at most 0.25 | yes |
| `rabitq-bound` | 5 code distances over sq8 | 0.95 | 1.0350 | at most 3.0 | yes |
| `rabitq-bound` | 3 fp32 reads over sq8 | 0.99 | 0.2004 | at most 3.0 | yes |
| `rabitq-bound` | 4 fp32 reads over fp32 | 0.99 | 0.0118 | at most 0.25 | yes |
| `rabitq-bound` | 5 code distances over sq8 | 0.99 | 1.2747 | at most 3.0 | yes |
| `rabitq-bound` | 6 recall of rabitq-bound-a minus rabitq-bound on outsideA at ef 60 | 0.95 | -0.00066 | at least -0.01 | yes |
| `rabitq-bound` | 6 recall of rabitq-bound-a minus rabitq-bound on outsideA at ef 200 | 0.99 | 0.00066 | at least -0.01 | yes |
| `rabitq-bound` | 6 recall of rabitq-bound-one minus rabitq-bound on outsideOne at ef 60 | 0.95 | 0.00187 | at least -0.01 | yes |
| `rabitq-bound` | 6 recall of rabitq-bound-one minus rabitq-bound on outsideOne at ef 200 | 0.99 | 0.00164 | at least -0.01 | yes |
