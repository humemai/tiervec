# T21 rerun of c2t500-warm on sift128 (prepared 2026-11-08 08:31 KST, NOT queued, NOT run)

What it does: `run_rerun.sh` runs ONLY the arm `c2t500-warm` on sift128 in `P99_REPS` (default 10, refuses fewer) fresh JVMs, with the same build, ctor, workload, 150 warm-up turns, GC log and trace as the group `tier-p99-warm` of `suite.sh`. `suite.sh` cannot do it: it has no arm filter and always runs the four arms, and its reps start at 1 in `results/mixed.jsonl` and `p99/` (an arm filter would need an edit of a file running jobs read). `P99_REPS` and `P99_WARM_TURNS` are the only knobs; the queue line sets neither.

The rule it executes (PREREGISTRATION.md, T21): "a refutation with a `split` arm is called weak, and that arm is rerun", and, in its rerun bullet, "Rerun with 10 or more runs: every arm that is `split` or `short`, every arm with a median ratio between 1.5 and 2.5 ...". The first five runs of c2t500-warm: ratios 1.89 2.59 1.75 5.26 5.58, 3 of 5 above 2.0x, status `split`.

Count: the rule says "10 or more runs" of the arm. It does not say fresh or total, and it gives no cutoff for the verdict at 10 runs (T13 and T21 only say "at least 4 of 5"). A fresh 10 satisfies both readings. The patched scorer reports the first 5, the rerun alone and the pooled 15, and computes the verdict on the rerun alone (my default, not the rule's text). The cutoff `RERUN_FRAC` 0.8 (8 of 10 on one side, else `split`) is a PROPOSAL: pre-register both choices in PREREGISTRATION.md before the queue line starts.

What the rerun decides: T21 holds in sift128 if the rerun is `below` (condition 1) and the share of slow queries in the first 10 percent of turns stays under 40 percent (condition 2), with c2t2000-warm unchanged (`below`, 0 percent). `above` makes the refutation firm. `split` again leaves it refuted and weak. The other rerun triggers of the scoring (c2t2000-warm, c8t2000-warm, c8t500-warm, descriptive) are not covered here.

Raw output (all new; the first five runs, `results/mixed.jsonl` (tag `own-vector-20261107-fix6w`) and `p99/`, are not touched):
- rows: `~/build-scratch/own-vector-20261107/results-t21-rerun-c2t500/mixed.jsonl`, tag `own-vector-20261107-fix6w-c2t500-rerun`, reps 1 to 10
- traces and GC logs: `~/build-scratch/own-vector-20261107/p99-t21-rerun-c2t500/`
- log: `~/build-scratch/ownvec-sift128-tier-p99-warm-c2t500-rerun.log`, build log next to it (`.build.log`); the wrapper exits 3 unless exactly `P99_REPS` rows, traces and GC logs exist

Score afterwards: `research/own-vector-t21-warm-control-20261108.py` reads only `results/mixed.jsonl`, so apply `score-patch.md` first (exact diff, tested on a copy, output unchanged without the rerun file), then `uv run --no-project python -I own-vector-t21-warm-control-20261108.py`. A second rerun needs new directory names (the wrapper refuses an existing one).

Unverified: nothing here ran. No file under `src/` changed after the first warm run started (checked 2026-11-08 08:28), so the rerun builds the same sources, and the wrapper prints a source fingerprint to compare by hand with a later check. The length (about 3 to 4 minutes) is an ESTIMATE from the row timestamps of the first warm run.
