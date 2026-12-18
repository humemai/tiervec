# Timed churn comparison (#632, #640)

The study of [#632](https://github.com/humemai/tiervec/issues/632) and [#640](https://github.com/humemai/tiervec/issues/640): tiervec's SQLite adapter (`SqliteIndex`, store-once) against the SQLite vector indexes (SQLite vec1, sqlite-vec, libSQL's vector index), on one churn workload (creates, updates and deletes at a fixed offered rate, with searches between them, every write visible to the next search). The rules, with every setting, the reading rule for a shared host and the bars, are in [PREREG.md](PREREG.md), written before any claim.

| File | What it is |
|---|---|
| `PREREG.md` | Questions, arms and their settings, runbook and its port, workload, measures, runs, A/A control, shared-host reading, bars, limits |
| `run_ab.sh` | The script of one claim: `build`, `smoke`, `pool-*`, `data-*`, the timed claims `<data>-<size>-<mix>-r<N>` (every arm, interleaved), `summary` |
| `prep_pool_bin.py` | Makes the pool of real vectors (Wikipedia Cohere 768, 8 clusters) that the primary runbooks are drawn from |
| `churn_sqlite.py` | The timed replay for `sqlite-vec`, `vec1` and `libsql` (Python), with the same rules and the same result keys as the Rust replay |
| `summarize.py` | Tables from the result files: medians, paired ratios, the A/A band, the bars of PREREG.md |
| `make_kit.sh` | Builds the folder of a kit (`src/` is `git archive` of a commit) with its `SHA256SUMS` |
| `kits/<kit>/` | The pins of a kit: `config.env`, and `README.md` with the claims table (cpu, memory, hours, and where each estimate comes from) |

The Rust side is in [bench/vec1](../../bench/vec1/README.md): `vec1-head-to-head write-runbook` (the runbook writer, a port of the removed Java one, byte for byte equal to it on the three runbooks it was checked on) and `vec1-head-to-head churn` (the replay of the tiervec arm). The Java arms of the first version of this kit (Lucene, ArcadeDB, tiervec Java) are gone with the Java removal (#651).

Run (the Worker starts each claim as `OUT=<claim> bash ./run_ab.sh` in the kit folder): `bash make_kit.sh 20261218a <commit> <folder>`, then the claims in the order of `kits/20261218a/README.md`.
