fair-752-1m-final-20261224 (humemai/tiervec#752): the last comparison at 1,000,000 vectors: three tiervec versions and three other libraries, the write mix, 600,000 operations, seed 3, on data that no earlier run of the bake-off used. EX63.

Data (step data). The seed only changes the operations, so earlier runs all loaded the first rows of the pool, scored the first queries, and chose the effort on the last 1,000. Here:
- the pool is rows 5,000,000 to 6,599,999 of wikipedia_base_prefix10M.bin;
- the queries are the same 5,000 in another order: places 0 to 99 (scored) hold old queries 2000 to 2099, the last 1,000 (effort) hold old queries 3000 to 3999.
"Earlier run" means a run of the bake-off (at most 1,600,000 rows). Older work of tiervec on 10,000,000 rows, if any, is outside this check.

Programs. The driver and tiervec's adapter are those of FROZEN_SHA. Each tiervec version is rust/ of its commit beside that adapter, built here. The other libraries' adapters are those of ADAPTERS_SHA: an unchanged one is the fair round's build in /bulk/tk/fair-752-work2 (only read), a changed one is built here.

Before the first run: set ADAPTERS_SHA in config.env (then write SHA256SUMS again: sha256sum README.txt config.env run_ab.sh data.py summary.py > SHA256SUMS), fill versions.tsv (three lines, one NAMED), and take three lines of picked.tsv.
A library whose adapter changed keeps the settings that were picked with the old adapter.

Claims. Timed runs: 2 cpu, core_type performance, 10 GB (expected 5), four at a time. build: 4 cpu, 8 GB. data: 2 cpu, 4 GB. truth: 4 cpu, 8 GB. smoke: 2 cpu, 5 GB. order, summary: 1 cpu, 1 GB.
Order: build, data, truth, smoke, order (prints the 18 labels in five groups: no two names share more than two groups, and five different names start them), the 18 runs four at a time in that order, summary.
Where summary marks a figure with * (a run more than 5% from the median) and it decides, run r4 and r5 of the names concerned in new groups.
Disk in the work folder: 4.9 GB of data, about 3 GB of builds, and the saved indexes of the runs that are going (removed after each). Have 30 GB free.
