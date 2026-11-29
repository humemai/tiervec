# #216: sealing the tail beside a running merge, without and with a fold

Two timed studies on one laptop (Intel Core Ultra X9 388H, turbo on, Temurin 25.0.5). Each compares `main` with a change, under rules posted on [#216](https://github.com/humemai/tiervec/issues/216) before its first timed run. The question was whether the change should be on by default or opt-in. The results are posted on the issue.

| Folder | Compared | Rules | Result comment | Counted pairs | Decision by the rules |
| --- | --- | --- | --- | ---: | --- |
| `first/` | `main` (`2feb677`) against #217 (`6723b16`) | [posted](https://github.com/humemai/tiervec/issues/216#issuecomment-7259830129) | [result](https://github.com/humemai/tiervec/issues/216#issuecomment-7261868382) | 20 | opt-in |
| `second/` | `main` (`e068d5b`) against #234 (`6d1e580`: #217 rebased, plus the fold) | [posted](https://github.com/humemai/tiervec/issues/216#issuecomment-7262047228) | [result](https://github.com/humemai/tiervec/issues/216#issuecomment-7263525917) | 20 | opt-in |

The bounds that failed, change against `main` (median over pairs):

- `first/`: P2a in `defdel` (p50 +22.5%, p99 +0.3%). The p50 bound is +10% and the p99 bound +25%.
- `second/`: P2a in `defdel` (p50 +17.6%, p99 -3.9%); P2b in `defdel` (p50 +10.2%, p99 +23.3%).

In every cell where `main` made adds wait, the wait rule (P1) passed in both studies, and so did the rule for ordinary default use (P3). Neither change was on `main` when these files were added: #217 and #234 hold the code at the commits named above.

## Files

Both folders have the same layout.

| File | What it holds |
| --- | --- |
| `rules-comment.md` | The text of the posted rules |
| `main/summary.md` | The output of `score.py`: every figure and verdict |
| `main/runs/<cell>.r<round>.<base or head>.txt` | One timed run (`base` is `main`, `head` the change), with its host state, merges, and delays of adds |
| `main/runs/<cell>.r<round>.done` | Marks a pair whose two runs finished in the same launch |
| `searches/*.searches.csv.gz` | Every search of the long-merge cells: start, end, rows in the index, segments, tail, recall |
| `score.py` | Judges each run, applies the rules, and writes `summary.md` |
| `night.sh` | The driver, with every command, heap size, and gate |
| `harness/` | The benchmark class, `SealAB.java`, on the public API (the same file in both studies) |
| `main/env.txt`, `SHA256SUMS`, `data-*.sha256` | The machine and the JDK, and the sums of the files that were pinned before the runs |
| `first/decompose.py`, `first/main/decompose.txt` | The split into before, during, and after the long merge, chosen after the figures. The second study declared it in advance and `score.py` prints it |
| `first/main/runs/layout-*` | Search latency of fixed layouts, information only |
| `first/prep_db768.py` | Makes the dbpedia768 set. The second study used the same files |

To compute the figures again, from `first/` or `second/` (it rewrites `main/summary.md`, which should not change):

```
uv run --no-project python score.py report main
```

and in `first/` also `uv run --no-project python decompose.py`, which prints `main/decompose.txt`. The heading of the second `summary.md` still carries the name of the first job.

Local paths are replaced: `kit` is the folder of a job, `work` its working folder, `work-first` that of the first job, `data` the data sets, `noise.jsonl` the output of the noise sampler, and `tiervec-repo` the clone. This changed the `PARAMS` and `DATASET` lines of the result files, `night.sh`, and a few lines of `score.py` and `decompose.py`, so the sums of those files in `SHA256SUMS` are of the files as they ran. Left out are the gate library (`night_lib.sh`) and the noise sampler of the benchmark machine, so `night.sh` does not run as it stands, the logs, the compiled classes, the per-add records, and the per-search records of the control cell.
