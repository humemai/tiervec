fair-752-clean-20261224 (humemai/tiervec#752): one clean comparison at 100,000 and 1,000,000 vectors (label part 100k, 1m), 768 dimensions, every candidate, write stream and aging stream. It replaces fair-752-1m-final-20261224 and fair-752-aging-1m-20261224. It runs unchanged on EX63 and on the mini. A later size (10m, write only) is a further block in config.env; it is not built.
Candidates: the tiervec versions of versions.tsv (1 to 6), and faiss, diskann3, vsag, qdrant (TurboQuant 8 bit), and rabitq. One driver (DRIVER_SHA, with tiervec's adapter) and one adapter commit (ADAPTERS_SHA) for every run.

THE REPEAT RULE, written before any run
- Every candidate gets 3 valid runs of each test (r1, r2, r3).
- If max/min - 1 over the three is above 5% for back-to-back search p50, back-to-back search p99, add p50, update p50, build s, CPU s per 1,000 operations, or peak own memory, it gets r4 and r5. For times under 0.1 ms the 5% rule does not apply when the difference is under 0.01 ms.
- The slowest operation does not ask for more runs (it is one event). The table shows its median and its worst value.
- Stop at 5. A figure that is still spread is shown as the median with the lowest and highest run, and marked "varies".
- Only a run that failed from an outside cause (host restart, stopped job, no result row through no fault of the library) is replaced. A run is never replaced because of its numbers. A library's own crash or missed limit counts as its result.
The search time of the comparison is the back-to-back one (the searches at the checkpoints, nothing else going on). The search times inside the paced stream are shown apart and never ask for more runs.
summary prints which candidates need r4 and r5, and by which measure.
How the kit applies the second point of the last rule: a run that was killed or stopped from outside (also by the claim's memory limit) writes no RAN and its label is run again, as does one that the disk failed. A crash of the program writes RAN and counts. A run that stops far behind the stream counts, and its figures are not in the medians.

THE STOP RULE after round 1, written before any run (it lets a clear loser be stopped; nothing is stopped by itself)
Within one table (size, test, host, core type), after every candidate has its round 1: a candidate may be left out of rounds 2 and 3 if its run did not get to the end, or if another candidate has at least its lowest recall (within 0.005) and its back-to-back search p50, CPU per 1,000 operations, and peak own memory are each at most two thirds of this one's. summary prints which. A stopped candidate keeps its row, with 1 run.

The settings step (the five other libraries). settings.tsv holds any number of settings for a library (name, library, params): the first round's six of each, with TurboQuant in place of int8 for qdrant, run again because the adapters were repaired: each once, on the first round's development rows and stream (100,000 rows, 60,000 operations, seed 2, 4 cpu on performance cores, 3 threads), and picked by the first round's rule (pick.py, the same file). It is not a second tuning. tiervec's versions are not picked.
More settings (faiss and vsag also have a form with a 1-bit check before the 8-bit distance) are added as further lines of settings.tsv, named <library>-s7 and so on, before the first run of pick: the same rule then sees all settings of the library, so such a library has more of them than the others. Then write SHA256SUMS again (below), build with the adapters that know them, and run their <setting>-write labels.
Under TurboQuant the adapter does not use `quantile`, so qdrant-s1, qdrant-s4, and qdrant-s5 are one and the same setting.

It runs on EX63 only (PICK_HOST), at 100,000 rows; its results/pick folder is copied into the kit on the mini. Both sizes use the same picked settings, as the first round did.

Data of the main runs (the step data checks it and prints it), the same for both sizes.
- Rows 5,000,000 to 9,799,999 of wikipedia_base_prefix10M.bin: a stream takes them from the first one on. Used earlier: rows 0 to 4,752,193. (The kit fair-752-1m-final-20261224, which this one replaces, planned rows 5,000,000 to 6,599,999; if it made timed runs, those rows were seen by them, though nothing was tuned on them.)
- Scored queries: old queries 500 to 999 (the write stream scores the first 100). Queries that choose the effort: old queries 1000 to 1999. Used elsewhere: scored 0 to 499, effort 4000 to 4999 (and 2000 to 2099, 3000 to 3999 planned by the replaced kit).
- Seed 3 for the streams. Rows, queries, operations, and the scored count are settings in config.env.
The settings step and the smoke use the development rows (wikipedia_base_prefix1M.bin) and the old query file, never the rows of the main runs.
The write stream is 1.1 times as many operations as rows (110,000 and 1,100,000): dead rows end at about 27 percent of all rows, above 25.

Equal resources. Within a table every candidate has the same claim: 2 cpu, the same core type, the same memory_gb and expect_gb, the same 2 threads for build and maintenance, and the same disk (WORK). A timed run refuses a claim with another memory_gb or expect_gb, or a control group whose memory limit differs. env.txt records them; summary says for each table whether all runs had equal resources, and shows for each run how often and how long the 2-core limit held it back and the mean load of the other programs.
memory_gb / expect_gb: 100k 5 / 2.5 (both tests); 1m 16 / 8 (both tests; room for a RaBitQ rebuild, an estimate until its repair gives the figure: change config.env before the first run).

What runs where (PLAN in config.env; the step order prints each host's rounds and groups)
  EX63   4 lanes on performance cores: 1m write     6 lanes on efficiency cores: 1m aging
  mini   6 lanes on performance cores: 100k write   4 lanes on efficiency cores: 100k aging
Round 1 of everything in a block, then round 2, then round 3; each candidate has changing neighbours. A table never mixes hosts, sizes, or core types. The labels allow any block on either host. On the mini a performance core has two threads.

To come with a new driver (not in this frame): 1,000 scored queries, row and query ranges as driver arguments, effort by bisection, its own write length, and other figures. summary.py reads every field of a result line at its top.

Labels, in order (on each host: build, data, the truth files of its blocks, smoke, order, the runs, summary)
  build                            4 cpu, 16 GB (expect 10), 1 to 2 h (FAISS, OpenBLAS, and VSAG from source)
  data                             2 cpu, 4 GB (expect 2), about 10 min; writes 14.7 GB
  truth-dev (EX63)                 4 cpu, 5 GB (expect 2), under 5 min
  <setting>-write (EX63)           one for each line of settings.tsv (30 now): 4 cpu performance, 5 GB (expect 2.5), about 8 min, at most two at once
  pick (EX63)                      1 cpu, 1 GB
  truth-100k, truth-aging-100k     4 cpu, 8 GB (expect 5), under 30 min together
  truth-1m, truth-aging-1m         4 cpu, 16 GB (expect 8), about 1 h and 2 h
  smoke                            2 cpu, 5 GB (expect 2.5), about 5 min a candidate
  order                            1 cpu, 1 GB
  <name>-100k-write-<c>-r1..r3     2 cpu, 5 GB (expect 2.5), about 15 min
  <name>-100k-aging-<c>-r1..r3     2 cpu, 5 GB (expect 2.5), about 1 h
  <name>-1m-write-<c>-r1..r3       2 cpu, 16 GB (expect 8), about 1.8 h
  <name>-1m-aging-<c>-r1..r3       2 cpu, 16 GB (expect 8), about 8 h
  summary                          1 cpu, 1 GB; then the r4 and r5 that it names, and summary again
The times and the expected memory are estimates from the paced stream lengths (200 operations a second, aging 300) and the sizes, not measured at these sizes. summary reads results/ and peers/<host>/: copy the other host's results folder to peers/<host>/ first.

versions.tsv is not under SHA256SUMS: a version can be added later (then build, smoke, and its labels). A changed line needs a new name.
Pins: config.env. Change it only before the first run, then: sha256sum README.txt config.env run_ab.sh data.py order.py pick.py settings.tsv summary.py > SHA256SUMS
FAISS (with OpenBLAS), VSAG, and RaBitQ-Library are fetched at their pinned commits and built again in the kit's own work folder, at x86-64-v3 as every candidate; nothing is taken from an earlier round. build needs the network, git, cmake or uvx, g++, make, and patch. It then runs adapters/check-cpu.sh on all candidates and refuses when one is not at the common level; results/build/cpu.txt records the compiler flags and what each library chose at run time, and summary appends it.
Work folder: /bulk/tk/fair-752-clean-work (the mini: ~/build-scratch/fair-752-clean-work). Free disk: EX63 130 GB (data 15, aging pools 16, builds 15, saved indexes of ten 1m runs), the mini 50 GB.
