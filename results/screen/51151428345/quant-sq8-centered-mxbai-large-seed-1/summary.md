| set, seed | arm | largest recall@10 | ef for 0.95 | code distances | times `fp32` | ef for 0.99 | code distances | times `fp32` | largest score error |
|---|---|---|---|---|---|---|---|---|---|
| mxbai-large-seed-1 | sq8 with rescore, fp32 build | 0.9998 | 20 | 491 | 1.00 | 60 | 1041 | 1.00 | 0.0000 |
| mxbai-large-seed-1 | sq8 centered with rescore, fp32 build | 0.9997 | 20 | 491 | 1.00 | 60 | 1041 | 1.00 | 0.0000 |
| mxbai-large-seed-1 | sq8Only, fp32 build | 0.9942 | 20 | 491 | 1.00 | 80 | 1298 | 1.25 | 0.0017 |
| mxbai-large-seed-1 | sq8Only centered, fp32 build | 0.9976 | 20 | 491 | 1.00 | 80 | 1298 | 1.25 | 0.0008 |
| mxbai-large-seed-1 | sq8 with rescore, build on codes | 0.9999 | 20 | 491 | 1.00 | 60 | 1041 | 1.00 | 0.0000 |
| mxbai-large-seed-1 | sq8 centered with rescore, build on codes | 0.9998 | 20 | 490 | 1.00 | 60 | 1040 | 1.00 | 0.0000 |
