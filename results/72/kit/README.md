# #72: SQ8 against float32 on the sealed graph, timed half

The kit of the timed half of #72 (speed at matched recall@10 of the `sq8` graph against the float32 graph). The rules in `PREREG.md` are those posted on 2026-11-27, brought to the harness of today, and were written before any timed run. Nothing here is a result.

| File | What it holds |
| --- | --- |
| `PREREG.md` | The question, the cells, the validity rule, the decision, and the differences from the posted text |
| `config.env` | The pins: commit, JDK, checksum of the prep script, paths |
| `prep_set.py` | Makes the four data sets: `sift`, `dbpedia`, and `subset` (from the script of study 106, with `sift` added) |
| `run.sh` | `OUT=prep` (data, untimed), `OUT=smoke` (setup check), `OUT=main` (the study on the JVM), `OUT=main-native` (the native image, needs `KIT_GRAAL`) |
| `lib.sh`, `selfcheck.sh` | The co-runner list and (study 72) the throttle read, sourced by `run.sh`. `bash selfcheck.sh` checks them on a 100,000-line `ps` listing and (72) with two reads of the counters in a row; `run.sh` runs it before any timed work |
| `judge.py` | Judges each pair and prints the verdict tables: `uv run --no-project python -I -B judge.py report <out> main` |
| `SHA256SUMS` | Sums of the files above; `run.sh` refuses a kit that differs |

The launcher expects the job runner to start it with `taskset` on at least 5 of its own cores. Memory: 14 GB of heap for the cell of dbpedia768 at 999,000 rows, so about 16 GB for the job.
