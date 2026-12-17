runs: 1

What each folder holds (the job name is the matrix entry; dim is what the program wrote to arm.tsv)
| Run | rows | dim | seed | data sha256 (vectors, first 12) |
|---|---|---|---|---|
| dbpedia1536-seed-3 | 100000 | 1536 | 3 | 5e958402e14d |

The kernel that ran in each arm and the CPU (written by the program)
| Run | Arch | CPU | fp32 kernel | fp16 kernel | sq8 kernel | sq8sym kernel |
|---|---|---|---|---|---|---|
| dbpedia1536-seed-3 | aarch64 | aarch64 implementer 0x41 part 0xd49 | neon | portable | neon | neon-dotprod |

## Architecture aarch64, kernels fp32 neon, fp16 portable, sq8 neon, sq8sym neon-dotprod: 1 runs

Per run
| Run | Arm | Bar 1 largest deficit | Bar 2 build time ratio | Bar 3 bytes ratio | Bars held |
|---|---|---|---|---|---|
| dbpedia1536-seed-3 | fp16 | 0.0001 | 7.36 | 0.500 | 1,3 |
| dbpedia1536-seed-3 | sq8 | 0.0000 | 2.18 | 0.252 | 1,3 |
| dbpedia1536-seed-3 | sq8sym | 0.0000 | 0.42 | 0.253 | 1,2,3 |

Runs where each bar held
| Arm | Bar 1 | Bar 2 | Bar 3 | Verdict |
|---|---|---|---|---|
| fp16 | 1 of 1 | 0 of 1 | 1 of 1 | miss |
| sq8 | 1 of 1 | 0 of 1 | 1 of 1 | miss |
| sq8sym | 1 of 1 | 1 of 1 | 1 of 1 | pass |

Reported, not judged: first ef that reaches recall 0.95 and 0.99, build seconds, heap after the build, heap peak (bytes)
| Run | Arm | ef at 0.95 | ef at 0.99 | build s | heap after build | heap peak |
|---|---|---|---|---|---|---|
| dbpedia1536-seed-3 | fp32 | 60 | 200 | 275.90 | 1443573760 | 3657547776 |
| dbpedia1536-seed-3 | fp16 | 60 | 200 | 2030.88 | 1442631680 | 3658010624 |
| dbpedia1536-seed-3 | sq8 | 60 | 200 | 601.03 | 1439641600 | 3657318400 |
| dbpedia1536-seed-3 | sq8sym | 60 | 200 | 116.61 | 1441607680 | 3657973760 |

Means over the runs against fp32 (reported)
fp16: build time 7.36 to 7.36 (mean 7.36); heap after build 0.999 to 0.999; heap peak 1.000 to 1.000
sq8: build time 2.18 to 2.18 (mean 2.18); heap after build 0.997 to 0.997; heap peak 1.000 to 1.000
sq8sym: build time 0.42 to 0.42 (mean 0.42); heap after build 0.999 to 0.999; heap peak 1.000 to 1.000
