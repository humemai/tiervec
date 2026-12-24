| set, seed | arm | largest recall@10 | ef for 0.95 | code distances | times `fp32` | ef for 0.99 | code distances | times `fp32` | largest score error |
|---|---|---|---|---|---|---|---|---|---|
| minilm-seed-2 | sq8 with rescore, fp32 build | 1.0000 | 60 | 1156 | 1.00 | 200 | 2931 | 1.00 | 0.0000 |
| minilm-seed-2 | sq8 centered with rescore, fp32 build | 1.0000 | 60 | 1156 | 1.00 | 200 | 2931 | 1.00 | 0.0000 |
| minilm-seed-2 | sq8Only, fp32 build | 0.9949 | 60 | 1156 | 1.00 | 280 | 3828 | 1.31 | 0.0014 |
| minilm-seed-2 | sq8Only centered, fp32 build | 0.9948 | 60 | 1156 | 1.00 | 280 | 3829 | 1.31 | 0.0016 |
| minilm-seed-2 | sq8 with rescore, build on codes | 1.0000 | 60 | 1156 | 1.00 | 200 | 2931 | 1.00 | 0.0000 |
| minilm-seed-2 | sq8 centered with rescore, build on codes | 1.0000 | 60 | 1157 | 1.00 | 200 | 2931 | 1.00 | 0.0000 |
