| set, seed | arm | largest recall@10 | ef for 0.95 | code distances | times `fp32` | ef for 0.99 | code distances | times `fp32` | largest score error |
|---|---|---|---|---|---|---|---|---|---|
| mxbai-large-seed-3 | sq8 with rescore, fp32 build | 0.9999 | 20 | 492 | 1.00 | 40 | 775 | 1.00 | 0.0000 |
| mxbai-large-seed-3 | sq8 centered with rescore, fp32 build | 1.0000 | 20 | 492 | 1.00 | 40 | 775 | 1.00 | 0.0000 |
| mxbai-large-seed-3 | sq8Only, fp32 build | 0.9943 | 20 | 492 | 1.00 | 80 | 1298 | 1.67 | 0.0017 |
| mxbai-large-seed-3 | sq8Only centered, fp32 build | 0.9979 | 20 | 492 | 1.00 | 60 | 1041 | 1.34 | 0.0008 |
| mxbai-large-seed-3 | sq8 with rescore, build on codes | 1.0000 | 20 | 492 | 1.00 | 60 | 1043 | 1.34 | 0.0000 |
| mxbai-large-seed-3 | sq8 centered with rescore, build on codes | 0.9999 | 20 | 493 | 1.00 | 60 | 1042 | 1.34 | 0.0000 |
