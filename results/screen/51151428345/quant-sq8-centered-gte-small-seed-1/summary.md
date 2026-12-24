| set, seed | arm | largest recall@10 | ef for 0.95 | code distances | times `fp32` | ef for 0.99 | code distances | times `fp32` | largest score error |
|---|---|---|---|---|---|---|---|---|---|
| gte-small-seed-1 | sq8 with rescore, fp32 build | 1.0000 | 20 | 397 | 1.00 | 60 | 767 | 1.00 | 0.0000 |
| gte-small-seed-1 | sq8 centered with rescore, fp32 build | 1.0000 | 20 | 397 | 1.00 | 60 | 766 | 1.00 | 0.0000 |
| gte-small-seed-1 | sq8Only, fp32 build | 0.9201 | not reached | - | - | not reached | - | - | 0.0022 |
| gte-small-seed-1 | sq8Only centered, fp32 build | 0.9798 | 30 | 499 | 1.26 | not reached | - | - | 0.0006 |
| gte-small-seed-1 | sq8 with rescore, build on codes | 1.0000 | 20 | 399 | 1.00 | 60 | 766 | 1.00 | 0.0000 |
| gte-small-seed-1 | sq8 centered with rescore, build on codes | 1.0000 | 20 | 398 | 1.00 | 60 | 767 | 1.00 | 0.0000 |
