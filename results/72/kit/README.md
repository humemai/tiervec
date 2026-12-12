# #72: SQ8 against float32 on the sealed graph, timed half, laptop compare lane (2 cores)

The kit of the timed half of #72 (speed at matched recall@10 of the `sq8` graph against the float32 graph). The rules in `PREREG.md` are those posted on 2026-11-27, brought to the harness of today, and were written before any timed run. Nothing here is a result.

| File | What it holds |
| --- | --- |
| `PREREG.md` | The question, the cells, the validity rule, the decision, and the differences from the posted text |
| `config.env` | The pins: commit, JDK, checksum of the prep script, paths |
| `prep_set.py` | Makes the four data sets: `sift`, `dbpedia`, and `subset` (from the script of study 106, with `sift` added) |
| `run.sh` | `OUT=prep` (data, untimed, done once on a build slot), `OUT=smoke` and `OUT=smoke-native` (setup checks, no figure), then the main labels `jvm-100k`, `jvm-1m-sift`, `jvm-1m-dbp`, `nat-100k`, `nat-1m-sift`, `nat-1m-dbp` (`KIT_GRAAL` set in `config.env`) |
| `lib.sh`, `selfcheck.sh` | The co-runner list and (study 72) the throttle read, sourced by `run.sh`. `bash selfcheck.sh` checks them on a 100,000-line `ps` listing and (72) with two reads of the counters in a row; `run.sh` runs it before any timed work |
| `judge.py` | Judges each pair and prints the verdict tables: `uv run --no-project python -I -B judge.py report <out> <label>` |
| `SHA256SUMS` | Sums of the files above; `run.sh` refuses a kit that differs |

The launcher expects the job runner to confine it to exactly the lane's cores (2, `HUMEM_HOST_CPUS`). Memory claims are in `ESTIMATE.md`. Data is made once by `OUT=prep` under `KIT_WORK`; the main labels only read it.
