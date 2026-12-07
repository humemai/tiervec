# Own-vector experiment: runbook

How to run the experiment and what to know before touching it. The sections below are the old README's running sections (charter, shape and parts, working rules, queue lines, where things are), moved on 2026-11-08 verbatim and in their original order; each starts with a line naming its old line range. Rules are in PREREGISTRATION.md, changes in CHANGELOG.md, numbers in RESULTS.md. New rules are appended to PREREGISTRATION.md only, dated, before the run.

## Where things are

- [`PREREGISTRATION.md`](PREREGISTRATION.md): rules, arms, thresholds, readings (immutable except by dated amendments)
- [`CHANGELOG.md`](CHANGELOG.md): harness changes (fixes) and the "Not verified" statements as written
- [`RESULTS.md`](RESULTS.md): generated index of reports and run logs per study
- [`logs/`](logs/): run logs and generated reports
- [`THIRD_PARTY.md`](THIRD_PARTY.md): third-party notices
- [`native-image-smoke/`](native-image-smoke/): native image smoke test
- [`src/common/`](src/common/): sources, directory common
- [`src/flat/`](src/flat/): sources, directory flat
- [`src/graph/`](src/graph/): sources, directory graph
- [`src/harness/`](src/harness/): sources, directory harness
- [`src/harness-test/`](src/harness-test/): sources, directory harness-test
- [`src/ivf/`](src/ivf/): sources, directory ivf
- [`src/ladder/`](src/ladder/): sources, directory ladder
- [`src/ladder-rs/`](src/ladder-rs/): sources, directory ladder-rs
- [`src/tier/`](src/tier/): sources, directory tier
- [`../../VECTOR-PROGRAM.md`](../../VECTOR-PROGRAM.md): vector program (requirements R1 to R10)
- [`../../DECISIONS.md`](../../DECISIONS.md): DECISIONS #240 (repetition rule), #260, #262
- [`../../MEASURE-QUEUE.txt`](../../MEASURE-QUEUE.txt): live measure queue (comments carry the run rules)
- [`../../MEASURE-QUEUE.archive-20261108.txt`](../../MEASURE-QUEUE.archive-20261108.txt): archived queue lines of this study
- [`../../CORES.md`](../../CORES.md): core and memory rules for the lanes
- [`../../OPEN-ITEMS.md`](../../OPEN-ITEMS.md): master list of open items
- [`../../research/own-vector-results-digest-20261107.md`](../../research/own-vector-results-digest-20261107.md): results digest (generated)
- [`../../research/own-vector-tier-latency-20261107.md`](../../research/own-vector-tier-latency-20261107.md): tier latency code reading

---

*Old README lines 1-4 (RUN).*

<a id="title"></a>
# Own Java vector index for ArcadeDB: a one-day experiment (started 2026-11-07 ~15:40 KST; checkpoint about 2026-11-08 16:00 KST)

Decision (the user, 2026-11-07): "let's do our own java vector within arcadedb ... at least we spend maybe a day and see how far we can go". Theme: VECTOR-PROGRAM.md (agent-memory friendliness R1-R10), DECISIONS #260.

*Old README lines 5-7 (RUN).*

<a id="shape"></a>
## Shape: standalone first, engine second
Plain Java 25 (JDK from `~/build-scratch/exact-scan-micro-20261106/jdk25`, JDK 21 for a compatibility check), the Java Vector API (`--add-modules jdk.incubator.vector`), no dependencies except the jvector 4.0.2 jar used ONLY by the baseline harness (`~/build-scratch/jars-a3a5d12457/arcadedb-lib/jvector-4.0.2.jar`; its licence is Apache-2.0; our code is written from the papers and public descriptions, not copied from jvector, Lucene or any other library). Package `com.humemai.vec`. Engine integration (a provider behind LSM_VECTOR, the engine source map is research/engine-vector-lifecycle-20261107.md) is a second step and only if the numbers justify it.

*Old README lines 8-12 (RUN).*

<a id="parts"></a>
## Parts (one owner each, directories under src/)
- `src/flat` Flat tier: exact fp32 (dot, cosine, L2) with the Vector API; SQ8 (int8) and binary (sign bits, popcount) codes with fp32 rerank; bounded delta list; tombstones; append and search concurrent (copy-on-write chunks or equivalent, no lock on the read path); allow-list filter; serialize and load.
- `src/graph` Graph tier: an HNSW or Vamana style graph built from the papers; concurrent inserts, soft deletes, search with an allow-list, optional SQ8 vectors inside the graph, an immutable sealed form; a build that can run in a background thread while searches continue (atomic swap).
- `src/harness` Measurement: dataset readers (SIFT128 100k, dbpedia-openai3 768 and 1536 at 100k: find the files under `vector-quant-screen-20261025` and `exact-vs-graph-agent-memory-20261101`), exact ground truth, jvector 4.0.2 baseline runner, our indexes through one small interface (`add(id, vec)`, `delete(id)`, `search(q, k, allow)`, `size()`), metrics, one-line result rows (jsonl) and a table writer.

