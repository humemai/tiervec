# How long a measured effort stays good over merges that keep the graph (#810)

## Rules, written before the run

A merge that keeps the graph of its base can keep the effort that the base measured (#746) instead of measuring it anew. The study picks the share of changed rows (rows added plus rows removed since the last measurement, over the rows of the segment) up to which it may.

- Data: Wikipedia (Cohere, 768 dimensions, 200,000 rows at the start) and case law (1,536 dimensions, 100,000 rows at the start), cosine.
- The rows are split by k-means into two groups of topics. The segment starts with rows of the first group. Four ways of changing: rows of the same topics arrive (`grow`), rows are replaced by rows of the same topics (`replace`), and the same two with rows of the other topics (`topic-grow`, `topic-replace`).
- Queries: 400 rows of each group that are never added, scored against an exact scan. A recall is weighted by the share of the live rows that each group holds.
- At each step: the carried effort (measured on the first segment), the fresh effort (what a measurement of the merged segment chooses), and the recall at each effort.
- A share is acceptable when, at every step up to it in all eight runs, the recall at the carried effort is at least 0.95, or is at most 0.005 below the recall at the fresh effort. The share chosen is the largest of 0.05, 0.1, 0.2, 0.3, and 0.5 that is acceptable, then lowered one step as a margin when the next step up fails.
- One run each, on one laptop with other work on it: no time is a result.

## Run

Both data sets on 2026-12-23, on commit `ab054495` (before the change, so every merge measures: that is the fresh effort), with `rust/examples/drift810.rs`, 3 threads:

```
cargo run --release --example drift810 -- --data BASE.bin --work DIR --n 200000    # Wikipedia; --n 100000 for case law
```

One JSON line a step is in `wikipedia.ndjson` and `caselaw.ndjson`. The tables are printed by `uv run scripts/effort_drift_table.py`, and every step by the same with `--steps`.

## Results

| share changed, up to | steps | lowest recall at the carried effort | largest loss against a fresh measurement | fresh effort chosen |
|---:|---:|---:|---:|---|
| 0.05 | 16 | 0.9789 | 0.0131 | 120, 160, 320 |
| 0.10 | 24 | 0.9786 | 0.0131 | 80, 120, 160, 320 |
| 0.20 | 32 | 0.9777 | 0.0131 | 80, 120, 160, 240, 320 |
| 0.30 | 40 | 0.9773 | 0.0131 | 80, 120, 160, 240, 320 |
| 0.50 | 52 | 0.9773 | 0.0131 | 80, 120, 160, 240, 320 |
| 1.00 | 60 | 0.9769 | 0.0131 | 80, 120, 160, 240, 320 |

Carried effort: caselaw 120, wikipedia 120.
Lowest recall of the queries about the other topics: 0.9565 with such rows in the segment, 0.9357 with none.

## Reading

- The recall at the carried effort never fell below 0.977, with up to half the rows added or every row replaced, and also with rows of other topics. So every share passes, and the rule gives 0.5 (`REMEASURE_SHARE`).
- The fresh effort moves between 80 and 320 with no steady direction, also after a change of 5%: the estimate of the left-out rows lies near its target of 0.98, so a small difference picks another beam.
- 0.5 also bounds growth: a segment at most doubles between two measurements. Growth beyond that was not tested, and the effort that a segment needs rises with its size (#746).
- The study did not find where a carried effort stops being enough. Both first segments chose 120; a first segment that chose a smaller beam was not tested, nor was L2, nor 1,000,000 rows.
