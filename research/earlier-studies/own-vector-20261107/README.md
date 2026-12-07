# Own Java vector index for ArcadeDB (one-day experiment, started 2026-11-07)

A standalone Java vector index (flat, graph, tiered, IVF, a ladder of rungs against hnswlib and FAISS, a Rust smoke) built in a day to see how far it goes. Theme: VECTOR-PROGRAM.md (R1 to R10), DECISIONS #260 and #262. Sources are under `src/`, run logs and reports under `logs/`.

This README replaced a long chronological file on 2026-11-08 (149 KB at the split, `check_split.py` proves the move line for line). That file mixed four jobs; they now live apart:

| file | holds |
|---|---|
| [PREREGISTRATION.md](PREREGISTRATION.md) | rules, arms, thresholds and readings written before the runs; immutable except by dated amendments; rule index with anchors |
| [RUNBOOK.md](RUNBOOK.md) | how to run: charter, working rules, queue lines, where things are |
| [CHANGELOG.md](CHANGELOG.md) | what each fix changed in the harness, and the "Not verified" statements as written (history, not state) |
| [RESULTS.md](RESULTS.md) | generated index of reports and run logs per study (`results_index.py`) |

New rules are appended to PREREGISTRATION.md, dated, before the run. Findings go to RESULTS.md and the reports, never into the rules. Sub-sections of a rule group that are not rules (queue lines, fix changelogs, "Not verified") moved to RUNBOOK.md and CHANGELOG.md; notes in PREREGISTRATION.md say where each went.

MEASURE-QUEUE comments cite the old section titles. Old section title to new place:

| old section title | new file | anchor |
|---|---|---|
| Pre-registered rules | PREREGISTRATION.md | [#prereg-fg](PREREGISTRATION.md#prereg-fg) |
| Tier rules | PREREGISTRATION.md | [#tier-rules](PREREGISTRATION.md#tier-rules) |
| Rules for working | RUNBOOK.md | [#rules-for-working](RUNBOOK.md#rules-for-working) |
| Fairness fixes after the first digest | CHANGELOG.md | [#fairness-fixes](CHANGELOG.md#fairness-fixes) |
| the ladder, how much of the gap to hnswlib and FAISS is inherent to Java | PREREGISTRATION.md | [#ladder](PREREGISTRATION.md#ladder) |
| Scale and resource rules | PREREGISTRATION.md | [#scale-rules](PREREGISTRATION.md#scale-rules) |
| Amendment 1 to the scale and resource rules | PREREGISTRATION.md | [#amendment-1](PREREGISTRATION.md#amendment-1) |
| Tier diagnosis rules T6 to T8, pre-registered BEFORE the diagnostic run | PREREGISTRATION.md | [#tier-diagnosis](PREREGISTRATION.md#tier-diagnosis) |
| IVF rules | PREREGISTRATION.md | [#ivf-rules](PREREGISTRATION.md#ivf-rules) |
| Tier policy rules T9 to T12 | PREREGISTRATION.md | [#tier-policy](PREREGISTRATION.md#tier-policy) |
| Tier p99 under heavy inserts: rules T13 to T16 | PREREGISTRATION.md | [#tier-p99](PREREGISTRATION.md#tier-p99) |
| Tier layout rules T17 to T20 | PREREGISTRATION.md | [#tier-layout](PREREGISTRATION.md#tier-layout) |
| Tier p99 warm-up control: rule T21 | PREREGISTRATION.md | [#tier-p99-warm](PREREGISTRATION.md#tier-p99-warm) |
| Rust smoke: rule T22 | PREREGISTRATION.md | [#rust-smoke](PREREGISTRATION.md#rust-smoke) |
| Record-id reuse probe: rules T23 to T25 | PREREGISTRATION.md | [#rid-reuse](PREREGISTRATION.md#rid-reuse) |
| fix8: GraphIndex.consolidate race | CHANGELOG.md | [#fix8-graphindex-consolidate-race](CHANGELOG.md#fix8-graphindex-consolidate-race) |
| Filter pushdown rules: T26 to T29 | PREREGISTRATION.md | [#filter-pushdown-rules-t26-to-t29](PREREGISTRATION.md#filter-pushdown-rules-t26-to-t29) |
| rule F1 (cited by id) | PREREGISTRATION.md | [#f1](PREREGISTRATION.md#f1) |
| rule T1 (cited by id) | PREREGISTRATION.md | [#t1](PREREGISTRATION.md#t1) |
| rule T2 (cited by id) | PREREGISTRATION.md | [#t2](PREREGISTRATION.md#t2) |
| rule T3 (cited by id) | PREREGISTRATION.md | [#t3](PREREGISTRATION.md#t3) |
