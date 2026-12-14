## 1-bit code screen, dim 1024, rows 100000, seed 3

| Arm | Bar | Target | Value | Bound | Holds |
|---|---|---|---|---|---|
| `sq8-only` | 1 reach | 0.95 | ef 20 | an ef of the grid | yes |
| `sq8-only` | 2 code distances over sq8 | 0.95 | 1.0162 | at most 1.5 | yes |
| `sq8-only` | 1 reach | 0.99 | ef 80 | an ef of the grid | yes |
| `sq8-only` | 2 code distances over sq8 | 0.99 | 1.6792 | at most 1.5 | no |
| `rabitq` | 1 reach | 0.99 | ef 80 | an ef of the grid | yes |
| `rabitq` | 2 bytes over sq8 | - | 0.2634 | at most 0.5 | yes |
| `rabitq` | 3 fp32 reads over sq8 | 0.95 | 1.2822 | at most 3.0 | yes |
| `rabitq` | 4 fp32 reads over fp32 | 0.95 | 0.0473 | at most 0.25 | yes |
| `rabitq` | 5 code distances over sq8 | 0.95 | 1.1687 | at most 3.0 | yes |
| `rabitq` | 3 fp32 reads over sq8 | 0.99 | 1.6336 | at most 3.0 | yes |
| `rabitq` | 4 fp32 reads over fp32 | 0.99 | 0.0832 | at most 0.25 | yes |
| `rabitq` | 5 code distances over sq8 | 0.99 | 1.4480 | at most 3.0 | yes |
| `rabitq` | 6 recall of rabitq-a minus rabitq on outsideA at ef 30 | 0.95 | 0.00706 | at least -0.01 | yes |
| `rabitq` | 6 recall of rabitq-a minus rabitq on outsideA at ef 60 | 0.99 | 0.00504 | at least -0.01 | yes |
| `rabitq` | 6 recall of rabitq-one minus rabitq on outsideOne at ef 30 | 0.95 | 0.00375 | at least -0.01 | yes |
| `rabitq` | 6 recall of rabitq-one minus rabitq on outsideOne at ef 80 | 0.99 | 0.00066 | at least -0.01 | yes |
| `rabitq-bound` | 1 reach | 0.99 | ef 80 | an ef of the grid | yes |
| `rabitq-bound` | 2 bytes over sq8 | - | 0.2634 | at most 0.5 | yes |
| `rabitq-bound` | 3 fp32 reads over sq8 | 0.95 | 1.1425 | at most 3.0 | yes |
| `rabitq-bound` | 4 fp32 reads over fp32 | 0.95 | 0.0422 | at most 0.25 | yes |
| `rabitq-bound` | 5 code distances over sq8 | 0.95 | 1.1698 | at most 3.0 | yes |
| `rabitq-bound` | 3 fp32 reads over sq8 | 0.99 | 0.6626 | at most 3.0 | yes |
| `rabitq-bound` | 4 fp32 reads over fp32 | 0.99 | 0.0338 | at most 0.25 | yes |
| `rabitq-bound` | 5 code distances over sq8 | 0.99 | 1.5726 | at most 3.0 | yes |
| `rabitq-bound` | 6 recall of rabitq-bound-a minus rabitq-bound on outsideA at ef 30 | 0.95 | 0.00726 | at least -0.01 | yes |
| `rabitq-bound` | 6 recall of rabitq-bound-a minus rabitq-bound on outsideA at ef 80 | 0.99 | 0.00121 | at least -0.01 | yes |
| `rabitq-bound` | 6 recall of rabitq-bound-one minus rabitq-bound on outsideOne at ef 30 | 0.95 | 0.00397 | at least -0.01 | yes |
| `rabitq-bound` | 6 recall of rabitq-bound-one minus rabitq-bound on outsideOne at ef 80 | 0.99 | 0.00099 | at least -0.01 | yes |
