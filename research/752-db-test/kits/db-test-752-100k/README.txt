db-test-752-100k (humemai/tiervec#752): vector index libraries inside SQLite at 100,000 rows, write stream and aging stream. ../../README.md has the design and how things are counted.

The Worker starts `bash ./run_ab.sh` with OUT=<label>, one after the other: build, data, smoke (all untimed), then <engine>-<write|aging>-<p|e>-r1..r5 (timed, <p|e> is the core type of the claim), then summary.
Engines: none (no vector index, the baseline), tiervec-own, tiervec-common, faiss, qdrant, diskann3 (no save: rebuilt at every open), diskann3-store, vec1 (the reference).
Claim 2 cores of one type and the memory of the library test. A run stays in the job's own control group. No expected CPU count.
An aging run is 810,000 operations at 300 a second: 45 minutes of stream plus builds.
The settings of the libraries in engines.sh are first choices, not the library test's pick: set PARAMS_<name> in config.env before the first timed run.
Results: results/$OUT/{result.jsonl, console.txt, env.txt, HOST, RAN}. A label with RAN is not run again. Exit: 0 ran, 2 usage, 3 the program failed, 4 precondition.
