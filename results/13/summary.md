# Tables of results/13

Written by `summarize.py` from `runs/`. MiB is 1,048,576 bytes.

## Live peak above what was held before the build, against the estimate

Serial collector, no dead space, a full collection again and again while the build runs. Each cell: peak in MiB, and peak divided by the estimate. A sampled peak can only miss, so the true peak is this or higher.

### seal

| Dimensions | 100 rows | 1,000 rows | 2,000 rows | 10,000 rows | 50,000 rows |
| --- | --- | --- | --- | --- | --- |
| 128 | 0.6 (4.17) | 0.4 (0.25) | 2.9 (0.95) | 14.4 (0.94) | 70.3 (0.92) |
| 384 | 1.6 (4.64) | 3.3 (0.93) | 5.4 (0.77) | 32.7 (0.94) | 167.0 (0.96) |
| 768 | 3.1 (4.89) | 3.4 (0.53) | 9.7 (0.76) | 60.9 (0.95) | 315.3 (0.98) |
| 384 SQ8 | 2.0 (4.77) | 0.8 (0.18) | 4.5 (0.53) | 40.3 (0.95) | 206.4 (0.97) |

### merge

| Dimensions | 100 rows | 1,000 rows | 2,000 rows | 10,000 rows | 50,000 rows |
| --- | --- | --- | --- | --- | --- |
| 128 | 0.1 (0.35) | 0.1 (0.03) | 0.9 (0.28) | 12.2 (0.79) | 67.8 (0.88) |
| 384 | 0.1 (0.15) | 0.1 (0.02) | 5.1 (0.73) | 30.7 (0.88) | 160.5 (0.92) |
| 768 | 0.1 (0.10) | 0.0 (0.01) | 9.3 (0.72) | 60.3 (0.94) | 302.9 (0.94) |
| 384 SQ8 | 0.1 (0.13) | 0.1 (0.03) | 6.5 (0.77) | 37.0 (0.87) | 199.8 (0.94) |

### rebuild

| Dimensions | 100 rows | 1,000 rows | 2,000 rows | 10,000 rows | 50,000 rows |
| --- | --- | --- | --- | --- | --- |
| 128 | 0.6 (3.88) | 0.2 (0.15) | 0.9 (0.29) | 19.0 (1.24) | 94.1 (1.23) |
| 384 | 1.6 (4.62) | 3.4 (0.97) | 8.2 (1.18) | 44.8 (1.28) | 238.1 (1.37) |
| 768 | 3.3 (5.19) | 3.3 (0.51) | 9.5 (0.74) | 84.4 (1.32) | 458.1 (1.43) |
| 384 SQ8 | 2.1 (4.92) | 1.2 (0.28) | 8.3 (0.98) | 52.4 (1.23) | 277.5 (1.31) |

### rebuild-held

| Dimensions | 100 rows | 1,000 rows | 2,000 rows | 10,000 rows | 50,000 rows |
| --- | --- | --- | --- | --- | --- |
| 128 | 0.6 (4.09) | 0.4 (0.23) | 1.1 (0.37) | 14.0 (0.91) | 68.3 (0.89) |
| 384 | 1.6 (4.71) | 0.1 (0.02) | 5.1 (0.73) | 31.3 (0.90) | 164.3 (0.94) |
| 768 | 3.3 (5.11) | 0.0 (0.01) | 9.7 (0.76) | 61.1 (0.95) | 310.9 (0.97) |
| 384 SQ8 | 1.9 (4.54) | 1.4 (0.33) | 4.1 (0.48) | 37.4 (0.88) | 200.5 (0.95) |

## The same peaks against the estimate since #13

`estimatedBuildBytes` adds one block of 1,024 builder slots, and a rebuild (`estimatedRebuildBytes`) also 4 bytes per dimension and row. The figures divide the peaks above by that estimate; the builds were not run again. Each cell: peak divided by the estimate.

### seal

