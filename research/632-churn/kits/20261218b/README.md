# tiervec-churn-20261218b (humemai/tiervec#632, #640)

Replaces the kit `20261218a`, which stopped in its `build` claim before any run: it compiled vec1 with the SQLite headers of the host, and the host had none. This kit takes them from the SQLite that the Rust build bundles. Nothing else changed.

Timed churn comparison of tiervec's SQLite adapter (`SqliteIndex`, store-once) against what SQLite users have today: SQLite vec1, sqlite-vec and libSQL's vector index. The rules (questions, arms and settings, workload, reading rule, runs, bars) are in `PREREG.md` of this folder, written before any claim. Nothing is queued by this folder.

Folder: `src/` is `git archive` of the commit in `COMMIT` (`rust/` and `bench/vec1/`); `run_ab.sh`, `churn_sqlite.py`, `prep_pool_bin.py`, `summarize.py` and `PREREG.md` are those of `research/632-churn` at that commit; `make_kit.sh` of the same folder builds this folder. `SHA256SUMS` covers every file and `run_ab.sh` checks it before every claim.

Host-neutral: every path is under `$HOME` or comes from the environment (`config.env`), and the kit pins nothing. It uses the cores of the claim (`HUMEM_HOST_CPU` sizes the threads; `nproc` follows the affinity the Worker sets, so on a hybrid CPU the claim runs on the performance cores it is given through `cpus`). x86-64 with AVX2 and FMA (the `build` claim says when a host has none). One SQLite for the tiervec, vec1 and sqlite-vec arms (3.55.0); libSQL brings its own, which `PREREG.md` names.

## Claims

Run as `OUT=<claim> bash ./run_ab.sh` in this folder. Order: `build`; `smoke` (needs only `build`); the pools; the data claims (each needs `build` and, for the wiki sets, its pool); the timed claims (each needs `build` and its data claim); `summary`. Claims with the same needs may run at once: they share nothing but the work folder and its read-only inputs.

| out | cpu | memory_gb | est. hours | after | where the estimate comes from |
|---|---|---|---|---|---|
| `build` | 4 | 5 | 0.1 | none | the `build` claim of `tiervec-store-once-20261218`: 0.017 h and a 5 GB claim for the same cargo build (Tower history); plus the first resolve of the Python pins |
| `smoke` | 7 | 6 | 0.2 | `build` | the smoke of `tiervec-store-once-20261218`: 0.068 h for four arms (Tower history); this one adds libSQL and the A/A arm, a pool of 40,000 vectors (k-means over 40,000 x 768) and a window of 1,500 operations at 300 per second (5 s per arm). The tiervec arm alone, laptop, 2,000 rows: load 0.4 s, resident set 20 MB above the baseline |
| `pool-wiki-100k` | 4 | 6 | 0.1 | `build` | memory: 600,000 x 768 float32 is 1.8 GB, held twice by `prep_pool_bin.py` (raw rows and scaled rows) plus the sample, about 4.5 GB. Time: 100 rounds of k-means over 600,000 x 768 x 8 is 4e11 flops, minutes on BLAS. Not measured |
| `pool-wiki-1m` | 8 | 24 | 0.5 | `build` | memory: 3,000,000 x 768 float32 is 9.2 GB, held twice (raw and scaled) while the duplicates are dropped, about 19 GB. Time: 100 rounds of k-means over 3,000,000 x 768 x 8 is 1.8e12 flops. Not measured |
| `data-wiki-100k-read`, `data-wiki-100k-write`, `data-gen-100k-read`, `data-gen-100k-write` | 1 | 2 | 0.1 | pool (wiki only) | file of 1.5 GB (read mix) or 0.4 GB (write mix), written as it is made; the generator holds the live rows (generated rows: 100,000 x 3 KB) and the pool's free lists. The 2,000-row runbook of the smoke is written in under a second on the laptop. Not measured at 100,000 |
| `data-wiki-1m-read`, `data-wiki-1m-write` | 1 | 2 | 0.2 | `pool-wiki-1m` | file of 15 GB (read mix: 4 searches per row, 1,000,000 rows and 4,000,000 searches of 3 KB) or 4 GB (write mix); the live-row map of 1,000,000 rows is under 0.2 GB, the pool holds row numbers only. Not measured |
| `wiki-100k-read-r1` to `r3`, `wiki-100k-write-r1` to `r3`, `gen-100k-read-r1`, `gen-100k-write-r1` | 7 | 8 | 1.0 | its data claim | five arms, each a load, a window of 40,000 operations at 200 per second (200 s) and a scoring of 200 queries: the windows are 17 minutes of the claim; loads: tiervec and vec1 about 2 minutes each at 100,000 (the four-arm cells of `tiervec-vec1-20261216` at wiki-100k took 0.034 h in all, Tower history), sqlite-vec about 1 minute (estimate), libSQL NOT measured (the earlier kit never ran it; its calibration of 20,000 rows is in `PREREG.md`), taken as 30 minutes. Memory: the tiervec build peaked at 1.05 GiB resident at 100,000 rows (`tiervec-store-once-20261218`, laptop), vec1 0.5 GiB, the Python runbook index about 0.2 GB, the page cache of the 1.5 GB runbook is reclaimable; libSQL not measured. Peak cores: 6 build or training threads and the operation thread; a window uses one |
| `wiki-1m-read-r1` to `r3`, `wiki-1m-write-r1` to `r3` | 7 | 16 | 3.0 plus libSQL's load | its data claim | the same five arms at 1,000,000 rows: windows 17 minutes; loads of tiervec and vec1 together under 0.2 h (the four-arm cell of `tiervec-vec1-20261216` at wiki-1m took 0.185 h with sweeps, Tower history); sqlite-vec 1,000,000 inserts, taken as 15 minutes (estimate); libSQL NOT measured: add ten times its load seconds from `wiki-100k-read-r1`. Memory: the tiervec build peaked at 7.87 GiB at 1,000,000 rows (`tiervec-vec1-20261216`), the Python runbook index of 5,000,000 operations about 2 GB (estimate), libSQL not measured. Queue after the 100k claims have shown libSQL's load |
| `*-r4`, `*-r5` of any of the above | as its `r1` | as its `r1` | as its `r1` | `r3` | only when the 5 percent rule of `PREREG.md` asks for them |
| `summary` | 1 | 1 | 0.01 | the timed claims | `summarize.py` over the result files |

The estimates are not measurements: the Worker's own timing replaces them after the first claim of each kind, and the first memory peaks decide the sizes of the next claims.

## Output

`$OUT/<arm>/result.txt` (the counting attempt of an arm; every attempt is in `$OUT/<arm>/attempt-N/` with its `run.log`), `$OUT/order.txt` (the interleaving of the claim), `$OUT/heat.tsv` (per attempt: throttle counter before and after, the run's milliseconds, host busy share and CPU pressure as description only, whether it counted), `$OUT/ATTEMPT-COUNTS`, `$OUT/summary.md` from the `summary` claim.
