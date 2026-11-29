# #165: many small collections, one tier each against one shared tier

The files of the study whose [rules](https://github.com/humemai/tiervec/issues/165#issuecomment-7256944338) were posted before the first timed run. The result is posted on [#165](https://github.com/humemai/tiervec/issues/165). The code measured is commit `7d954a3`.

## Result

Measured on one laptop (Intel Core Ultra X9 388H, turbo on) with Temurin 25.0.5 on generated vectors of 384 dimensions: 3 reopen runs of 200 tiers per size, and 5 search rounds per cell, one fresh JVM per layout in each round.

- Valid: all 99 timed runs are clean and all 148 result files passed their checks.
- Cold open plus first search is under the bars at 20, 200, and 2,000 rows (1.2 to 6.6 ms at p50, at most 16.2 ms at p99).
- Checkpoint plus close is over the 20 ms bar at all three sizes (checkpoint 26.1 to 26.6 ms at p50).
- Layout: one tier per collection at 1,000 x 200, 1,000 x 2,000, and 10,000 x 200, the cells that decide. 10,000 x 20 is a trade-off.
- Not read: the skewed mix, 100 x 20, and 1,000 x 20. All their rounds were clean, but p50 differed between rounds by more than the limit.

## Files

| File | What it holds |
| --- | --- |
| `summary.md` | The output of `score.py`: every figure and verdict. For a cell that is not read it gives no latency |
| `search/<cell>/r<round>-<layout>.json` | One search run, with its throttle time and the noise samples that judged it. The runs of a cell that is not read are here too |
| `search/<cell>/r<round>.done` | Marks a round whose two runs finished in the same launch |
| `reopen/r<rows>/run<n>.json` | One reopen run of 200 tiers |
| `foot/*.json` | One footprint: cell, layout, and state |
| `build/*.json`, `reopen-build/*.json` | The builds that the other runs opened, with their build permits |
| `score.py` | Judges each timed run and writes `summary.md` |
| `night.sh` | The driver, with every command, heap size, and gate |
| `harness/` | The benchmark class, `ManyTiers.java`, on the public API |
| `PREREG-comment-165.md` | The text of the posted rules |
| `env.txt`, `SHA256SUMS` | The machine and the JDK, and the sums of the files that were pinned before the run |

To compute the figures again, from this folder (it rewrites `summary.md`, which should not change):

```
uv run --no-project python score.py report . full
```

Local paths are replaced: `kit` is the folder of the job, `kit/main` its output, `work` its working folder, `noise.jsonl` the output of the noise sampler, and `tiervec-repo` the clone. In `night.sh` the working folder, the sampler output, and the path of its gate library are shortened. This changed the `args` field of the result files and `night.sh`, so the sum of `night.sh` in `SHA256SUMS` is that of the file as it ran. The other three sums match the files here. Nothing else is changed. Left out are the gate library (`night_lib.sh`) and the noise sampler of the benchmark machine, so `night.sh` does not run as it stands, the logs, the compiled classes and the built indexes, and the plan of the job. Where a script names `PREREG.md`, that is the plan; its rules are the posted comment.
