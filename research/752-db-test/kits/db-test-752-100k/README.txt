db-test-752-100k (humemai/tiervec#752): vector index libraries inside SQLite at 100,000 rows, write stream and aging stream. ../../README.md has the design and how things are counted.

Start `bash ./run_ab.sh` with OUT=<label>: build, data, smoke (all untimed), then <engine>-<write|aging>-<p|e>-r1..r5 (timed, <p|e> is the core type of the claim), then summary.
Engines: none (no vector index, the baseline), tiervec-own, tiervec-common, faiss, qdrant, diskann3 (no save: rebuilt at every open), diskann3-store, vec1 (the reference).
Claim 2 cores of one type and the memory of the library test. A run stays in its job's own control group. No expected CPU count.
An aging run is 810,000 operations at 300 a second: 45 minutes of stream plus builds.
engines.tsv (name, params, threads; tabs) holds each engine's settings. Its lines are first choices: put the library test's pick there before the first timed run.
Data: rows from 5,000,000 of the 10M prefix, scored queries 3000 to 3999, effort queries 500 to 1499, 1,000 queries at every checkpoint. The smoke stays in the first 1,000,000 rows.
Claims: 5 GB for every run and the smoke, 8 GB for data; 4 GB for build. Disk under WORK: about 10 GB.
Heat: a run whose package was throttled by heat (package_throttle_total_time_ms, read at its start, its end, and every 5 s into throttle.tsv) for more than 1% of its measured time is not counted: exit 5, the result is renamed result.throttled-<time>.jsonl, and the label is run again. The same rule for every engine, set before the first run. A host without that file stops at the start. summary shows the throttled seconds of every counted run.
Host: one line in config.env, PLACE=ex63 or mini (or KIT_PLACE); nothing else names a host. OUT=order prints the counted runs, a line for what may run side by side. Why the host matters: on the mini, repeats of one run scattered by 16 to 42% when its load rose from about 7 to 13 or more, while on EX63 repeats agreed within 6%. On the mini keep the load under about 7: at most three of these runs at once and nothing else heavy. All counted runs of one table are of one host (summary refuses others).
Results: results/$OUT/{result.jsonl, console.txt, env.txt, limits.txt, throttle.txt, HOST, RAN}. A label with RAN is not run again. Exit: 0 ran, 2 usage, 3 the program failed, 4 precondition, 5 not counted (heat).
