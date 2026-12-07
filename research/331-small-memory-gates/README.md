# Small-memory gates on the benchmark host (#331)

The kit of the first run of the small-memory gates of [#331](https://github.com/humemai/tiervec/issues/331) on the benchmark host, and the result files of its finished claims. The bars are in [`results/331/bars.properties`](../../results/331/bars.properties). The program is `SmallMemoryGate` in `src/bench`. These files are records of what ran, not supported code.

| File | What it is |
|---|---|
| `README.txt` | The harness commit, the claims, and the way the cold opens were done. |
| `run_ab.sh` | The script of one claim (`build`, `smoke`, `s10-768`, `s10-1536`, and later `s100-768`, `s100-1536`). |
| `dropcache.py` | Drops the file cache of the gate directory with `posix_fadvise(DONTNEED)` for the cold opens, because the host has no passwordless `sudo` for a global drop. Say so with any figure of gate 6. |
| `config.env`, `SHA256SUMS` | The pins, and the checksums that `run_ab.sh` checks. They cover the `src/` archive of the kit, which is `git archive` of the harness commit and is not copied here. |

The result files are in [`results/331/runs/20261207/<claim>/`](../../results/331/runs/20261207). The data are generated. Gates 8 and 11 are not in the program, so the exit code 3 is the expected one. The two runs here are at 1,000 collections, the rehearsal scale. To print the counts per run:

```
uv run --no-project python -I research/321-release-gates/summarize.py
```

As in [`research/README.md`](../README.md#edits), I replaced the home directory in paths with `~`. The plumbing claims (`build`, `smoke`) report nothing and are not copied.
