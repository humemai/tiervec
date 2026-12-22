| set, seed | arm | largest recall@10 | ef for 0.95 | code distances | times `fp32` | ef for 0.99 | code distances | times `fp32` | largest score error |
|---|---|---|---|---|---|---|---|---|---|
| minilm-seed-3 | sq8 with rescore, fp32 build | 0.9998 | 60 | 1162 | 1.00 | 200 | 2932 | 1.00 | 0.0000 |
| minilm-seed-3 | sq8 centered with rescore, fp32 build | 0.9998 | 60 | 1162 | 1.00 | 200 | 2932 | 1.00 | 0.0000 |
| minilm-seed-3 | sq8Only, fp32 build | 0.9947 | 60 | 1162 | 1.00 | 400 | 5080 | 1.73 | 0.0014 |
| minilm-seed-3 | sq8Only centered, fp32 build | 0.9946 | 60 | 1162 | 1.00 | 400 | 5080 | 1.73 | 0.0016 |
| minilm-seed-3 | sq8 with rescore, build on codes | 0.9999 | 40 | 871 | 0.75 | 200 | 2932 | 1.00 | 0.0000 |
| minilm-seed-3 | sq8 centered with rescore, build on codes | 0.9999 | 60 | 1162 | 1.00 | 200 | 2933 | 1.00 | 0.0000 |
