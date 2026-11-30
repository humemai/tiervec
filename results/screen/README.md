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
| `before.txt`, `after.txt`, `peak-*.txt`, `cap-*.txt`, `env-*.txt`, `gc.tar.gz` | The heap runs of [#227](../227/README.md) and [#13](../13/README.md), which are not screens. The artifacts hold the GC logs as a folder `gc/`, which is packed here into `gc.tar.gz`. |
| `*.c5.txt`, `*.c20.txt` | The compactor merges of [#249](../249/README.md), which are not a screen. The artifact `cm-pool` of the DBpedia run carries the input data between its jobs (1.5 GB) and is not kept. |

The runbooks are not in the artifacts. The same seed on the same commit writes them again, and the result file holds their SHA-256.

[`s3-570cfcc.patch`](s3-570cfcc.patch) is the one-line change of idea S3, whose commit is on no branch or pull request. [`s5-bd61d0c.patch`](s5-bd61d0c.patch) is the repair of low-degree rows of S5 and S17, with the arm setting `repair` that runs it; it is not part of the library. [`heap227-ef5bca6.patch`](heap227-ef5bca6.patch) and [`heap13-a4c4a3b.patch`](heap13-a4c4a3b.patch) are the measurement commits of the heap runs of #227 and #13, as `git format-patch` series on `6c1fa22` of main; no branch or pull request holds them. [`s26-6424495.patch`](s26-6424495.patch) is the commit of the runs of S26 (#275), a `git format-patch` series on `01a45b7` of main; the pull request was rebased, so no branch holds it. [`s297-7133f85.patch`](s297-7133f85.patch) is the research commit of S27 (#297, option A), a `git format-patch` series on `cc914fa` of main; it is not merged. [`s28-d24d2b9.patch`](s28-d24d2b9.patch) is the research commit of S28 (#297, option A with a fold into the largest segment), a `git format-patch` series of two commits on `cc914fa` of main, the first of which is that of S27; it is not merged.

## Add a run

Put the files in the pull request that records the result ([the rule](../../CONTRIBUTING.md#measurements)). From the root of the repository:

```
gh run download <run id> -D results/screen/<run id>
uv run --no-project python results/screen/index.py --fetch
uv run --no-project python results/screen/index.py
uv run --no-project python results/screen/index.py --check
```

`gh run download` makes one folder per artifact. If a run has a single artifact and your version of `gh` writes its files straight into the run folder, move them into a folder named after the artifact. Then say in `index.py` what the run belongs to. `--check` fails when a run that a file of the repository cites has neither its files here nor a stated reason, or when `index.md` is out of date.
