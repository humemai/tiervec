Prefetch in the layer-0 graph walk, by segment size: kit tiervec-prefetch607-20261215 (humemai/tiervec#607, draft PR #609).

QUESTION
At which segment sizes does the prefetch of the neighbor rows help or hurt the graph walk, for the SQ8 walk and for the fp32 walk? The answer decides: default on, default off, or gated by segment size. The laptop mechanism check (not a result) saw SQ8 100k x 768 1.16x faster, fp32 100k 0.99x, a cache-resident 5k x 64 about 15% slower.

PIN
Code: the commit in the file COMMIT (4e3371c5e1385af0e7deebaf7bc72e175370f4fb), head of branch perf/607-prefetch (PR #609). `build` clones it into the kit's own work folder (config.env KIT_WORK) and builds `cargo build --release --locked --example prefetch607` with the toolchain of the host (1.100.1 on the mini). If the PR is squashed before the claims run, a new kit is made from the merge commit (SHA256SUMS pins this folder).
The example is rust/examples/prefetch607.rs of that commit; this kit adds the cells, the heat rule and the table.

METHOD
- Cells (12): random unit vectors at 768 dimensions with 2,000, 20,000, 100,000 and 1,000,000 rows (fixed seed in config.env, queries seed+1), and real Cohere Wikipedia embeddings (768 dimensions, the first 100,000 and 1,000,000 rows of wikipedia_base_prefix1M.bin, the first 500 queries of wikipedia_query.bin), each for the sq8 walk and the fp32 walk. DBpedia is not on the mini (only wiki-cohere-768 and caselaw-1536 are), so the real data is the Cohere set. Metric cosine, k=10, ef=100, m=16, ef_construction=64, one sealed segment, empty tail.
- One cell = one process: build the segment in memory (untimed), warm once, then 15 rounds. Each round searches all 500 queries with the prefetch on and with it off (the order of the two alternates per round, same query order), one search thread. The example fails (exit 1) if the hits of the two arms differ in any round (id and score bits), so every round asserts equal hits.
- Reported per cell: median and quartiles (q1, q3) over the 15 rounds of the microseconds per search of each arm and of the per-round ratio off/on (above 1 means the prefetch helps). Rounds are paired by round number; the ratio is taken inside a round.
- The tables come from report.py over the run.log of the counting attempt of each cell; every number in a post is generated from those files.

VALIDITY
- Timed claim `ab` needs HUMEMOPS_RUN_SAMPLES (the Worker's live samples) and stops with exit 2 without it. Run it as one timed job on one core type (P cores, one physical core pair), nothing else running beside it; the build threads use the cores the Worker gives, the walks use one thread.
- Heat rule (as kit tiervec-gates-20261215i, heat_window.py): a cell whose host throttled while its rounds ran (throttle_ms grew between the samples around the first and the last round) is invalid and the whole cell runs again, at most twice (3 attempts); the first valid attempt counts. If all three throttle the cell is "not decided because of heat" and the claim ends with exit 3. When the samples do not cover the window after 3 minutes of waiting the verdict is "no-samples", recorded in the attempt's heat.txt; the attempt counts and the table shows it.
- A cell with fewer than 15 rounds or no equal-hits line is invalid (report.py exit 1). A finished cell is skipped when the claim is started again with the same OUT (resume); delete its folder under OUT/cells to rerun it.
- Memory: the 1M cells hold the segment in memory (about 14 GB of resident set at 1M x 768 by extrapolation from 1.4 GB at 100k); the job needs a limit of 20 GB or more.

CLAIMS, in this order: build, smoke (both untimed; smoke is 2k rows, 3 rounds, rows must come out), ab.

AMENDMENT 2026-12-17 (run on EX63 instead of the mini, owner decision 2026-12-17: the mini throttles under all-core load; copy of kit tiervec-prefetch607-20261215, new study name tiervec-prefetch607-20261217-ex63 so no job id is reused). No script or config change was needed: all paths hang off $HOME and $HOME/build-scratch/mmdb-data (a link to /bulk/tk/mmdb-data on EX63, where wiki-cohere-768 has the same files and sizes as on the mini), cargo is $HOME/.cargo/bin/cargo and rust/rust-toolchain.toml of the pinned commit selects 1.100.1 (installed on EX63), the clone is from GitHub. EX63: P cores 0 to 7, E cores 8 to 19, turbo on at the factory limits, no SMT (so "one physical core pair" reads: one P core). Claim the timed job on P cores only (queue cpus 0-3); the walks use one thread, the build uses the cores the claim gives. Cells and the memory (20 GB or more for the 1M cells) are as above. Results are not compared with another host's without saying so. Original: .bak-README.txt.