| Dimensions | 100 rows | 1,000 rows | 2,000 rows | 10,000 rows | 50,000 rows |
| --- | --- | --- | --- | --- | --- |
| 128 | 0.95 | 0.18 | 0.82 | 0.91 | 0.91 |
| 384 | 0.87 | 0.65 | 0.63 | 0.90 | 0.95 |
| 768 | 0.86 | 0.36 | 0.61 | 0.91 | 0.97 |
| 384 SQ8 | 0.87 | 0.12 | 0.43 | 0.91 | 0.96 |

### merge

| Dimensions | 100 rows | 1,000 rows | 2,000 rows | 10,000 rows | 50,000 rows |
| --- | --- | --- | --- | --- | --- |
| 128 | 0.08 | 0.03 | 0.24 | 0.77 | 0.88 |
| 384 | 0.03 | 0.01 | 0.60 | 0.84 | 0.91 |
| 768 | 0.02 | 0.01 | 0.59 | 0.90 | 0.94 |
| 384 SQ8 | 0.02 | 0.02 | 0.63 | 0.84 | 0.93 |

### rebuild

| Dimensions | 100 rows | 1,000 rows | 2,000 rows | 10,000 rows | 50,000 rows |
| --- | --- | --- | --- | --- | --- |
| 128 | 0.82 | 0.09 | 0.19 | 0.91 | 0.93 |
| 384 | 0.80 | 0.52 | 0.72 | 0.88 | 0.96 |
| 768 | 0.84 | 0.26 | 0.44 | 0.87 | 0.97 |
| 384 SQ8 | 0.84 | 0.16 | 0.62 | 0.89 | 0.97 |

### rebuild-held

| Dimensions | 100 rows | 1,000 rows | 2,000 rows | 10,000 rows | 50,000 rows |
| --- | --- | --- | --- | --- | --- |
| 128 | 0.87 | 0.14 | 0.25 | 0.67 | 0.67 |
| 384 | 0.81 | 0.01 | 0.44 | 0.61 | 0.66 |
| 768 | 0.83 | 0.00 | 0.45 | 0.63 | 0.66 |
| 384 SQ8 | 0.78 | 0.18 | 0.31 | 0.63 | 0.70 |

Highest: 0.97 (rebuild, 768 dimensions, 50,000 rows), and 0.56 of 1.75 times the estimate.

## Estimate in MiB

| Dimensions | 100 rows | 1,000 rows | 2,000 rows | 10,000 rows | 50,000 rows |
| --- | --- | --- | --- | --- | --- |
| 128 | 0.15 | 1.53 | 3.07 | 15.34 | 76.68 |
| 384 | 0.35 | 3.49 | 6.97 | 34.87 | 174.33 |
| 768 | 0.64 | 6.42 | 12.83 | 64.16 | 320.82 |
| 384 SQ8 | 0.42 | 4.24 | 8.48 | 42.42 | 212.10 |

## Does the build finish under a heap cap?

G1 (the default), `-Xmx` = what the sample run held before the build + the given share of the estimate. Each cell: the smallest share of the five (100, 125, 150, 175, 200%) from which on every larger one finished; `> 200%` when 200% ran out of memory.

| Build | Dimensions | 10,000 rows | 50,000 rows |
| --- | --- | --- | --- |
| seal | 128 | 175% | 175% |
| seal | 384 | 150% | 125% |
| seal | 768 | 150% | 125% |
| seal | 384 SQ8 | 150% | 125% |
| merge | 128 | 175% | 150% |
| merge | 384 | 100% | 125% |
| merge | 768 | 100% | 125% |
| merge | 384 SQ8 | 100% | 125% |
| rebuild | 128 | 175% | 175% |
| rebuild | 384 | 175% | 175% |
| rebuild | 768 | 175% | 175% |
| rebuild | 384 SQ8 | 150% | 150% |
| rebuild-held | 128 | 150% | 150% |
| rebuild-held | 384 | 125% | 125% |
| rebuild-held | 768 | 125% | 125% |
| rebuild-held | 384 SQ8 | 125% | 125% |
