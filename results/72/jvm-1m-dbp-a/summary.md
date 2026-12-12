# sq8-72 jvm-1m-dbp-a

## Pairs

| data | set | kind | round | verdict of the pair |
|---|---|---|---:|---|
| dbpedia768 | dbpedia768-1m | jvm | 1 | INVALID: sq8: run failed (rc 1) |
| dbpedia768 | dbpedia768-1m | jvm | 2 | INVALID: sq8: run failed (rc 1) |
| dbpedia768 | dbpedia768-1m | jvm | 3 | INVALID: sq8: run failed (rc 1) |

## Speed at matched recall@10 (clean pairs needed: 5)

| data | set | kind | target | clean pairs | efs fp32 / sq8 | p50 us fp32 | p50 us sq8 | median ratio sq8/fp32 | 95% interval | verdict |
|---|---|---|---|---:|---|---:|---:|---:|---|---|

## Reported without a verdict (medians over clean pairs)

| data | set | kind | arm | search bytes MB | heap after build MB | RSS peak MB | build s | recall@10 at ef 100 | p99 us at 0.95 | p99 us at 0.99 |
|---|---|---|---|---:|---:|---:|---:|---:|---:|---:|
