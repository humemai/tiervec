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

THE PICK RULE and THE DROP RULE, written before any run (summary prints both and applies the drop rule; nothing is stopped by itself)
Pick rule, the same for every library: among the settings that meet every limit, the lowest geometric mean of back-to-back search p50 and CPU per 1,000 operations (the lowest CPU alone gave FAISS a weak graph that needed three times the search time at 1,000,000 rows). A pick with a build effort below 200 also enters round 1 of the 1m write test at 200 (Qdrant's default build stands for 100: its 200 form is indexing_effort high), and the same rule chooses between the two for the rest of 1m.
Drop rule: X is dropped when another candidate that meets all limits is, in the write test and in the aging test of the same size, no worse than X in every main measure and at least 1.3 times better in at least two. Main measures: lowest recall (no worse: within 0.005; not one of the two), back-to-back search p50, add p50, update p50, CPU per 1,000 operations, peak own memory, disk, build time. CPU is the library's, with the maintenance owed at the end; own memory is its largest anonymous peak without the driver's share. No worse allows 10% when one of the two has one run, 5% on medians later; times under 0.1 ms are equal when they differ by less than 0.02 ms. A limit failed in the only run is repeated once; two failures drop. After round 3, when more than three candidates other than tiervec are left, they are ranked by the geometric mean of back-to-back search p50, CPU, and peak own memory, and the first three stay. An index that cannot be saved has no disk figure: not a reason to drop. A run whose cleanup was not finished when the driver stopped waiting (maintain.drain.complete false) has a CPU figure that is a lower bound, shown as such: its candidate drops nobody, its CPU counts as the highest in the ranking, and the pick takes its setting only when none finished.

The settings step. settings.tsv holds any number of settings for a library (name, library, params), and the kit refuses two that give the same params. FAISS and DiskANN3 have the first round's six, and Qdrant, vsag, and rabitq six each from the repairs of their adapters. FAISS, Qdrant, and vsag also have two 1-bit forms each (names <library>-1bit-...): settings of the same library, so the pick chooses among all eight (DiskANN3 has no 1-bit form; RaBitQ and tiervec have it built in); a line of library tiervec is run with the commit of the first line of versions.tsv. Each setting runs once on the first round's development rows (100,000 rows, seed 2, the driver's default write length), with 2 cpu and 2 threads as the main runs, four at once, on EX63 only (PICK_HOST). Its results/pick folder is copied into the kit on the mini. Where a library none of whose settings meets every limit still enters, pick.py says how.
The 1m pairs: <lib> and <lib>b200 run round 1 of the 1m write test, then OUT=pick-1m (copy results/pick-1m too, if the other host runs 1m), then OUT=order again. No other 1m run of such a library starts before pick-1m.

Data of the main runs, the same for both sizes. Nothing is copied: the driver reads the rows and queries in place (--first-row and its query ranges); the step data checks them and prints what it checked, and the truth files record them in their header.
- Rows 5,000,000 to 9,799,999 of wikipedia_base_prefix10M.bin at most: a stream takes them from the first one on, and truth-<size> refuses a stream that would take more. Used earlier: rows 0 to 4,752,193.
- Scored queries: 500 to 1499 of wikipedia_query.bin (1,000 at every checkpoint, both streams). Queries that choose the effort: 3000 to 3999. Used by earlier runs: 0 to 499 (scored) and 4000 to 4999 (effort). Queries 3000 to 3999 and 2000 to 2099 were prepared for the kit fair-752-1m-final-20261224, which this one replaces; it computed exact answers and ran no library. The stream's own searches also read queries from 100 (write) or 500 (aging) on; they are timed and never scored.
- The settings step and the smoke: the development rows (wikipedia_base_prefix1M.bin), scored queries 2000 to 2999, effort queries 4000 to 4999.
- Seed 3 for the streams. Rows, query ranges, and operations are settings in config.env.
The write stream is the driver's default: the fewest operations that leave a quarter of the stored rows dead, about 0.94 times the rows (also in the settings step).

Figures. The result lines are of the driver's version 2 (research/752-core-bakeoff/README.md says what each figure counts); summary leaves out any other. In the rules, CPU is cpu_s_per_1000_ops (the library's, without the driver's untimed work and reads, with the maintenance owed at the end), and peak own memory is the largest of the library's anonymous peaks (load, save and effort sweep, stream). Shown beside them and in no rule: its own file pages, the anonymous memory at the end after malloc_trim, and the vectors that the caller of a library that borrows them must keep (in memory and on disk); also, for aging runs, the recall at every checkpoint; the late probes, the maintenance owed, the full cleanups an adapter reports, and the calls over 2 ms with their page faults and waits for a CPU.

Equal resources. Within a table every candidate has the same claim: 2 cpu, the same core type, the same memory_gb and expect_gb, the same 2 threads for build and maintenance, and the same disk (WORK). A timed run refuses a claim with another memory_gb or expect_gb, or a control group whose memory limit differs. env.txt records them; summary says for each table whether all runs had equal resources, and shows for each run how often and how long the 2-core limit held it back and the mean load of the other programs.
memory_gb / expect_gb: 100k 5 / 2.5 (both tests); 1m 12 / 5 (both tests; room for a RaBitQ rebuild, about 2.4 GB above its steady memory, estimated from 100,000 rows; ten runs fit EX63's 59 GB at once).

The tiervec versions at 1m. At 100k every version of versions.tsv runs (up to six). At 1m at most three of them run: the names in TIERVEC_1M of config.env, chosen from the 100k round and the version tests. The reason: the versions are forms of one program, one 1m run takes 1.8 h (write) or 8.5 h (aging) and each needs three, and six forms of one candidate beside five libraries would spend most of the machine on choosing among them, which 100,000 rows already does. After TIERVEC_1M is set, write SHA256SUMS again.

Starting early. The runs of the tiervec versions do not depend on the settings step: once build, data, their truth files, and smoke are done, their labels may start; smoke is run again after pick for the libraries. The step order says so.

Exact answers and aging pools are kept in a folder named after the driver's own sources (src, include, the Cargo files, stream-common), not after the pins: a later pin that leaves them unchanged reuses them, and one that changes them needs new ones.

What runs where (PLAN in config.env; the step order prints each host's rounds and groups)
  EX63   4 lanes on performance cores: 1m write     6 lanes on efficiency cores: 1m aging
  mini   6 lanes on performance cores: 100k write   4 lanes on efficiency cores: 100k aging
Round 1 of everything in a block, then round 2, then round 3; each candidate has changing neighbours. A table never mixes hosts, sizes, or core types. The labels allow any block on either host. On the mini a performance core has two threads.

Labels, in order (on each host: build, data, the truth files of its blocks, smoke, order, the runs, summary)
  build                            4 cpu, 16 GB (expect 10), 1 to 2 h (FAISS, OpenBLAS, and VSAG from source)
  build-pack (EX63)                1 cpu, 2 GB
  build-import (mini)              2 cpu, 4 GB, instead of build
  data                             2 cpu, 4 GB (expect 2), about 10 min; reads about 29 GB, writes nothing
  truth-dev (EX63)                 4 cpu, 5 GB (expect 2), under 5 min
  <setting>-write (EX63)           one for each line of settings.tsv: 2 cpu performance, 5 GB (expect 2.5), about 12 min, four at once
  pick (EX63)                      1 cpu, 1 GB
  truth-100k, truth-aging-100k     4 cpu, 8 GB (expect 5), under 30 min together
  truth-1m, truth-aging-1m         4 cpu, 16 GB (expect 8), about 1 h and 2 h
  smoke                            2 cpu, 5 GB (expect 2.5), about 5 min a candidate
  pick-1m (EX63)                   1 cpu, 1 GB, after round 1 of the 1m write test
  order                            1 cpu, 1 GB
  <name>-100k-write-<c>-r1..r3     2 cpu, 5 GB (expect 2.5), about 15 min
  <name>-100k-aging-<c>-r1..r3     2 cpu, 5 GB (expect 2.5), about 1 h
  <name>-1m-write-<c>-r1..r3       2 cpu, 12 GB (expect 5), about 1.8 h
  <name>-1m-aging-<c>-r1..r3       2 cpu, 12 GB (expect 5), about 8.5 h
  summary                          1 cpu, 1 GB; then the r4 and r5 that it names, and summary again
The times and the expected memory are estimates, not measured at these sizes: the paced streams take about 470 s (100k write), 4,700 s (1m write), 2,700 s (100k aging), and 27,000 s (1m aging), and the driver then waits for the maintenance still owed, at most 30 min more. The step order prints est_hours for each block. summary reads results/ and peers/<host>/: copy the other host's results folder to peers/<host>/ first.

versions.tsv is not under SHA256SUMS: a version can be added later (six at most) (then build, smoke, and its labels). A changed line needs a new name.
Pins: once settings.tsv and versions.tsv are filled and the repairs are merged, `bash pins.sh <merged commit>` (in a clone that has it) sets DRIVER_SHA and ADAPTERS_SHA and writes SHA256SUMS; it refuses while either list is incomplete. After any other change before the first run: sha256sum README.txt config.env run_ab.sh data.py order.py pick.py pins.sh settings.tsv summary.py > SHA256SUMS
FAISS (with OpenBLAS), VSAG, and RaBitQ-Library are fetched at their pinned commits and built again in the kit's own work folder, at x86-64-v3 as every candidate; nothing is taken from an earlier round. build needs the network, git, cmake or uvx, g++, make, and patch. It then runs adapters/check-cpu.sh on all candidates and refuses when one is not at the common level; results/build/cpu.txt records the compiler flags and what each library chose at run time, and summary appends it.
One build for both hosts. EX63 builds; OUT=build-pack puts the driver, the adapters of all versions and libraries, libvsag, OpenBLAS, cpu.txt, the checksums, and the pins into results/build-pack/programs.tar.gz, without sources or object files. Copy that folder into the kit on the mini and run OUT=build-import there instead of build: it checks the pins and every checksum, unpacks into the work folder, sets LD_LIBRARY_PATH to the unpacked folders (FAISS and VSAG carry EX63's folders in their rpath; the bytes are not changed), refuses a file with a missing library or with an OpenBLAS or VSAG that is not the kit's (ldd.txt shows what is loaded), runs check-cpu.sh and every conformance, and leaves the markers of a build. Both hosts run the same system (Ubuntu 26.04.1, glibc 2.43). build and build-import refuse to write over each other. After a version is added or a pin moves: build, build-pack, build-import again.

Work folder: /bulk/tk/fair-752-clean-work (the mini: ~/build-scratch/fair-752-clean-work). Free disk: EX63 130 GB (aging pools 16, builds 15, saved indexes of ten 1m runs), the mini 40 GB.
