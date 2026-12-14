## 1-bit code screen, dim 384, rows 100000, seed 1

| Arm | Bar | Target | Value | Bound | Holds |
|---|---|---|---|---|---|
| `sq8-only` | 1 reach | 0.95 | not reached | an ef of the grid | no |
| `sq8-only` | 2 code distances over sq8 | 0.95 | not reached | at most 1.5 | no |
| `sq8-only` | 1 reach | 0.99 | not reached | an ef of the grid | no |
| `sq8-only` | 2 code distances over sq8 | 0.99 | not reached | at most 1.5 | no |
| `rabitq` | 1 reach | 0.99 | ef 100 | an ef of the grid | yes |
| `rabitq` | 2 bytes over sq8 | - | 0.3264 | at most 0.5 | yes |
| `rabitq` | 3 fp32 reads over sq8 | 0.95 | 2.3065 | at most 3.0 | yes |
| `rabitq` | 4 fp32 reads over fp32 | 0.95 | 0.1215 | at most 0.25 | yes |
| `rabitq` | 5 code distances over sq8 | 0.95 | 1.6814 | at most 3.0 | yes |
| `rabitq` | 3 fp32 reads over sq8 | 0.99 | 1.8647 | at most 3.0 | yes |
| `rabitq` | 4 fp32 reads over fp32 | 0.99 | 0.1382 | at most 0.25 | yes |
| `rabitq` | 5 code distances over sq8 | 0.99 | 1.5599 | at most 3.0 | yes |
| `rabitq` | 6 recall of rabitq-a minus rabitq on outsideA at ef 40 | 0.95 | -0.01263 | at least -0.01 | no |
| `rabitq` | 6 recall of rabitq-a minus rabitq on outsideA at ef 100 | 0.99 | -0.00779 | at least -0.01 | yes |
| `rabitq` | 6 recall of rabitq-one minus rabitq on outsideOne at ef 60 | 0.95 | -0.01285 | at least -0.01 | no |
| `rabitq` | 6 recall of rabitq-one minus rabitq on outsideOne at ef 100 | 0.99 | -0.00950 | at least -0.01 | yes |
| `rabitq-bound` | 1 reach | 0.99 | ef 100 | an ef of the grid | yes |
| `rabitq-bound` | 2 bytes over sq8 | - | 0.3264 | at most 0.5 | yes |
| `rabitq-bound` | 3 fp32 reads over sq8 | 0.95 | 2.1539 | at most 3.0 | yes |
| `rabitq-bound` | 4 fp32 reads over fp32 | 0.95 | 0.1134 | at most 0.25 | yes |
| `rabitq-bound` | 5 code distances over sq8 | 0.95 | 1.6832 | at most 3.0 | yes |
| `rabitq-bound` | 3 fp32 reads over sq8 | 0.99 | 1.3909 | at most 3.0 | yes |
| `rabitq-bound` | 4 fp32 reads over fp32 | 0.99 | 0.1031 | at most 0.25 | yes |
| `rabitq-bound` | 5 code distances over sq8 | 0.99 | 1.5742 | at most 3.0 | yes |
| `rabitq-bound` | 6 recall of rabitq-bound-a minus rabitq-bound on outsideA at ef 40 | 0.95 | -0.01242 | at least -0.01 | no |
| `rabitq-bound` | 6 recall of rabitq-bound-a minus rabitq-bound on outsideA at ef 100 | 0.99 | -0.00779 | at least -0.01 | yes |
| `rabitq-bound` | 6 recall of rabitq-bound-one minus rabitq-bound on outsideOne at ef 60 | 0.95 | -0.01285 | at least -0.01 | no |
| `rabitq-bound` | 6 recall of rabitq-bound-one minus rabitq-bound on outsideOne at ef 100 | 0.99 | -0.00916 | at least -0.01 | yes |
