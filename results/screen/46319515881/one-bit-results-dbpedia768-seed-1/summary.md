## 1-bit code screen, dim 768, rows 100000, seed 1

| Arm | Bar | Target | Value | Bound | Holds |
|---|---|---|---|---|---|
| `rabitq` | 1 reach | 0.99 | ef 200 | an ef of the grid | yes |
| `rabitq` | 2 bytes over sq8 | - | 0.2876 | at most 0.5 | yes |
| `rabitq` | 3 fp32 reads over sq8 | 0.95 | 1.2739 | at most 3.0 | yes |
| `rabitq` | 4 fp32 reads over fp32 | 0.95 | 0.0568 | at most 0.25 | yes |
| `rabitq` | 5 code distances over sq8 | 0.95 | 1.2161 | at most 3.0 | yes |
| `rabitq` | 3 fp32 reads over sq8 | 0.99 | 1.1422 | at most 3.0 | yes |
| `rabitq` | 4 fp32 reads over fp32 | 0.99 | 0.0656 | at most 0.25 | yes |
| `rabitq` | 5 code distances over sq8 | 0.99 | 1.1363 | at most 3.0 | yes |
| `rabitq` | 6 recall of rabitq-a minus rabitq on outsideA at ef 60 | 0.95 | 0.00022 | at least -0.01 | yes |
| `rabitq` | 6 recall of rabitq-a minus rabitq on outsideA at ef 200 | 0.99 | -0.00022 | at least -0.01 | yes |
| `rabitq` | 6 recall of rabitq-one minus rabitq on outsideOne at ef 60 | 0.95 | 0.00123 | at least -0.01 | yes |
| `rabitq` | 6 recall of rabitq-one minus rabitq on outsideOne at ef 200 | 0.99 | -0.00011 | at least -0.01 | yes |
| `rabitq-bound` | 1 reach | 0.99 | ef 200 | an ef of the grid | yes |
| `rabitq-bound` | 2 bytes over sq8 | - | 0.2876 | at most 0.5 | yes |
| `rabitq-bound` | 3 fp32 reads over sq8 | 0.95 | 0.9506 | at most 3.0 | yes |
| `rabitq-bound` | 4 fp32 reads over fp32 | 0.95 | 0.0424 | at most 0.25 | yes |
| `rabitq-bound` | 5 code distances over sq8 | 0.95 | 1.2292 | at most 3.0 | yes |
| `rabitq-bound` | 3 fp32 reads over sq8 | 0.99 | 0.3699 | at most 3.0 | yes |
| `rabitq-bound` | 4 fp32 reads over fp32 | 0.99 | 0.0212 | at most 0.25 | yes |
| `rabitq-bound` | 5 code distances over sq8 | 0.99 | 1.3557 | at most 3.0 | yes |
| `rabitq-bound` | 6 recall of rabitq-bound-a minus rabitq-bound on outsideA at ef 60 | 0.95 | 0.00108 | at least -0.01 | yes |
| `rabitq-bound` | 6 recall of rabitq-bound-a minus rabitq-bound on outsideA at ef 200 | 0.99 | 0.00043 | at least -0.01 | yes |
| `rabitq-bound` | 6 recall of rabitq-bound-one minus rabitq-bound on outsideOne at ef 60 | 0.95 | 0.00123 | at least -0.01 | yes |
| `rabitq-bound` | 6 recall of rabitq-bound-one minus rabitq-bound on outsideOne at ef 200 | 0.99 | -0.00022 | at least -0.01 | yes |