*Old README lines 31-33 (RUN).*

<a id="rules-for-working"></a>
## Rules for working (CORES.md queue guard, corrected 2026-11-07 15:5x)
No java compiler, `java`, `pytest` or `mvn` from a session shell, with or without `systemd-run` (the guard denies them on purpose; the earlier wording here that allowed capped `systemd-run` runs is withdrawn). Compile and test by editing, then re-arming the part's MEASURE-QUEUE line (`ownvec-flat-test`, `ownvec-graph-test`, `ownvec-harness-test`: delete `~/build-scratch/measure-queue/<name>.done` and `<name>.fail`, wait for the log under logs/). Static checks that are not guarded: `bash -n`, a Python compile() check, reading. Benchmarks at 100k go in MEASURE-QUEUE lines (cpus 8-11, untimed). No maven. uv for any Python. Commit explicit paths in the .notes repo (never `git add -A`, no push). Everything private until it works. Results are descriptive until a timed A/B (DECISIONS #240).

*Old README lines 86-88 (RUN), under "the ladder, how much of the gap to hnswlib and FAISS is inherent to Java".*

<a id="ladder--where-things-are"></a>
### Where things are
`src/ladder/{LadK,LadGraph,LadBase,LadSearch2,LadNative,LadSearch3,LadSearch4,Ladder}.java`, `src/ladder/native/ladder.c`, `src/ladder/test/LadderTest.java`, `build.sh`, `test.sh`, `ladder.sh <dataset> [pack|arms|ffm|yardstick]`, `pyoverhead.py`, `report.py`. Queue lines: `ownvec-ladder-test`, `ownvec-ladder-sift`, `ownvec-ladder-dbpedia` (the run lines carry `after=any:` the test marker). Results in `~/build-scratch/own-vector-20261107/results/ladder-<dataset>-<timestamp>/`; each run line ends by writing `logs/ladder-<dataset>-report.md`.

*Old README lines 140-142 (RUN), under "Amendment 1 to the scale and resource rules".*

<a id="amendment-1--queue-lines"></a>
### Queue lines (MEASURE-QUEUE.txt, above the first tier group, untimed, cores 8-11; comments above each line carry the GB and the earliest start)
`ownvec-fix2-test` (compile and 65 checks, `src/harness/test-fix2.sh`); the 100k set `ownvec-<ds>-flat-fix2` and `ownvec-<ds>-graph-fix2` for sift128, dbpedia768, dbpedia1536 (groups `flat-res` and `graph-res`, NEED_GB 7, after the test, `test -e` guard); `ownvec-gt-sift128m`, `ownvec-sift128m-flat-1m`, `-graph-1m`, `-graph-sq8-1m` (NEED_GB 7, not heavy); the heavy lines `ownvec-gt-dbpedia1536m` (NEED_GB 13), `ownvec-dbpedia1536m-flat-1m` (17), `ownvec-dbpedia1536m-graph-1m` (16), last in the block because a heavy line that waits for a closed lane holds back every line under it. All run times in the comments are ESTIMATES. After the runs: `uv run --no-project python -I src/harness/scale_report.py --out logs/scale-report.md` (S1, S2 and the 100k against 1M table). Re-arm a line by deleting its `.done` and `.fail` in `~/build-scratch/measure-queue`.

2026-11-09: the first run of `ownvec-fix2-test` failed one check (dbpedia1536m holds 999000 rows, Amendment 2 in PREREGISTRATION.md), and every line gated on it failed with it. The runner never retries a failed name, so each of those lines has a copy with the name plus 2 (`ownvec-fix2-test2`, `ownvec-sift128-flat-fix22`, ..., `ownvec-gt-dbpedia1536m2`, `ownvec-dbpedia1536m-flat-1m2`, `ownvec-dbpedia1536m-graph-1m2`), gates renamed to the retried names. The dbpedia1536m cells run with n=999000 (all rows of the directory).

*Old README lines 143-145 (RUN), under "Amendment 1 to the scale and resource rules".*

