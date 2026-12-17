runs: 1

What each folder holds (the job name is the matrix entry; dim is what the program wrote to arm.tsv)
| Run | rows | dim | seed | data sha256 (vectors, first 12) |
|---|---|---|---|---|
| dbpedia768-seed-2 | 100000 | 768 | 2 | 5e958402e14d |

The kernel that ran in each arm and the CPU (written by the program)
| Run | Arch | CPU | fp32 kernel | fp16 kernel | sq8 kernel | sq8sym kernel |
|---|---|---|---|---|---|---|
| dbpedia768-seed-2 | aarch64 | aarch64 implementer 0x41 part 0xd49 | neon | portable | neon | neon-dotprod |

## Architecture aarch64, kernels fp32 neon, fp16 portable, sq8 neon, sq8sym neon-dotprod: 1 runs

Per run
| Run | Arm | Bar 1 largest deficit | Bar 2 build time ratio | Bar 3 bytes ratio | Bars held |
|---|---|---|---|---|---|
| dbpedia768-seed-2 | fp16 | 0.0004 | 5.95 | 0.500 | 1,3 |
| dbpedia768-seed-2 | sq8 | 0.0008 | 1.85 | 0.254 | 1,2,3 |
| dbpedia768-seed-2 | sq8sym | 0.0008 | 0.41 | 0.255 | 1,2,3 |

Runs where each bar held
| Arm | Bar 1 | Bar 2 | Bar 3 | Verdict |
|---|---|---|---|---|
| fp16 | 1 of 1 | 0 of 1 | 1 of 1 | miss |
| sq8 | 1 of 1 | 1 of 1 | 1 of 1 | pass |
| sq8sym | 1 of 1 | 1 of 1 | 1 of 1 | pass |

Reported, not judged: first ef that reaches recall 0.95 and 0.99, build seconds, heap after the build, heap peak (bytes)
| Run | Arm | ef at 0.95 | ef at 0.99 | build s | heap after build | heap peak |
|---|---|---|---|---|---|---|
| dbpedia768-seed-2 | fp32 | 60 | 140 | 178.59 | 750825472 | 1869860864 |
| dbpedia768-seed-2 | fp16 | 60 | 140 | 1061.77 | 752496640 | 1870303232 |
| dbpedia768-seed-2 | sq8 | 60 | 140 | 330.50 | 752209920 | 1869451264 |
| dbpedia768-seed-2 | sq8sym | 60 | 140 | 73.33 | 751652864 | 1870516224 |

Means over the runs against fp32 (reported)
fp16: build time 5.95 to 5.95 (mean 5.95); heap after build 1.002 to 1.002; heap peak 1.000 to 1.000
sq8: build time 1.85 to 1.85 (mean 1.85); heap after build 1.002 to 1.002; heap peak 1.000 to 1.000
sq8sym: build time 0.41 to 0.41 (mean 0.41); heap after build 1.001 to 1.001; heap peak 1.000 to 1.000
