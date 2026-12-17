runs: 1

What each folder holds (the job name is the matrix entry; dim is what the program wrote to arm.tsv)
| Run | rows | dim | seed | data sha256 (vectors, first 12) |
|---|---|---|---|---|
| dbpedia768-seed-3 | 100000 | 768 | 3 | 5e958402e14d |

The kernel that ran in each arm and the CPU (written by the program)
| Run | Arch | CPU | fp32 kernel | fp16 kernel | sq8 kernel | sq8sym kernel |
|---|---|---|---|---|---|---|
| dbpedia768-seed-3 | x86_64 | Intel(R) Xeon(R) 6975P-C | avx2-fma | f16c | avx2-fma | avxvnni |

## Architecture x86_64, kernels fp32 avx2-fma, fp16 f16c, sq8 avx2-fma, sq8sym avxvnni: 1 runs

Per run
| Run | Arm | Bar 1 largest deficit | Bar 2 build time ratio | Bar 3 bytes ratio | Bars held |
|---|---|---|---|---|---|
| dbpedia768-seed-3 | fp16 | 0.0009 | 2.26 | 0.500 | 1,3 |
| dbpedia768-seed-3 | sq8 | 0.0011 | 2.36 | 0.254 | 1,3 |
| dbpedia768-seed-3 | sq8sym | 0.0011 | 0.48 | 0.255 | 1,2,3 |

Runs where each bar held
| Arm | Bar 1 | Bar 2 | Bar 3 | Verdict |
|---|---|---|---|---|
| fp16 | 1 of 1 | 0 of 1 | 1 of 1 | miss |
| sq8 | 1 of 1 | 0 of 1 | 1 of 1 | miss |
| sq8sym | 1 of 1 | 1 of 1 | 1 of 1 | pass |

Reported, not judged: first ef that reaches recall 0.95 and 0.99, build seconds, heap after the build, heap peak (bytes)
| Run | Arm | ef at 0.95 | ef at 0.99 | build s | heap after build | heap peak |
|---|---|---|---|---|---|---|
| dbpedia768-seed-3 | fp32 | 60 | 140 | 92.85 | 752414720 | 1870536704 |
| dbpedia768-seed-3 | fp16 | 60 | 140 | 209.50 | 753115136 | 1870876672 |
| dbpedia768-seed-3 | sq8 | 60 | 140 | 218.84 | 752816128 | 1870548992 |
| dbpedia768-seed-3 | sq8sym | 60 | 140 | 44.75 | 753348608 | 1871155200 |

Means over the runs against fp32 (reported)
fp16: build time 2.26 to 2.26 (mean 2.26); heap after build 1.001 to 1.001; heap peak 1.000 to 1.000
sq8: build time 2.36 to 2.36 (mean 2.36); heap after build 1.001 to 1.001; heap peak 1.000 to 1.000
sq8sym: build time 0.48 to 0.48 (mean 0.48); heap after build 1.001 to 1.001; heap peak 1.000 to 1.000
