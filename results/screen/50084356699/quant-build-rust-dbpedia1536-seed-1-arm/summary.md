runs: 1

What each folder holds (the job name is the matrix entry; dim is what the program wrote to arm.tsv)
| Run | rows | dim | seed | data sha256 (vectors, first 12) |
|---|---|---|---|---|
| dbpedia1536-seed-1 | 100000 | 1536 | 1 | 5e958402e14d |

The kernel that ran in each arm and the CPU (written by the program)
| Run | Arch | CPU | fp32 kernel | fp16 kernel | sq8 kernel | sq8sym kernel |
|---|---|---|---|---|---|---|
| dbpedia1536-seed-1 | aarch64 | aarch64 implementer 0x41 part 0xd49 | neon | portable | neon | neon-dotprod |

## Architecture aarch64, kernels fp32 neon, fp16 portable, sq8 neon, sq8sym neon-dotprod: 1 runs

Per run
| Run | Arm | Bar 1 largest deficit | Bar 2 build time ratio | Bar 3 bytes ratio | Bars held |
|---|---|---|---|---|---|
| dbpedia1536-seed-1 | fp16 | 0.0001 | 8.21 | 0.500 | 1,3 |
| dbpedia1536-seed-1 | sq8 | 0.0006 | 2.37 | 0.252 | 1,3 |
| dbpedia1536-seed-1 | sq8sym | 0.0006 | 0.45 | 0.253 | 1,2,3 |

Runs where each bar held
| Arm | Bar 1 | Bar 2 | Bar 3 | Verdict |
|---|---|---|---|---|
| fp16 | 1 of 1 | 0 of 1 | 1 of 1 | miss |
| sq8 | 1 of 1 | 0 of 1 | 1 of 1 | miss |
| sq8sym | 1 of 1 | 1 of 1 | 1 of 1 | pass |

Reported, not judged: first ef that reaches recall 0.95 and 0.99, build seconds, heap after the build, heap peak (bytes)
| Run | Arm | ef at 0.95 | ef at 0.99 | build s | heap after build | heap peak |
|---|---|---|---|---|---|---|
| dbpedia1536-seed-1 | fp32 | 60 | 140 | 244.44 | 1443254272 | 3657449472 |
| dbpedia1536-seed-1 | fp16 | 60 | 140 | 2007.01 | 1444052992 | 3658493952 |
| dbpedia1536-seed-1 | sq8 | 60 | 140 | 580.51 | 1442414592 | 3657302016 |
| dbpedia1536-seed-1 | sq8sym | 60 | 140 | 109.14 | 1442582528 | 3658338304 |

Means over the runs against fp32 (reported)
fp16: build time 8.21 to 8.21 (mean 8.21); heap after build 1.001 to 1.001; heap peak 1.000 to 1.000
sq8: build time 2.37 to 2.37 (mean 2.37); heap after build 0.999 to 0.999; heap peak 1.000 to 1.000
sq8sym: build time 0.45 to 0.45 (mean 0.45); heap after build 1.000 to 1.000; heap peak 1.000 to 1.000
