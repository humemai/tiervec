db-test-752-1m (humemai/tiervec#752): vector index libraries inside SQLite at 1,000,000 rows, write stream and aging stream. ../../README.md has the design and how things are counted.

The Worker starts `bash ./run_ab.sh` with OUT=<label>, one after the other: build, data, smoke (all untimed), then <engine>-<write|aging>-<p|e>-r1..r5 (timed, <p|e> is the core type of the claim), then summary.
Engines: none (no vector index, the baseline), tiervec-own, tiervec-common, faiss, qdrant, diskann3 (no save: rebuilt at every open), diskann3-store, vec1 (the reference).
Claim 2 cores of one type and the memory of the library test. A run stays in the job's own control group. No expected CPU count.
An aging run is 4,050,000 operations at 300 a second: 3 h 45 min of stream plus builds. A write run is 600,000 operations. vec1 searches exactly (flat) here and may fall behind the schedule and stop early.
engines.tsv (name, params, threads; tabs) holds each engine's settings. Its lines are first choices: put the library test's pick there before the first timed run.
Data: rows from 5,000,000 of the 10M prefix, scored queries 3000 to 3999, effort queries 500 to 1499, 1,000 queries at every checkpoint. The smoke stays in the first 1,000,000 rows.
Claims: 12 GB for every run, 5 GB for the smoke, 24 GB for data, 4 GB for build. Disk under WORK: about 60 GB.
Heat: a run whose package was throttled by heat (package_throttle_total_time_ms, read at its start, its end, and every 5 s into throttle.tsv) for more than 1% of its measured time is not counted: exit 5, the result is renamed result.throttled-<time>.jsonl, and the label is run again. The same rule for every engine, set before the first run. A host without that file stops at the start. summary shows the throttled seconds of every counted run.
Results: results/$OUT/{result.jsonl, console.txt, env.txt, limits.txt, throttle.txt, HOST, RAN}. A label with RAN is not run again. Exit: 0 ran, 2 usage, 3 the program failed, 4 precondition, 5 not counted (heat).
