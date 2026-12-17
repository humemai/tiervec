runs: 1

What each folder holds (the job name is the matrix entry; dim is what the program wrote to arm.tsv)
| Run | rows | dim | seed | data sha256 (vectors, first 12) |
|---|---|---|---|---|
| dbpedia768-seed-1 | 100000 | 768 | 1 | 5e958402e14d |

The kernel that ran in each arm and the CPU (written by the program)
| Run | Arch | CPU | fp32 kernel | fp16 kernel | sq8 kernel | sq8sym kernel |
|---|---|---|---|---|---|---|
| dbpedia768-seed-1 | aarch64 | aarch64 implementer 0x41 part 0xd49 | neon | portable | neon | neon-dotprod |

## Architecture aarch64, kernels fp32 neon, fp16 portable, sq8 neon, sq8sym neon-dotprod: 1 runs

Per run
| Run | Arm | Bar 1 largest deficit | Bar 2 build time ratio | Bar 3 bytes ratio | Bars held |
|---|---|---|---|---|---|
| dbpedia768-seed-1 | fp16 | 0.0001 | 6.24 | 0.500 | 1,3 |
| dbpedia768-seed-1 | sq8 | 0.0000 | 1.95 | 0.254 | 1,2,3 |
| dbpedia768-seed-1 | sq8sym | 0.0000 | 0.44 | 0.255 | 1,2,3 |

Runs where each bar held
| Arm | Bar 1 | Bar 2 | Bar 3 | Verdict |
|---|---|---|---|---|
| fp16 | 1 of 1 | 0 of 1 | 1 of 1 | miss |
| sq8 | 1 of 1 | 1 of 1 | 1 of 1 | pass |
| sq8sym | 1 of 1 | 1 of 1 | 1 of 1 | pass |

Reported, not judged: first ef that reaches recall 0.95 and 0.99, build seconds, heap after the build, heap peak (bytes)
| Run | Arm | ef at 0.95 | ef at 0.99 | build s | heap after build | heap peak |
|---|---|---|---|---|---|---|
| dbpedia768-seed-1 | fp32 | 60 | 140 | 168.98 | 752230400 | 1869844480 |
| dbpedia768-seed-1 | fp16 | 40 | 140 | 1054.71 | 750522368 | 1870290944 |
| dbpedia768-seed-1 | sq8 | 40 | 140 | 329.04 | 752148480 | 1869770752 |
| dbpedia768-seed-1 | sq8sym | 40 | 140 | 73.79 | 751763456 | 1870389248 |

Means over the runs against fp32 (reported)
fp16: build time 6.24 to 6.24 (mean 6.24); heap after build 0.998 to 0.998; heap peak 1.000 to 1.000
sq8: build time 1.95 to 1.95 (mean 1.95); heap after build 1.000 to 1.000; heap peak 1.000 to 1.000
sq8sym: build time 0.44 to 0.44 (mean 0.44); heap after build 0.999 to 0.999; heap peak 1.000 to 1.000
