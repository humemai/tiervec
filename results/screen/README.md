# The result files of the cited runs

[SCREEN-IDEAS.md](../../docs/SCREEN-IDEAS.md) and other files cite runs on GitHub Actions. GitHub deletes the artifacts of a run after 90 days, so the files are kept here. [index.md](index.md) says for each cited run what it belongs to, which commit it ran on, and where its files are, and lists the runs that have no artifact.

Each run has a folder named by its id, and in it one folder for each artifact, with the files as they were downloaded.

| File | What it holds |
|---|---|
| `result.txt` | Every line of the run: its settings and the figures of each variant, cell, or phase. A screen of the agent-memory benchmark and the filter screen also name the commit. |
| `results.tsv`, `curve.tsv`, `graph.tsv` | A screen of the agent-memory benchmark: one line per shape and variant, the recall at each checkpoint, and the shape of the graphs. The older runs have no `graph.tsv`. |
| `filter.tsv`, `pick.tsv` | The [filter screen](../../docs/SCREEN-IDEAS.md#the-filter-screen), one folder per seed. The [filter pick screen](../../docs/SCREEN-IDEAS.md#the-filter-pick-screen) adds `pick.tsv`, the plans that were chosen. |
| `filter.tsv` of the [budget scan screen](../../docs/SCREEN-IDEAS.md#the-budget-scan-screen) | The same, with the column `budgetRate`: for the arm `walk-ef`, the share of the walks of a cell that passed their budget. |
| `deleted.tsv` | The [deleted filter screen](../../docs/SCREEN-IDEAS.md#the-deleted-filter-screen), one folder per size and seed. |
| `filter.tsv`, `data.sha256` of the [filter range screen](../../docs/SCREEN-IDEAS.md#the-filter-range-screen) | One artifact per data set and seed, with one folder per size; the `result.txt` beside the folders was added here for the index and is the two joined. `data.sha256` holds the checksums of the vectors and queries. |
| `filter.tsv.gz`, `checkpoints.tsv` | The [outside slot on real embeddings](../../docs/SCREEN-IDEAS.md#the-outside-slot-on-real-embeddings) (S23), one folder per size, seed, and arm: one line per filtered search with how its walk ended, and the shape of the graph at each checkpoint. |
| `trace.tsv` | The [connectivity trace](../../docs/SCREEN-IDEAS.md#why-rows-lose-all-ways-in), one folder per seed. |
| `stats.tsv`, `cuts.tsv`, `rows.tsv.gz` | The [trace of lost rows](../../docs/SCREEN-IDEAS.md#which-operation-cuts-a-lost-row-off), one folder per seed: the figures of each checkpoint, the calls that cut rows off, and one line per lost row and checkpoint. |
| `summary.md` | The tables of the run page. |
| `mapped-rows-jdk*.txt`, `.md` | The [mapped-rows](../../docs/BENCHMARKS.md) run, which is not a screen. |

The runbooks are not in the artifacts. The same seed on the same commit writes them again, and the result file holds their SHA-256.

[`s3-570cfcc.patch`](s3-570cfcc.patch) is the one-line change of idea S3, whose commit is on no branch or pull request. [`s5-bd61d0c.patch`](s5-bd61d0c.patch) is the repair of low-degree rows of S5 and S17, with the arm setting `repair` that runs it; it is not part of the library.

## Add a run

Put the files in the pull request that records the result ([the rule](../../CONTRIBUTING.md#measurements)). From the root of the repository:

```
gh run download <run id> -D results/screen/<run id>
uv run --no-project python results/screen/index.py --fetch
uv run --no-project python results/screen/index.py
uv run --no-project python results/screen/index.py --check
```

`gh run download` makes one folder per artifact. If a run has a single artifact and your version of `gh` writes its files straight into the run folder, move them into a folder named after the artifact. Then say in `index.py` what the run belongs to. `--check` fails when a run that a file of the repository cites has neither its files here nor a stated reason, or when `index.md` is out of date.