<a id="amendment-1--mini-plan"></a>
### Mini plan (not started, not queued): `dbpedia1536m` `graph-sq8-1m`
Needs a go from the campaign owner and a window: the mini runs one timed job at a time, cores 12-19 stay idle, and nothing runs beside a timed job (mini-idle-cores-stay-idle, mini-is-the-campaigns-machine). It is untimed work, so it waits for a gap between stages or for the end of the paper pass. Steps: (1) read-only status check on the mini (STATUS tail: no stage running, `no_turbo` irrelevant for an untimed job); (2) copy the harness sources of this folder, `base.npy`, `q.npy`, `meta.json` of `dbpedia-openai3-1536-1000000` (6.1 GB) and the ground truth file `gt/dbpedia1536m-n999000-nq1000-cosine-k100.gt` from the laptop (after `ownvec-gt-dbpedia1536m` finished, so the mini does not recompute it); (3) a JDK 25 and the jvector jars on the mini: NOT VERIFIED (run.sh and build.sh default to laptop paths; `JDK`, `CLASSES`, `OWNVEC_DATA`, `OWNVEC_GT`, `OWNVEC_RESULTS` override them); (4) one job on cores 0-3 through the campaign's own queue mechanism: `OWNVEC_ALLOW_BIG=1 bash suite.sh dbpedia1536m graph-sq8-1m` (defaults 16g heap, 18G cap; the mini has 61 GB); (5) copy the rows back and add them to the laptop's `recall.jsonl` only through a script, with the host named in the row header (the rows carry `cpu` and `cpus` in the file header; mini rows are never compared with laptop timings, only recall and memory are comparable). Estimated 1.5 to 3 h, not measured.

*Old README lines 301-303 (RUN), under "Tier policy rules T9 to T12".*

<a id="tier-policy--queue-lines-and-the-generated-report"></a>
### Queue lines and the generated report
`ownvec-tier-policy-test` (`src/harness/test-tier-policy.sh`: tier build and quick tests, harness build, the TieredIndex source of commit dc46fe44f extracted with `git show` and renamed `TieredIndexV0`, `src/harness-test/TierPolicyTest.java` with 42 checks: knobs, default path equal to the OLD code bit for bit (segment sizes, counters, hits with score bits through four forced seals, merges, a tail, deletes and replaces), cap 2 against cap 8 (top-10 sets equal for at least 98 percent of 200 queries, exact segment counts, the stats counters), splitBeam, tailKernel, `loopFields` and `activityProbe`, and `Bench.mixed` end to end on sift128 n=3000 with insertsPerTurn 20 and the default), then `ownvec-sift128-tier-policy` and `ownvec-dbpedia768-tier-policy` (`after=any:` the test markers, `test -e` guard on `.done`), placed after `ownvec-dbpedia768-tier-diag` and before the ladder. About 32 builds per dataset (graph 1, default 1, caps 5, S=2 baseline 1, tails 8, split and full 4, mixed 12): sift128 about 15 to 25 minutes, dbpedia768 about 45 to 90 minutes (ESTIMATE, from the tier-diag timing, not measured). Each run ends with `uv run --no-project python -I src/harness/tier_policy_report.py --dataset D` writing `logs/tier-policy-<ds>-report.md` (equal-recall interpolation, the VOID rule, the build-cost table, T9 and Q1 per cap, T10 per row with the per-phase p99, T11, T12 and the reading above computed from the rows); `--check suite.sh` asserts that the arm strings of the script equal the ones the group passes.

*Old README lines 365-367 (RUN), under "Tier p99 under heavy inserts: rules T13 to T16".*

