# Results

A result enters this folder as the files the kit wrote for one run: copy `kit/results/<label>/` here (`result.jsonl`, `env.txt`, `load.tsv`, `LINE`, `RAN`), for all runs of one measurement, together with `kit/results/build/machine.json` and the conformance outputs beside it. Do not edit a result file. Read `env.txt` before publishing: it must name no machine, user, or path.

The tables and the machine page are written by script:

```sh
uv run --no-project python -I kit/summary.py results --into README.md --into docs/results.md  # several results folders may be given
uv run --no-project python -I kit/machine.py render results/build/machine.json --into docs/machine.md
```
