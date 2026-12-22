| set, seed | arm | largest recall@10 | ef for 0.95 | code distances | times `fp32` | ef for 0.99 | code distances | times `fp32` | largest score error |
|---|---|---|---|---|---|---|---|---|---|
| mxbai-large-seed-2 | sq8 with rescore, fp32 build | 0.9999 | 20 | 493 | 1.00 | 60 | 1044 | 1.00 | 0.0000 |
| mxbai-large-seed-2 | sq8 centered with rescore, fp32 build | 0.9999 | 20 | 493 | 1.00 | 60 | 1044 | 1.00 | 0.0000 |
| mxbai-large-seed-2 | sq8Only, fp32 build | 0.9943 | 20 | 493 | 1.00 | 100 | 1548 | 1.48 | 0.0017 |
| mxbai-large-seed-2 | sq8Only centered, fp32 build | 0.9978 | 20 | 493 | 1.00 | 60 | 1044 | 1.00 | 0.0008 |
| mxbai-large-seed-2 | sq8 with rescore, build on codes | 1.0000 | 20 | 492 | 1.00 | 60 | 1043 | 1.00 | 0.0000 |
| mxbai-large-seed-2 | sq8 centered with rescore, build on codes | 1.0000 | 20 | 492 | 1.00 | 60 | 1044 | 1.00 | 0.0000 |
