runs: 1

What each folder holds (the job name is the matrix entry; dim is what the program wrote to arm.tsv)
| Run | rows | dim | seed | data sha256 (vectors, first 12) |
|---|---|---|---|---|
| dbpedia1536-seed-2 | 100000 | 1536 | 2 | 5e958402e14d |

The kernel that ran in each arm and the CPU (written by the program)
| Run | Arch | CPU | fp32 kernel | fp16 kernel | sq8 kernel | sq8sym kernel |
|---|---|---|---|---|---|---|
| dbpedia1536-seed-2 | aarch64 | aarch64 implementer 0x41 part 0xd49 | neon | portable | neon | neon-dotprod |

## Architecture aarch64, kernels fp32 neon, fp16 portable, sq8 neon, sq8sym neon-dotprod: 1 runs

Per run
| Run | Arm | Bar 1 largest deficit | Bar 2 build time ratio | Bar 3 bytes ratio | Bars held |
|---|---|---|---|---|---|
| dbpedia1536-seed-2 | fp16 | 0.0001 | 6.96 | 0.500 | 1,3 |
| dbpedia1536-seed-2 | sq8 | 0.0028 | 2.09 | 0.252 | 1,3 |
| dbpedia1536-seed-2 | sq8sym | 0.0028 | 0.41 | 0.253 | 1,2,3 |

Runs where each bar held
| Arm | Bar 1 | Bar 2 | Bar 3 | Verdict |
|---|---|---|---|---|
| fp16 | 1 of 1 | 0 of 1 | 1 of 1 | miss |
| sq8 | 1 of 1 | 0 of 1 | 1 of 1 | miss |
| sq8sym | 1 of 1 | 1 of 1 | 1 of 1 | pass |

Reported, not judged: first ef that reaches recall 0.95 and 0.99, build seconds, heap after the build, heap peak (bytes)
| Run | Arm | ef at 0.95 | ef at 0.99 | build s | heap after build | heap peak |
|---|---|---|---|---|---|---|
| dbpedia1536-seed-2 | fp32 | 60 | 200 | 291.36 | 1443860480 | 3657498624 |
| dbpedia1536-seed-2 | fp16 | 60 | 200 | 2027.88 | 1442709504 | 3658424320 |
| dbpedia1536-seed-2 | sq8 | 60 | 200 | 608.03 | 1441087488 | 3657449472 |
| dbpedia1536-seed-2 | sq8sym | 60 | 200 | 119.63 | 1443684352 | 3658362880 |

Means over the runs against fp32 (reported)
fp16: build time 6.96 to 6.96 (mean 6.96); heap after build 0.999 to 0.999; heap peak 1.000 to 1.000
sq8: build time 2.09 to 2.09 (mean 2.09); heap after build 0.998 to 0.998; heap peak 1.000 to 1.000
sq8sym: build time 0.41 to 0.41 (mean 0.41); heap after build 1.000 to 1.000; heap peak 1.000 to 1.000
