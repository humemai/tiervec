lost-rows-752-20261225 (humemai/tiervec#752): how many live rows of an index can no search find, for every candidate of the final kit
fair-752-final-20261225. An untimed step, to run after the main runs.

Labels: build, then <candidate>-r1 for each name of CANDIDATES (config.env), then summary.

build     builds src/bin/lost-rows.rs at LOST_SHA and makes the 60,000-operation aging pool from the final kit's main rows with its
          driver. The adapters are the final kit's build, read where they are.
<c>-r1    loads 100,000 rows, sweeps, replays the aging stream at normal pace with maintenance, drains, sweeps again. The data split,
          the seed, the threads, the settings and the versions are read from the final kit, not copied here.
summary   results/summary/table.md.

The effort of a run: what the final kit's counted runs (RAN, present pins) of the same adapter, params, threads, rows and (tiervec) commit chose (effort.py: main
100k aging runs, else main write runs, else settings runs). A candidate with no such run is refused (exit 4): run this kit after the
main runs. It changes only "not in own top 10", never "not found".

The rule for "not found", one for every library: a row that is not in its own top 10 at the run's effort is searched for the top 100
at effort 2,000, and if still missing at 20,000. 20,000, not 200,000: FAISS's graph search takes seconds a query at 200,000. It is
confirmed in every run: 20 of the rows not found, spread evenly over their ids, are searched once more at 200,000. "Turned up 0 of 20"
supports the count; above 0 the count is an upper bound.

The index is the one that the load and the stream build here; the save, the tuning and the probes of a timed run are not repeated.

Claim: cpu 2, memory_gb 4, any core type. Results: results/<label>/{result.jsonl, console.txt, env.txt, effort.txt, RAN}.
