# sq8-72 nat-1m-sift

## Pairs

| data | set | kind | round | verdict of the pair |
|---|---|---|---:|---|
| sift128 | sift1m | native | 1 | clean |
| sift128 | sift1m | native | 2 | clean |
| sift128 | sift1m | native | 3 | clean |
| sift128 | sift1m | native | 4 | clean |
| sift128 | sift1m | native | 5 | clean |

## Speed at matched recall@10 (clean pairs needed: 5)

| data | set | kind | target | clean pairs | efs fp32 / sq8 | p50 us fp32 | p50 us sq8 | median ratio sq8/fp32 | 95% interval | verdict |
|---|---|---|---|---:|---|---:|---:|---:|---|---|
| sift128 | sift1m | native | 0.95 | 5 | 53 / 60 | 394.6 | 345.7 | 0.876 | 0.850 to 0.904 | sq8 FASTER (A/A 1.014) |
| sift128 | sift1m | native | 0.99 | 5 | 140 / 140 | 887.8 | 789.1 | 0.878 | 0.864 to 0.895 | sq8 FASTER (A/A 1.011) |

## Reported without a verdict (medians over clean pairs)

| data | set | kind | arm | search bytes MB | heap after build MB | RSS peak MB | build s | recall@10 at ef 100 | p99 us at 0.95 | p99 us at 0.99 |
|---|---|---|---|---:|---:|---:|---:|---:|---:|---:|
| sift128 | sift1m | native | fp32 | 653 | 1189 | 2076 | 659 | 0.9809 | 518.2 | 1112.1 |
| sift128 | sift1m | native | sq8 | 793 | 1329 | 2341 | 660 | 0.9811 | 439.9 | 942.1 |
| sift128 | sift1m | native | aa | 653 | 1189 | 2073 | 667 | 0.9808 | 516.4 | 1142.0 |
