## 1-bit code screen, dim 768, rows 100000, seed 3

| Arm | Bar | Target | Value | Bound | Holds |
|---|---|---|---|---|---|
| `rabitq` | 1 reach | 0.99 | ef 200 | an ef of the grid | yes |
| `rabitq` | 2 bytes over sq8 | - | 0.2876 | at most 0.5 | yes |
| `rabitq` | 3 fp32 reads over sq8 | 0.95 | 1.1682 | at most 3.0 | yes |
| `rabitq` | 4 fp32 reads over fp32 | 0.95 | 0.0528 | at most 0.25 | yes |
| `rabitq` | 5 code distances over sq8 | 0.95 | 1.1454 | at most 3.0 | yes |
| `rabitq` | 3 fp32 reads over sq8 | 0.99 | 1.2493 | at most 3.0 | yes |
| `rabitq` | 4 fp32 reads over fp32 | 0.99 | 0.0737 | at most 0.25 | yes |
| `rabitq` | 5 code distances over sq8 | 0.99 | 1.2205 | at most 3.0 | yes |
| `rabitq` | 6 recall of rabitq-a minus rabitq on outsideA at ef 60 | 0.95 | 0.00042 | at least -0.01 | yes |
| `rabitq` | 6 recall of rabitq-a minus rabitq on outsideA at ef 200 | 0.99 | 0.00000 | at least -0.01 | yes |
| `rabitq` | 6 recall of rabitq-one minus rabitq on outsideOne at ef 60 | 0.95 | -0.00602 | at least -0.01 | yes |
| `rabitq` | 6 recall of rabitq-one minus rabitq on outsideOne at ef 200 | 0.99 | -0.00104 | at least -0.01 | yes |
| `rabitq-bound` | 1 reach | 0.99 | ef 280 | an ef of the grid | yes |
| `rabitq-bound` | 2 bytes over sq8 | - | 0.2876 | at most 0.5 | yes |
| `rabitq-bound` | 3 fp32 reads over sq8 | 0.95 | 0.8793 | at most 3.0 | yes |
| `rabitq-bound` | 4 fp32 reads over fp32 | 0.95 | 0.0397 | at most 0.25 | yes |
| `rabitq-bound` | 5 code distances over sq8 | 0.95 | 1.1600 | at most 3.0 | yes |
| `rabitq-bound` | 3 fp32 reads over sq8 | 0.99 | 0.3453 | at most 3.0 | yes |
| `rabitq-bound` | 4 fp32 reads over fp32 | 0.99 | 0.0204 | at most 0.25 | yes |
| `rabitq-bound` | 5 code distances over sq8 | 0.99 | 1.5765 | at most 3.0 | yes |
| `rabitq-bound` | 6 recall of rabitq-bound-a minus rabitq-bound on outsideA at ef 60 | 0.95 | -0.00063 | at least -0.01 | yes |
| `rabitq-bound` | 6 recall of rabitq-bound-a minus rabitq-bound on outsideA at ef 280 | 0.99 | -0.00021 | at least -0.01 | yes |
| `rabitq-bound` | 6 recall of rabitq-bound-one minus rabitq-bound on outsideOne at ef 60 | 0.95 | -0.00567 | at least -0.01 | yes |
| `rabitq-bound` | 6 recall of rabitq-bound-one minus rabitq-bound on outsideOne at ef 280 | 0.99 | -0.00069 | at least -0.01 | yes |
