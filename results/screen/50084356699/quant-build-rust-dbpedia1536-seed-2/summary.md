runs: 1

What each folder holds (the job name is the matrix entry; dim is what the program wrote to arm.tsv)
| Run | rows | dim | seed | data sha256 (vectors, first 12) |
|---|---|---|---|---|
| dbpedia1536-seed-2 | 100000 | 1536 | 2 | 5e958402e14d |

The kernel that ran in each arm and the CPU (written by the program)
| Run | Arch | CPU | fp32 kernel | fp16 kernel | sq8 kernel | sq8sym kernel |
|---|---|---|---|---|---|---|
| dbpedia1536-seed-2 | x86_64 | Intel(R) Xeon(R) 6975P-C | avx2-fma | f16c | avx2-fma | avxvnni |

## Architecture x86_64, kernels fp32 avx2-fma, fp16 f16c, sq8 avx2-fma, sq8sym avxvnni: 1 runs

Per run
| Run | Arm | Bar 1 largest deficit | Bar 2 build time ratio | Bar 3 bytes ratio | Bars held |
|---|---|---|---|---|---|
| dbpedia1536-seed-2 | fp16 | 0.0001 | 2.27 | 0.500 | 1,3 |
| dbpedia1536-seed-2 | sq8 | 0.0028 | 2.41 | 0.252 | 1,3 |
| dbpedia1536-seed-2 | sq8sym | 0.0028 | 0.46 | 0.253 | 1,2,3 |

Runs where each bar held
| Arm | Bar 1 | Bar 2 | Bar 3 | Verdict |
|---|---|---|---|---|
| fp16 | 1 of 1 | 0 of 1 | 1 of 1 | miss |
| sq8 | 1 of 1 | 0 of 1 | 1 of 1 | miss |
| sq8sym | 1 of 1 | 1 of 1 | 1 of 1 | pass |

Reported, not judged: first ef that reaches recall 0.95 and 0.99, build seconds, heap after the build, heap peak (bytes)
| Run | Arm | ef at 0.95 | ef at 0.99 | build s | heap after build | heap peak |
|---|---|---|---|---|---|---|
| dbpedia1536-seed-2 | fp32 | 60 | 200 | 182.59 | 1444061184 | 3658899456 |
| dbpedia1536-seed-2 | fp16 | 60 | 200 | 413.82 | 1443688448 | 3658883072 |
| dbpedia1536-seed-2 | sq8 | 60 | 200 | 439.71 | 1443160064 | 3658313728 |
| dbpedia1536-seed-2 | sq8sym | 60 | 200 | 83.99 | 1443926016 | 3659042816 |

Means over the runs against fp32 (reported)
fp16: build time 2.27 to 2.27 (mean 2.27); heap after build 1.000 to 1.000; heap peak 1.000 to 1.000
sq8: build time 2.41 to 2.41 (mean 2.41); heap after build 0.999 to 0.999; heap peak 1.000 to 1.000
sq8sym: build time 0.46 to 0.46 (mean 0.46); heap after build 1.000 to 1.000; heap peak 1.000 to 1.000
