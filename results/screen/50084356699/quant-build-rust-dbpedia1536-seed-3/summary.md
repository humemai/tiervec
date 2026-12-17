runs: 1

What each folder holds (the job name is the matrix entry; dim is what the program wrote to arm.tsv)
| Run | rows | dim | seed | data sha256 (vectors, first 12) |
|---|---|---|---|---|
| dbpedia1536-seed-3 | 100000 | 1536 | 3 | 5e958402e14d |

The kernel that ran in each arm and the CPU (written by the program)
| Run | Arch | CPU | fp32 kernel | fp16 kernel | sq8 kernel | sq8sym kernel |
|---|---|---|---|---|---|---|
| dbpedia1536-seed-3 | x86_64 | AMD EPYC 7763 64-Core Processor | avx2-fma | f16c | avx2-fma | avx2 |

## Architecture x86_64, kernels fp32 avx2-fma, fp16 f16c, sq8 avx2-fma, sq8sym avx2: 1 runs

Per run
| Run | Arm | Bar 1 largest deficit | Bar 2 build time ratio | Bar 3 bytes ratio | Bars held |
|---|---|---|---|---|---|
| dbpedia1536-seed-3 | fp16 | 0.0001 | 2.83 | 0.500 | 1,3 |
| dbpedia1536-seed-3 | sq8 | 0.0000 | 3.21 | 0.252 | 1,3 |
| dbpedia1536-seed-3 | sq8sym | 0.0000 | 0.50 | 0.253 | 1,2,3 |

Runs where each bar held
| Arm | Bar 1 | Bar 2 | Bar 3 | Verdict |
|---|---|---|---|---|
| fp16 | 1 of 1 | 0 of 1 | 1 of 1 | miss |
| sq8 | 1 of 1 | 0 of 1 | 1 of 1 | miss |
| sq8sym | 1 of 1 | 1 of 1 | 1 of 1 | pass |

Reported, not judged: first ef that reaches recall 0.95 and 0.99, build seconds, heap after the build, heap peak (bytes)
| Run | Arm | ef at 0.95 | ef at 0.99 | build s | heap after build | heap peak |
|---|---|---|---|---|---|---|
| dbpedia1536-seed-3 | fp32 | 60 | 200 | 198.80 | 1443246080 | 3658170368 |
| dbpedia1536-seed-3 | fp16 | 60 | 200 | 562.75 | 1443860480 | 3658862592 |
| dbpedia1536-seed-3 | sq8 | 60 | 200 | 637.59 | 1443831808 | 3658117120 |
| dbpedia1536-seed-3 | sq8sym | 60 | 200 | 98.64 | 1443983360 | 3658887168 |

Means over the runs against fp32 (reported)
fp16: build time 2.83 to 2.83 (mean 2.83); heap after build 1.000 to 1.000; heap peak 1.000 to 1.000
sq8: build time 3.21 to 3.21 (mean 3.21); heap after build 1.000 to 1.000; heap peak 1.000 to 1.000
sq8sym: build time 0.50 to 0.50 (mean 0.50); heap after build 1.001 to 1.001; heap peak 1.000 to 1.000
