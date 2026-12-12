# Wall time and memory of each OUT (laptop compare lane, 2 cores)

Measured: a timing probe, one round (fp32, sq8, aa) of `jvm-100k` (`smoke/probe-jvm-100k-1round.log`), run from a session shell on a build slot that a host tool moved to cores 0-3 (contended, P cores 2.1 GHz): sift128 100,000 rows 40 to 47 s per run (build 25 to 30 s), dbpedia768 100,000 rows 153 to 161 s per run (build 98 to 100 s), RSS peak 3.2 GB and 4.3 GB at heap 3 and 4 GB. The smokes at 20,000 rows are plumbing only.

Scaling (arithmetic): E cores at about 1.7 GHz, so each probe time x 1.5. Build time of the graph at 10x the rows x 13 (n log n, a deeper graph at the same `efConstruction`); the search sweep x 1.3; data load about 20 s.

| OUT | per run (probe, 100k) | per run, scaled | runs | est_hours | memory_gb | notes |
| --- | --- | --- | --- | ---: | ---: | --- |
| `jvm-100k` | 43 s + 158 s | (43 + 158) x 1.5 = 300 s per arm-pair-cell | 3 arms x 2 cells x 10 to 14 rounds | 4 (2.5 typical, 3.5 at the cap of 14 rounds) | 6 | heap 4 GB + JVM |
| `jvm-1m-sift` | 30 s build, 13 s search | (30 x 13 + 13 x 1.3 + 20) x 1.5 = 650 s | 3 x 5 to 8 rounds = 15 to 24 | 5 (2.7 to 4.3) | 10 | heap 8 GB |
| `jvm-1m-dbp-a` | 98 s build, 55 s search | (98 x 13 + 55 x 1.3 + 20) x 1.5 = 2,040 s = 34 min | 3 x 3 rounds = 9 | 6 (5.1) | 20 | heap 18 GB (amendment 1: 14 GB refused the sq8 rebuild) |
| `jvm-1m-dbp-b` | same | same | 3 x 2 rounds = 6 | 4 (3.4) | 18 | |
| `jvm-1m-dbp-c` | same | same | 3 x up to 3 rounds = up to 9 | 6 (5.1), only if the merged report of a and b has fewer than 5 clean rounds | 18 | |
| `nat-100k`, `nat-1m-sift`, `nat-1m-dbp-a/-b/-c` | not probed (smoke only) | assumed equal to the JVM | as above | as the JVM labels (the first native label also builds the image, 2 min 7 s at the smoke, once) | 6, 10, 18, 18, 18 | the native speed at scale is not measured; a first native label that runs much longer than its JVM twin is the signal to re-plan |

The 999,000-row dbpedia768 cell would take about 8.8 h (5 rounds) to 14 h (8 rounds) in one job, which does not fit 12 h with a margin, hence the three labels (rounds 1-3, 4-5, 6-8); `judge.py merge DEST OUT_A OUT_B ...` then `judge.py report DEST <label>` report the cell. Every label above is under 7 h with the margin of 1.5 already in it; none is under a 12 h deadline by less than 5 h.

Memory: `memory_gb` is the heap plus 2 to 4 GB of JVM or native overhead (probe: RSS peak 4.27 GB at heap 4 GB). The laptop has 30 GB in total, about 15 to 17 GB available at the smoke time: 18 GB for the dbpedia768 1M labels needs the owner's programs to leave room, and is the label most likely to be refused by the Worker's memory gate.
