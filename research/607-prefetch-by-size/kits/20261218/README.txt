Prefetch in the layer-0 graph walk, by segment size, as many small packed claims: kit tiervec-prefetch607-small-20261218 (humemai/tiervec#607, PR #609).

QUESTION
At which segment size does the prefetch of the neighbor rows start to help the SQ8 walk and the fp32 walk? The first study (kit tiervec-prefetch607-20261217b-ex63, results/607) had cells at 2,000 (both walks slower with the prefetch), 20,000 (SQ8 1.06x, fp32 neutral), 100,000 and 1,000,000 rows. This kit adds 5,000 and 10,000 random rows and keeps the other cells, so the threshold between 2,000 and 20,000 rows is located. The answer decides: default on, default off, or off below a size.

PIN
Code: the commit in the file COMMIT (head of branch perf/607-prefetch, PR #609, rebased on main 2026-12-18). Claim `build` clones it into the kit's own work folder (config.env KIT_WORK) and builds `cargo build --release --locked --example prefetch607`. If the PR is squashed before the claims run, a new kit is made from the merge commit (SHA256SUMS pins this folder). The example is rust/examples/prefetch607.rs of that commit; this kit adds the cells, the table and the verdict.

CLAIMS (one claim per cell; OUT names the cell, run_ab.sh reads it)
- OUT=build        untimed, once; takes an exclusive lock on the work folder and is a no-op when the stamp BUILT already names COMMIT. Cells check the stamp and exit 2 if it is missing: queue them `after` build. A cell holds a shared lock while it runs, so a build never replaces the binary under a running cell, and several cells starting at once are safe.
- OUT=smoke        untimed, rand-2k both walks, 3 rounds of 100 queries; scored rows must come out and the table must render (exit 3 otherwise).
- OUT=<kind>-<size>-<mode>   kind rand (needs no data) or real (Cohere Wikipedia, 768 dimensions: first rows of wikipedia_base_prefix1M.bin, first 500 queries of wikipedia_query.bin, KIT_DATA); size 2k 5k 10k 20k 100k 1m (real: 100k and 1m); mode sq8 or fp32. 16 cells: rand-{2k,5k,10k,20k,100k,1m}-{sq8,fp32} and real-{100k,1m}-{sq8,fp32}.
Suggested claim sizes (cpu = cores' worth, memory_gb declared; peak resident set measured on the laptop with 3 rounds of 100 queries at the kit's commit, one build thread, under a 6 GB scope; the peak does not depend on the rounds):
  2k, 5k, 10k   cpu 1, memory 0.5   (peaks 33, 83, 162 MB for sq8; 5k fp32 75, 10k fp32 147)
  20k           cpu 1, memory 0.6   (318 MB sq8, 288 MB fp32)
  100k          cpu 1, memory 2     (1,477 MB sq8, 1,328 MB fp32, real sq8 1,458 MB)
  1m            cpu 4, memory 17    (NOT measured: the laptop scope is 6 GB; 100k x 10 = about 14.8 GB; the first study used 20 GB)
  build, smoke  cpu 4, memory 4

METHOD
One cell = one process: build one sealed segment in memory (untimed; build threads = HUMEM_HOST_CPU rounded up, at most 4 when it is `all` or unset), warm both arms once, then 15 rounds. Each round searches all 500 queries with the prefetch on and with it off (order alternates per round, same query order), one search thread, cosine, k=10, ef=100, m=16, ef_construction=64, one sealed segment, empty tail, 768 dimensions, fixed seed in config.env (queries seed+1). The example exits 1 if the hits of the two arms differ in any round (id and score bits): equal hits are checked in every round of every cell.
Reported per cell (report.py): median and quartiles of the microseconds per search of each arm and of the per-round ratio off/on (above 1: the prefetch is faster; the ratio is taken inside a round). Verdict per cell: `faster` if q1 of the ratio is above 1, `slower` if q3 is below 1, `undecided` if the quartiles straddle 1 (an undecided cell is never a win). A cell with fewer than 15 rounds or no equal-hits flag is INVALID (report.py exit 1). A finished cell has a DONE file and is skipped when started again with the same OUT; delete its folder to rerun it. Tables for the issue: `uv run --no-project python -I ./report.py <cell folders>`, then generate every figure from them.

VALIDITY (changed from the first study)
- Hosts run full. No claim needs the host quiet or whole. The two arms alternate inside one process, so whatever else runs on the host hits both arms; the paired per-round ratio is the result and the spread of the 15 rounds (q1 to q3) says how much load moved it.
- Host load is recorded per cell as description: the 1-minute load average at the start and at the end (load.txt), the peak resident set (maxrss_mb.txt), env.txt (host, cores, HUMEM_HOST_CPU, HUMEM_HOST_MEMORY_GB), and, when the Worker gives HUMEMOPS_RUN_SAMPLES, how much throttle_ms grew between the samples around the rounds (heat.txt; `none` otherwise). None of these invalidates or reruns a cell.
- The heat rule of the first study (rerun a cell whose host throttled) is dropped: on a loaded host a throttle step hits both arms of a paired round and moves the ratio less than the absolute times; the quartiles of the 15 rounds are the noise measure. Throttle growth is kept as a description so a reader can see a cell that ran hot.
- Results are comparable across hosts only as ratios, with the host named; absolute times are indicative.
- Host-neutral: paths come from config.env with per-host defaults (KIT_WORK under $HOME/build-scratch, KIT_DATA the first existing of $HOME/build-scratch/mmdb-data/..., $HOME/mmdb-data/..., /bulk/tk/mmdb-data/... wiki-cohere-768); every setting can be overridden from the environment (KIT_REPO, KIT_WORK, KIT_DATA, KIT_ROUNDS, KIT_QUERIES). The random cells need no data.
