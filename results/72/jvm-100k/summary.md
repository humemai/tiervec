# sq8-72 jvm-100k

## Pairs

| data | set | kind | round | verdict of the pair |
|---|---|---|---:|---|
| dbpedia768 | dbpedia768-100k | jvm | 1 | clean |
| dbpedia768 | dbpedia768-100k | jvm | 2 | clean |
| dbpedia768 | dbpedia768-100k | jvm | 3 | clean |
| dbpedia768 | dbpedia768-100k | jvm | 4 | clean |
| dbpedia768 | dbpedia768-100k | jvm | 5 | clean |
| dbpedia768 | dbpedia768-100k | jvm | 6 | clean |
| dbpedia768 | dbpedia768-100k | jvm | 7 | clean |
| dbpedia768 | dbpedia768-100k | jvm | 8 | clean |
| dbpedia768 | dbpedia768-100k | jvm | 9 | clean |
| dbpedia768 | dbpedia768-100k | jvm | 10 | clean |
| sift128 | sift100k | jvm | 1 | clean |
| sift128 | sift100k | jvm | 2 | clean |
| sift128 | sift100k | jvm | 3 | clean |
| sift128 | sift100k | jvm | 4 | clean |
| sift128 | sift100k | jvm | 5 | clean |
| sift128 | sift100k | jvm | 6 | clean |
| sift128 | sift100k | jvm | 7 | clean |
| sift128 | sift100k | jvm | 8 | clean |
| sift128 | sift100k | jvm | 9 | clean |
| sift128 | sift100k | jvm | 10 | clean |

## Speed at matched recall@10 (clean pairs needed: 5)

| data | set | kind | target | clean pairs | efs fp32 / sq8 | p50 us fp32 | p50 us sq8 | median ratio sq8/fp32 | 95% interval | verdict |
|---|---|---|---|---:|---|---:|---:|---:|---|---|
| dbpedia768 | dbpedia768-100k | jvm | 0.95 | 10 | 46 / 46 | 590.2 | 540.6 | 0.914 | 0.905 to 0.928 | no speed claim (A/A 0.993) |
| dbpedia768 | dbpedia768-100k | jvm | 0.99 | 10 | 140 / 140 | 1516.7 | 1390.4 | 0.918 | 0.912 to 0.933 | no speed claim (A/A 0.984) |
| sift128 | sift100k | jvm | 0.95 | 10 | 35 / 35 | 142.1 | 131.9 | 0.927 | 0.906 to 0.968 | no speed claim (A/A 0.998) |
| sift128 | sift100k | jvm | 0.99 | 10 | 80 / 80 | 295.9 | 277.5 | 0.932 | 0.912 to 0.989 | no speed claim (A/A 0.997) |

## Reported without a verdict (medians over clean pairs)

| data | set | kind | arm | search bytes MB | heap after build MB | RSS peak MB | build s | recall@10 at ef 100 | p99 us at 0.95 | p99 us at 0.99 |
|---|---|---|---|---:|---:|---:|---:|---:|---:|---:|
| dbpedia768 | dbpedia768-100k | jvm | fp32 | 322 | 639 | 4256 | 148 | 0.9854 | 798.1 | 1871.7 |
| dbpedia768 | dbpedia768-100k | jvm | sq8 | 400 | 718 | 4257 | 146 | 0.9852 | 718.1 | 1689.2 |
| dbpedia768 | dbpedia768-100k | jvm | aa | 322 | 639 | 4257 | 133 | 0.9853 | 792.6 | 1855.0 |
| sift128 | sift100k | jvm | fp32 | 65 | 124 | 3210 | 37 | 0.9944 | 187.4 | 368.4 |
| sift128 | sift100k | jvm | sq8 | 79 | 140 | 3210 | 37 | 0.9944 | 169.6 | 339.2 |
| sift128 | sift100k | jvm | aa | 65 | 124 | 3210 | 37 | 0.9942 | 186.3 | 369.2 |
