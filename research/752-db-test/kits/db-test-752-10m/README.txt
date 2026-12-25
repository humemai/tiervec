db-test-752-10m (humemai/tiervec#752): vector index libraries inside SQLite at 10,000,000 rows, the aging stream only. ../../README.md has the design and how things are counted.

Start `bash ./run_ab.sh` with OUT=<label>: build, data, smoke (all untimed), then <engine>-aging-<p|e>-r1..r5 (timed, <p|e> is the core type of the claim), then summary.
data makes nothing: it checks the sums of the files under DATA_IN (made by the kit db-data-752-10m-20261225) and they are read in place. The smoke makes small files of its own, with reused rows.
An aging run is 9,720,000 operations at 300 a second: 9 hours of stream, plus the load of the table, the builds, the save, the rebuild under load, and one kill test.
engines.tsv (name, params, threads; tabs) holds each engine's settings: put the library test's pick there before the first timed run.
Claims: 2 cores of one type. Memory of a run is NOT measured: start from the library test's claim at 10M plus 4 GB for the harness and the kill test. Disk under WORK: about 110 GB (table, build file, save, index). 12 GB for build and smoke 5 GB.
Heat: a run whose package was throttled by heat (package_throttle_total_time_ms, read at its start, its end, and every 5 s into throttle.tsv) for more than 1% of its measured time is not counted: exit 5, the result is renamed result.throttled-<time>.jsonl, and the label is run again. The same rule for every engine, set before the first run. A host without that file stops at the start. summary shows the throttled seconds of every counted run.
Host: EX63 (the data is there). OUT=order (CORE=e for efficiency-core labels; p otherwise) prints the counted runs, one at a time.
Results: results/$OUT/{result.jsonl, console.txt, env.txt, limits.txt, throttle.txt, HOST, RAN}. A label with RAN is not run again. Exit: 0 ran, 2 usage, 3 the program failed, 4 precondition, 5 not counted (heat).
