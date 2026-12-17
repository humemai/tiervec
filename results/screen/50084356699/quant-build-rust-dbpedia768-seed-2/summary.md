runs: 1

What each folder holds (the job name is the matrix entry; dim is what the program wrote to arm.tsv)
| Run | rows | dim | seed | data sha256 (vectors, first 12) |
|---|---|---|---|---|
| dbpedia768-seed-2 | 100000 | 768 | 2 | 5e958402e14d |

The kernel that ran in each arm and the CPU (written by the program)
| Run | Arch | CPU | fp32 kernel | fp16 kernel | sq8 kernel | sq8sym kernel |
|---|---|---|---|---|---|---|
| dbpedia768-seed-2 | x86_64 | AMD EPYC 9V45 96-Core Processor | avx2-fma | f16c | avx2-fma | avxvnni |

## Architecture x86_64, kernels fp32 avx2-fma, fp16 f16c, sq8 avx2-fma, sq8sym avxvnni: 1 runs

Per run
| Run | Arm | Bar 1 largest deficit | Bar 2 build time ratio | Bar 3 bytes ratio | Bars held |
|---|---|---|---|---|---|
| dbpedia768-seed-2 | fp16 | 0.0004 | 2.04 | 0.500 | 1,3 |
| dbpedia768-seed-2 | sq8 | 0.0008 | 2.06 | 0.254 | 1,3 |
| dbpedia768-seed-2 | sq8sym | 0.0008 | 0.49 | 0.255 | 1,2,3 |

Runs where each bar held
| Arm | Bar 1 | Bar 2 | Bar 3 | Verdict |
|---|---|---|---|---|
| fp16 | 1 of 1 | 0 of 1 | 1 of 1 | miss |
| sq8 | 1 of 1 | 0 of 1 | 1 of 1 | miss |
| sq8sym | 1 of 1 | 1 of 1 | 1 of 1 | pass |

Reported, not judged: first ef that reaches recall 0.95 and 0.99, build seconds, heap after the build, heap peak (bytes)
| Run | Arm | ef at 0.95 | ef at 0.99 | build s | heap after build | heap peak |
|---|---|---|---|---|---|---|
| dbpedia768-seed-2 | fp32 | 60 | 140 | 79.90 | 752218112 | 1870274560 |
| dbpedia768-seed-2 | fp16 | 60 | 140 | 162.78 | 752582656 | 1870610432 |
| dbpedia768-seed-2 | sq8 | 60 | 140 | 164.33 | 752816128 | 1870184448 |
| dbpedia768-seed-2 | sq8sym | 60 | 140 | 39.36 | 752140288 | 1871003648 |

Means over the runs against fp32 (reported)
fp16: build time 2.04 to 2.04 (mean 2.04); heap after build 1.000 to 1.000; heap peak 1.000 to 1.000
sq8: build time 2.06 to 2.06 (mean 2.06); heap after build 1.001 to 1.001; heap peak 1.000 to 1.000
sq8sym: build time 0.49 to 0.49 (mean 0.49); heap after build 1.000 to 1.000; heap peak 1.000 to 1.000
