# Timed churn comparison (#632)

The kit of [#632](https://github.com/humemai/tiervec/issues/632): tiervec against the vector indexes its hosts already ship, on one churn workload (creates, updates and deletes at a fixed offered rate, with searches between them). The rules, with every setting and the bars, are in [PREREG.md](PREREG.md), written before any claim.

| File | What it is |
|---|---|
| `PREREG.md` | The arms and their settings, the workload, the measures, the runs, the bars, the limits |
| `run_ab.sh` | The script of one claim: `build`, `data` (or `data-smoke`), `smoke`, the timed cells `<arm>-<data>-<size>-<mix>-r<N>`, `summary` |
| `prep_pool_bin.py` | Makes the pool of real vectors (Wikipedia Cohere 768, 8 clusters) that the primary runbooks are drawn from |
| `churn_sqlite.py` | The timed replay for `sqlite-vec`, `vec1` and `libsql`, with the same rules and the same result keys as `AgentMemoryTimed` |
| `summarize.py` | One table per size and mix from the result files, with the bars of PREREG.md |
| `make_kit.sh` | Builds the folder of a kit (`src/` is `git archive` of a commit) with its `SHA256SUMS` |
| `kits/<kit>/` | The pins of a kit: `config.env`, `README.txt`, and the SHA-256 of every Maven jar |

The Java arms (`tier`, `lucene`, `arcadedb`) run in `AgentMemoryTimed` (`java/src/bench`), which reads a runbook file written by the same program (`--write-runbook`, `--runbook`), applies the load unpaced, scores recall against exact search after the window (`--score-queries`), and reports the memory of the engine as the resident set above what the process held before the engine opened. `ArcadeMemoryArm` (`java/src/bench/arcadedb`) is the ArcadeDB arm; its jars come from the Maven profile `bench-arcadedb`, apart from the jars of the profile `bench`.

Run (the Worker starts each claim as `OUT=<claim> bash ./run_ab.sh` in the kit folder): `bash make_kit.sh 20261217a <commit> <folder>`, then the claims in the order of `kits/20261217a/README.txt`.
