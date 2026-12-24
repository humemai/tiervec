fair-752-100k-clean-20261224 (humemai/tiervec#752): one clean comparison at 100,000 vectors, 768 dimensions, every candidate: the write stream (100,000 operations) and the aging stream (810,000).
Candidates: the tiervec versions of versions.tsv (1 to 6), and faiss, diskann3, vsag, qdrant (TurboQuant 8 bit), and rabitq. One driver (DRIVER_SHA, with tiervec's adapter) and one adapter commit (ADAPTERS_SHA) for every run.

THE REPEAT RULE, written before any run
- Every candidate gets 3 valid runs of each test (r1, r2, r3).
- If max/min - 1 over the three is above 5% for search p50, back-to-back search p50, search p99, add p50, update p50, build s, CPU s per 1,000 operations, or peak own memory, it gets r4 and r5. For times under 0.1 ms the 5% rule does not apply when the difference is under 0.01 ms.
- The slowest operation does not ask for more runs (it is one event). The table shows its median and its worst value.
- Stop at 5. A figure that is still spread is shown as the median with the lowest and highest run, and marked "varies".
- Only a run that failed from an outside cause (host restart, stopped job, no result row through no fault of the library) is replaced. A run is never replaced because of its numbers. A library's own crash or missed limit counts as its result.
summary prints which candidates need r4 and r5, and by which measure.
How the kit applies the second point of the last rule: a run that was killed or stopped from outside (also by the claim's memory limit) writes no RAN and its label is run again. A crash of the program writes RAN and counts. A run that stops far behind the stream counts, and its figures are not in the medians.

The settings step (the five other libraries). settings.tsv holds any number of settings for a library (name, library, params): the first round's six of each, with TurboQuant in place of int8 for qdrant, run again because the adapters were repaired: each once, on the first round's development rows and stream (100,000 rows, 60,000 operations, seed 2, 4 cpu on performance cores, 3 threads), and picked by the first round's rule (pick.py, the same file). It is not a second tuning. tiervec's versions are not picked.
More settings (faiss and vsag also have a form with a 1-bit check before the 8-bit distance) are added as further lines of settings.tsv, named <library>-s7 and so on, before the first run of pick: the same rule then sees all settings of the library, so such a library has more of them than the others. Then write SHA256SUMS again (below), build with the adapters that know them, and run their <setting>-write labels.
Under TurboQuant the adapter does not use `quantile`, so qdrant-s1, qdrant-s4, and qdrant-s5 are one and the same setting.

Data of the main runs (the step data checks it and prints it).
- Rows 7,000,000 to 7,699,999 of wikipedia_base_prefix10M.bin. Used elsewhere: rows 0 to 4,752,193 (tuning, the earlier runs, the 1,000,000 aging) and 5,000,000 to 6,599,999 (the 1,000,000 final).
- Scored queries: old queries 500 to 999 (the write stream scores the first 100). Queries that choose the effort: old queries 1000 to 1999. Used elsewhere: scored 0 to 499 and 2000 to 2099, effort 3000 to 3999 and 4000 to 4999.
- Seed 3 for the streams of the main runs.
The settings step and the smoke use the development rows (wikipedia_base_prefix1M.bin) and the old query file, never the rows of the main runs.

Equal resources. Every candidate gets the same claim within a test: 2 cpu, the same core type, memory_gb 5, expect_gb 2.5, the same 2 threads for build and maintenance, and the same disk (WORK). The settings step is the same for all of its runs: 4 cpu performance, 3 threads, memory_gb 5, expect_gb 2.5. A timed run refuses a claim with another memory_gb or expect_gb, or a control group whose memory limit differs (MEM_GB, EXPECT_GB in config.env). env.txt records them, and summary says for each table whether all its runs had equal resources, and shows for each run how often and how long the 2-core limit held it back and the mean load of the other programs.

Main runs: the driver chooses the effort by the same rule for all. The core type is in the label (-p- performance, -e- efficiency), and a table never mixes core types. The labels are queued in the order that the step order prints. Plan: write on performance cores, 4 lanes; aging on efficiency cores, 6 lanes.

Labels, in order
  build                            4 cpu, 8 GB (expected 5), about 20 min
  data                             2 cpu, 4 GB (expected 2), about 5 min
  truth-dev                        4 cpu, 5 GB (expected 2), under 5 min
  <setting>-write, one for each line of settings.tsv (30 now: <library>-s1..s6-write)
                                   4 cpu performance, 5 GB (expect 2.5), about 7 min each, at most two at once
  pick                             1 cpu, 1 GB
  truth                            4 cpu, 5 GB (expected 2), under 10 min
  truth-aging                      4 cpu, 8 GB (expected 5), about 20 min
  smoke                            2 cpu, 5 GB (expected 2), about 5 min a candidate (30 to 60 min)
  order                            1 cpu, 1 GB: the groups of each test, so that every name has a similar mix of neighbours
  <name>-write-p-r1..r3            2 cpu performance, 5 GB (expected 2.5), about 12 min each
  <name>-aging-e-r1..r3            2 cpu efficiency, 5 GB (expected 2.5), about 1 h each
  summary                          1 cpu, 1 GB; then the r4 and r5 that it names, and summary again
The times and the expected memory are estimates from the paced stream lengths and the sizes, not measured at this size.

versions.tsv is not under SHA256SUMS: a version can be added later (then build, smoke, and its labels). A changed line needs a new name.
Pins: config.env. Change DRIVER_SHA or ADAPTERS_SHA only before the first run, then: sha256sum README.txt config.env run_ab.sh data.py order.py pick.py settings.tsv summary.py > SHA256SUMS
Third-party code is read from the work folder of fair-752-1m-20261224 (EX63: /bulk/tk/fair-752-work2), read only: the FAISS install, the vsag build, and the RaBitQ-Library sources (copied, then built here). Work folder: /bulk/tk/fair-752-clean-work. Disk: the two data files 2.7 GB, the aging pool about 1.5 GB, builds about 5 GB, and the saved indexes of running runs: keep 30 GB free.
