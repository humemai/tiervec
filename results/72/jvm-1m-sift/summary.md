# sq8-72 jvm-1m-sift

## Pairs

| data | set | kind | round | verdict of the pair |
|---|---|---|---:|---|
| sift128 | sift1m | jvm | 1 | clean |
| sift128 | sift1m | jvm | 2 | clean |
| sift128 | sift1m | jvm | 3 | clean |
| sift128 | sift1m | jvm | 4 | clean |
| sift128 | sift1m | jvm | 5 | clean |

## Speed at matched recall@10 (clean pairs needed: 5)

| data | set | kind | target | clean pairs | efs fp32 / sq8 | p50 us fp32 | p50 us sq8 | median ratio sq8/fp32 | 95% interval | verdict |
|---|---|---|---|---:|---|---:|---:|---:|---|---|
| sift128 | sift1m | jvm | 0.95 | 5 | 53 / 60 | 326.1 | 371.5 | 1.144 | 1.063 to 1.175 | INVALID: A/A ratio 1.064 outside [0.95, 1.05], no verdict |
| sift128 | sift1m | jvm | 0.99 | 5 | 140 / 140 | 759.3 | 878.4 | 1.153 | 1.104 to 1.340 | sq8 SLOWER (A/A 1.022) |

## Reported without a verdict (medians over clean pairs)

| data | set | kind | arm | search bytes MB | heap after build MB | RSS peak MB | build s | recall@10 at ef 100 | p99 us at 0.95 | p99 us at 0.99 |
|---|---|---|---|---:|---:|---:|---:|---:|---:|---:|
| sift128 | sift1m | jvm | fp32 | 653 | 1194 | 8432 | 604 | 0.9807 | 432.3 | 966.1 |
| sift128 | sift1m | jvm | sq8 | 793 | 1337 | 8432 | 607 | 0.9811 | 569.7 | 1321.8 |
| sift128 | sift1m | jvm | aa | 653 | 1194 | 8432 | 611 | 0.9809 | 448.5 | 1186.6 |
