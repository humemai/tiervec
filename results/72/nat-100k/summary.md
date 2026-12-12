# sq8-72 nat-100k

## Pairs

| data | set | kind | round | verdict of the pair |
|---|---|---|---:|---|
| dbpedia768 | dbpedia768-100k | native | 1 | clean |
| dbpedia768 | dbpedia768-100k | native | 2 | clean |
| dbpedia768 | dbpedia768-100k | native | 3 | clean |
| dbpedia768 | dbpedia768-100k | native | 4 | clean |
| dbpedia768 | dbpedia768-100k | native | 5 | clean |
| dbpedia768 | dbpedia768-100k | native | 6 | clean |
| dbpedia768 | dbpedia768-100k | native | 7 | clean |
| dbpedia768 | dbpedia768-100k | native | 8 | clean |
| dbpedia768 | dbpedia768-100k | native | 9 | clean |
| dbpedia768 | dbpedia768-100k | native | 10 | clean |
| sift128 | sift100k | native | 1 | clean |
| sift128 | sift100k | native | 2 | clean |
| sift128 | sift100k | native | 3 | clean |
| sift128 | sift100k | native | 4 | clean |
| sift128 | sift100k | native | 5 | clean |
| sift128 | sift100k | native | 6 | clean |
| sift128 | sift100k | native | 7 | clean |
| sift128 | sift100k | native | 8 | clean |
| sift128 | sift100k | native | 9 | clean |
| sift128 | sift100k | native | 10 | clean |

## Speed at matched recall@10 (clean pairs needed: 5)

| data | set | kind | target | clean pairs | efs fp32 / sq8 | p50 us fp32 | p50 us sq8 | median ratio sq8/fp32 | 95% interval | verdict |
|---|---|---|---|---:|---|---:|---:|---:|---|---|
| dbpedia768 | dbpedia768-100k | native | 0.95 | 10 | 46 / 46 | 654.2 | 552.6 | 0.848 | 0.834 to 0.877 | sq8 FASTER (A/A 1.012) |
| dbpedia768 | dbpedia768-100k | native | 0.99 | 10 | 140 / 140 | 1642.8 | 1417.4 | 0.862 | 0.831 to 0.891 | sq8 FASTER (A/A 1.002) |
| sift128 | sift100k | native | 0.95 | 10 | 35 / 35 | 172.9 | 135.6 | 0.787 | 0.765 to 0.801 | sq8 FASTER (A/A 1.000) |
| sift128 | sift100k | native | 0.99 | 10 | 80 / 80 | 347.1 | 279.9 | 0.804 | 0.779 to 0.837 | sq8 FASTER (A/A 1.002) |

## Reported without a verdict (medians over clean pairs)

| data | set | kind | arm | search bytes MB | heap after build MB | RSS peak MB | build s | recall@10 at ef 100 | p99 us at 0.95 | p99 us at 0.99 |
|---|---|---|---|---:|---:|---:|---:|---:|---:|---:|
| dbpedia768 | dbpedia768-100k | native | fp32 | 322 | 644 | 976 | 143 | 0.9852 | 894.0 | 2028.9 |
| dbpedia768 | dbpedia768-100k | native | sq8 | 400 | 722 | 1134 | 143 | 0.9851 | 737.8 | 1700.3 |
| dbpedia768 | dbpedia768-100k | native | aa | 322 | 644 | 980 | 143 | 0.9853 | 902.3 | 2049.5 |
| sift128 | sift100k | native | fp32 | 65 | 120 | 256 | 38 | 0.9945 | 224.5 | 434.6 |
| sift128 | sift100k | native | sq8 | 79 | 134 | 269 | 38 | 0.9945 | 175.6 | 348.7 |
| sift128 | sift100k | native | aa | 65 | 120 | 256 | 38 | 0.9945 | 222.7 | 433.6 |
