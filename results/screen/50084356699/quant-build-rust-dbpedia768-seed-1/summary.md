runs: 1

What each folder holds (the job name is the matrix entry; dim is what the program wrote to arm.tsv)
| Run | rows | dim | seed | data sha256 (vectors, first 12) |
|---|---|---|---|---|
| dbpedia768-seed-1 | 100000 | 768 | 1 | 5e958402e14d |

The kernel that ran in each arm and the CPU (written by the program)
| Run | Arch | CPU | fp32 kernel | fp16 kernel | sq8 kernel | sq8sym kernel |
|---|---|---|---|---|---|---|
| dbpedia768-seed-1 | x86_64 | AMD EPYC 9V45 96-Core Processor | avx2-fma | f16c | avx2-fma | avxvnni |

## Architecture x86_64, kernels fp32 avx2-fma, fp16 f16c, sq8 avx2-fma, sq8sym avxvnni: 1 runs

Per run
| Run | Arm | Bar 1 largest deficit | Bar 2 build time ratio | Bar 3 bytes ratio | Bars held |
|---|---|---|---|---|---|
| dbpedia768-seed-1 | fp16 | 0.0001 | 2.02 | 0.500 | 1,3 |
| dbpedia768-seed-1 | sq8 | 0.0000 | 2.05 | 0.254 | 1,3 |
| dbpedia768-seed-1 | sq8sym | 0.0000 | 0.50 | 0.255 | 1,2,3 |

Runs where each bar held
| Arm | Bar 1 | Bar 2 | Bar 3 | Verdict |
|---|---|---|---|---|
| fp16 | 1 of 1 | 0 of 1 | 1 of 1 | miss |
| sq8 | 1 of 1 | 0 of 1 | 1 of 1 | miss |
| sq8sym | 1 of 1 | 1 of 1 | 1 of 1 | pass |

Reported, not judged: first ef that reaches recall 0.95 and 0.99, build seconds, heap after the build, heap peak (bytes)
| Run | Arm | ef at 0.95 | ef at 0.99 | build s | heap after build | heap peak |
|---|---|---|---|---|---|---|
| dbpedia768-seed-1 | fp32 | 60 | 140 | 80.98 | 751575040 | 1870155776 |
| dbpedia768-seed-1 | fp16 | 40 | 140 | 163.69 | 752979968 | 1870700544 |
| dbpedia768-seed-1 | sq8 | 40 | 140 | 166.14 | 752611328 | 1870336000 |
| dbpedia768-seed-1 | sq8sym | 40 | 140 | 40.76 | 752623616 | 1871241216 |

Means over the runs against fp32 (reported)
fp16: build time 2.02 to 2.02 (mean 2.02); heap after build 1.002 to 1.002; heap peak 1.000 to 1.000
sq8: build time 2.05 to 2.05 (mean 2.05); heap after build 1.001 to 1.001; heap peak 1.000 to 1.000
sq8sym: build time 0.50 to 0.50 (mean 0.50); heap after build 1.001 to 1.001; heap peak 1.001 to 1.001