<a id="tier-p99--queue-lines-run-time"></a>
### Queue lines, run time
`ownvec-tier-p99-test` (`src/harness/test-tier-p99.sh`: tier build and quick tests, harness build, the classifier selftest and the suite arm and throttle check, the pre-fix5 `TieredIndex` as `TieredIndexV0` with `TierPolicyTest` again (the regression of these changes: the default path equals the old code bit for bit) and `src/harness-test/TierP99Test.java` (32 checks: the task log is ordered, non-overlapping and inside a nanoTime bracket, also against a second `sealNow()` thread; the seal throttle; the `TierShims` columns; `Bench.mixed --p99` end to end on sift128 n=3000 with the GC log written through `JAVA_TOOL_OPTIONS`, trace line counts, marks, the dry mode), then `tier_p99_report.py --check-real` on that run's real row, trace and GC log), then `ownvec-sift128-tier-p99` and `ownvec-dbpedia768-tier-p99` (guard `test -e` on `.done`, `after=any:` the test markers), placed after `ownvec-dbpedia768-tier-policy` and before the ladder. Each run ends with `tier_p99_report.py --dataset D` writing `logs/tier-p99-<ds>-report.md`. Run time (ESTIMATE, from the `build_s` and `loop_s` of the policy mixed rows, not measured): a run is the build (13.5 s at cap 2, 8 s with the default config on sift128) plus about 6 s for JVM start, warm-up, two quiet passes of 3000 queries, the loop, the settle and four `System.gc()` calls, so about 20 s: 65 runs are 20 to 35 minutes on sift128; dbpedia768 builds about 6 times slower (diagnostic seal plus merge time 47.5 s against 8.0 s), so 1.5 to 2.5 hours, to be recomputed from the dbpedia768 mixed rows of the policy run when they exist.

*Old README lines 420-422 (RUN), under "Tier layout rules T17 to T20".*

<a id="tier-layout--queue-lines-run-time"></a>
### Queue lines, run time
`ownvec-tier-layout-test` (`src/harness/test-tier-layout.sh`: tier build and quick tests, harness build, `TierPolicyTest` again against the pre-fix5 `TieredIndex` (regression of the shim and Bench changes), the `TieredIndex` of commit 90256dde5 renamed `TieredIndexV0`, `src/harness-test/TierLayoutTest.java` with 40 checks: Config knob, default path equal to the old code bit for bit in two policies, the trigger at hand-computed sizes (nine seals of 300 rows on 4000: [4000,300], [4000,600], [4000,900], [5200], [5200,300], [5200,600], [5200,900], [5200,1200], [6700]; 7 merges, 2 into the big segment, 16100 rows rebuilt, 11900 of them by the big merges), the same sequence with ratio 0, the live-rows rule with deletes, top-10 sets equal across layouts for at least 98 percent of 200 queries with the full beam, the layout builder for m = 250, 500, 2000, n/2 and the tail variants, `Bench.mixed` paced on sift128 n=3000, the interplay with maxSegments 1, a large maxSegments and mergeFan 4; then `tier_layout_report.py --selftest` and `--check suite.sh`), then `ownvec-sift128-tier-layout` and `ownvec-dbpedia768-tier-layout` (guard `test -e` on `.done`, `after=any:` the test markers), placed after `ownvec-dbpedia768-tier-p99` and before the ladder. Each run ends with `tier_layout_report.py --dataset D` writing `logs/tier-layout-<ds>-report.md`. Run time (ESTIMATE from the policy runs, sift128 9 min and dbpedia768 42 min for about 32 builds, and from the merge speeds above, not measured): the recall arms are 15 builds, so about 4 min on sift128 and 20 min on dbpedia768; the 10 heavy arms are 5 to 8 min of build and loop on sift128 (cap 1 at tail 500 adds the settle of its rebuilds, about 2 min) and 45 to 55 min on dbpedia768 (cap 1 at tail 500 about 14 min of it); the 8 long arms are 150 s of loop each at 400 inserts per second on sift128 (265 s at X = 0.25) plus build and settle, about 30 min, and 600 s of loop each at 100 per second on dbpedia768 (1060 s at X = 0.25) plus build and settle, about 2 h. Total: sift128 about 45 min (35 to 70), dbpedia768 about 3 h (2.5 to 4.5).

*Old README lines 466-468 (RUN), under "Tier p99 warm-up control: rule T21".*

<a id="tier-p99-warm--queue-lines-run-time"></a>
### Queue lines, run time
`ownvec-tier-p99-warm-test` (`src/harness/test-tier-p99-warm.sh`: harness build, the python selftests and suite checks of both reports, compile of `TierP99Test` and `TierP99WarmTest`, `TierP99Test` again as the regression of the default path, then `TierP99WarmTest`: `Bench.mixed --p99 1 --warmTurns 5` end to end on sift128 n=3000, the same run without it, and the refusals; 17 checks), then `ownvec-sift128-tier-p99-warm` and `ownvec-dbpedia768-tier-p99-warm` (guard `test -e` on the test's `.done`, `after=any:` its markers), placed after `ownvec-dbpedia768-tier-p99` and before `ownvec-tier-layout-test`. Run time (ESTIMATES, not measured): sift128 20 runs of about 20 s each plus the warm turns and their settle (a settle at cap 2 can include a merge of the whole index, up to about 10 s), about 10 minutes; dbpedia768 builds about 6 times slower, so about 1 hour (recompute from the `build_s` and `loop_s` of the dbpedia768 tier-p99 rows once they exist). NEED_GB 7 as the other tier lines. Each run ends with `tier_p99_warm_report.py --dataset D`.

*Old README lines 504-506 (RUN), under "Rust smoke: rule T22".*

<a id="rust-smoke--queue-lines"></a>
### Queue lines
`ownvec-rust-test` (`build.sh`, `build-rust.sh`, `rust-test.sh`: the existing `LadderTest native` against the Rust vec library, the Rust scalar library and the Rust vec library with ordinary downcalls, `RustSmokeTest` on the vec and scalar libraries, and two refusal checks of the launcher) and `ownvec-rust-smoke` (`rust-smoke.sh`: build again from the current sources, the 7 arms times 5 repetitions times 2 datasets, then the report `logs/rust-smoke-report.md`), placed after `ownvec-dbpedia768-tier-layout` and before the ladder lines. Both start with `test -x $HOME/.cargo/bin/cargo &&` and carry `after=any:` the file `~/build-scratch/measure-queue/rust-toolchain.ok`; the run line also carries the test's `.done` and `.fail` markers and a `test -e` guard on the `.done`. Run time (ESTIMATE from the ladder protocol and the n=1 p50 of the table at the top of the ladder section, not measured): one arm JVM takes about 10 s on sift128 (start, base and pack load, 2 `ef` times 10 passes of 1000 queries) and about 30 s on dbpedia768, 35 JVMs per dataset, so about 6 and 17 minutes, plus about 2 minutes of builds: about 25 minutes when both pack files exist, more by one graph build per missing pack (the ladder lines rebuild the same pack later). The test line takes about 5 to 10 minutes. The first guess was 10 to 20 minutes for the run; the difference is the 70 JVMs of the protocol, and `REPS` can be lowered by hand for a first look but then the result is not T22b.

*Old README lines 507-509 (RUN), under "Rust smoke: rule T22".*

<a id="rust-smoke--sources"></a>
### Sources
`src/ladder/rust/{Cargo.toml,src/lib.rs}`, `src/ladder/{build-rust.sh,install-rust.sh,rust-test.sh,rust-smoke.sh,rust_smoke_report.py}`, `src/ladder-rs/{LadderRs,RustSmokeTest}.java`. The libraries land in `~/build-scratch/own-vector-20261107/ladder/native/` as `libladder_rs_vec.so` and `libladder_rs_scalar.so`, the launcher classes in `.../ladder/classes-rs`, the results in `~/build-scratch/own-vector-20261107/results/rust-smoke-<timestamp>/`.

*Old README lines 550-553 (RUN), under "Record-id reuse probe: rules T23 to T25".*

<a id="rid-reuse--queue-line-run-time"></a>
### Queue line, run time

`ownvec-tier-ridreuse-test` (MEASURE 0, cores 8-11, 3 GB), placed after `ownvec-dbpedia768-tier-layout` and before the ladder comment. ESTIMATE, not measured: the 13 real runs about 20 to 35 minutes (the two n=20000 configs dominate: about 8 graph builds of up to 20000 vectors per run, throttled merges of about 5 s, about 40 checkpoints of a few thousand searches), the 4 variant runs about 10 minutes. Output: `logs/ridreuse-test.out`; per-run files under `~/build-scratch/own-vector-20261107/ridreuse/results`.

*Old README lines 605-608 (RUN), under "Filter pushdown rules: T26 to T29".*

<a id="filter-pushdown-rules-t26-to-t29--queue-lines-run-time"></a>
### Queue lines, run time

`ownvec-filter-test`, `ownvec-sift128-filter`, `ownvec-dbpedia768-filter` (MEASURE 0, cores 8-11; test 3 GB, run lines 6 GB like the other groups), after `ownvec-dbpedia768-tier-layout` and before the ladder; the run lines wait for the test marker (`.done` or `.fail`) and run only after `.done`, as the layout lines do. ESTIMATE, not measured: test about 5 minutes; sift128 about 25 minutes (18 to 40: 6 builds of about 100 s in all, about 15 cells per graph-based arm that end in the exact scan at about 3 to 6 ms per query, 4 passes each); dbpedia768 about 75 minutes (60 to 120: builds about 9 minutes from the policy and layout reports, about 15 scan cells per graph-based arm at about 17 ms per query timed over 1 pass, the flat arm about 8 minutes, the filtered ground truth about 3 minutes once). Output: `logs/sift128-filter.out`, `logs/dbpedia768-filter.out`, `logs/filter-test.out`, `logs/filter-<ds>-report.md`.

