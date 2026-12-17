runs: 1

What each folder holds (the job name is the matrix entry; dim is what the program wrote to arm.tsv)
| Run | rows | dim | seed | data sha256 (vectors, first 12) |
|---|---|---|---|---|
| dbpedia1536-seed-1 | 100000 | 1536 | 1 | 5e958402e14d |

The kernel that ran in each arm and the CPU (written by the program)
| Run | Arch | CPU | fp32 kernel | fp16 kernel | sq8 kernel | sq8sym kernel |
|---|---|---|---|---|---|---|
| dbpedia1536-seed-1 | x86_64 | AMD EPYC 9V45 96-Core Processor | avx2-fma | f16c | avx2-fma | avxvnni |

## Architecture x86_64, kernels fp32 avx2-fma, fp16 f16c, sq8 avx2-fma, sq8sym avxvnni: 1 runs

Per run
| Run | Arm | Bar 1 largest deficit | Bar 2 build time ratio | Bar 3 bytes ratio | Bars held |
|---|---|---|---|---|---|
| dbpedia1536-seed-1 | fp16 | 0.0001 | 2.03 | 0.500 | 1,3 |
| dbpedia1536-seed-1 | sq8 | 0.0006 | 2.10 | 0.252 | 1,3 |
| dbpedia1536-seed-1 | sq8sym | 0.0006 | 0.49 | 0.253 | 1,2,3 |

Runs where each bar held
| Arm | Bar 1 | Bar 2 | Bar 3 | Verdict |
|---|---|---|---|---|
| fp16 | 1 of 1 | 0 of 1 | 1 of 1 | miss |
| sq8 | 1 of 1 | 0 of 1 | 1 of 1 | miss |
| sq8sym | 1 of 1 | 1 of 1 | 1 of 1 | pass |

Reported, not judged: first ef that reaches recall 0.95 and 0.99, build seconds, heap after the build, heap peak (bytes)
| Run | Arm | ef at 0.95 | ef at 0.99 | build s | heap after build | heap peak |
|---|---|---|---|---|---|---|
| dbpedia1536-seed-1 | fp32 | 60 | 140 | 177.32 | 1443266560 | 3658878976 |
| dbpedia1536-seed-1 | fp16 | 60 | 140 | 360.37 | 1443840000 | 3658846208 |
| dbpedia1536-seed-1 | sq8 | 60 | 140 | 372.01 | 1443119104 | 3658592256 |
| dbpedia1536-seed-1 | sq8sym | 60 | 140 | 86.73 | 1442873344 | 3658899456 |

Means over the runs against fp32 (reported)
fp16: build time 2.03 to 2.03 (mean 2.03); heap after build 1.000 to 1.000; heap peak 1.000 to 1.000
sq8: build time 2.10 to 2.10 (mean 2.10); heap after build 1.000 to 1.000; heap peak 1.000 to 1.000
sq8sym: build time 0.49 to 0.49 (mean 0.49); heap after build 1.000 to 1.000; heap peak 1.000 to 1.000
