# Contributing to tiervec

tiervec is a Java library of vector-index algorithms that is meant to run inside a database engine. It is experimental: the first release is `0.1.0` and the API is not stable yet (see [docs/STATUS.md](docs/STATUS.md)). Small, focused contributions are welcome.

## Licence

tiervec is licensed under the [Apache License 2.0](LICENSE). When you submit a contribution, you agree that it is licensed under the same terms (Section 5 of the licence). You keep your copyright. There is no separate contributor agreement.

Do not copy code or text into the repository unless its licence is compatible with Apache 2.0. Papers and libraries that the work builds on are listed in [THIRD_PARTY.md](THIRD_PARTY.md). The library has no run-time dependencies, and a new one needs a strong reason.

## Before you start

- A security problem is not an issue. Follow [SECURITY.md](SECURITY.md).
- A question is not a bug. See [SUPPORT.md](SUPPORT.md).
- Search the [open issues](https://github.com/humemai/tiervec/issues) first. If your idea is not there, open an issue and say what problem it solves. For a new feature or a change in behavior, wait for an answer before you write much code.
- Read [docs/DESIGN.md](docs/DESIGN.md) and [docs/PROVIDER-CONTRACT.md](docs/PROVIDER-CONTRACT.md). They say what the library does and what it promises to a host database.

## Build and test

You need JDK 21 or newer and Maven 3.9 or newer. The Java build is in `java/`; run Maven from the root of the repository with `-f java/pom.xml`, or from `java/` without it.

```
mvn -B -ntp -f java/pom.xml verify            # all fast tests: Vector API kernels, then the scalar twins
mvn -B -ntp -f java/pom.xml verify -Ppr       # the fast tests of an ordinary pull request (without the tag "postmerge")
mvn -B -ntp -f java/pom.xml verify -Pslow     # the long concurrency and stress tests (tag "slow")
```

The fast tests run on every pull request that changes a file they read, on JDK 21 and 25. An ordinary pull request leaves out the few of them that carry the tag `postmerge`. The slow tests take about 40 minutes per JDK, so they do not run on an ordinary pull request either: see [What CI runs, and when](#what-ci-runs-and-when). You do not have to run them on your own machine.

### Build the documentation

The site at <https://docs.humem.ai/tiervec/dev/> is built with MkDocs Material from the README, the other Markdown files in the repository root, and `docs/`. The hook `docs-site/hooks.py` turns the root files into pages and rewrites relative links: a link to another page stays a link to that page, and a link to any other file in the repository becomes a link to it on GitHub. The design system in `docs/brand` is a vendored copy. Do not edit it: change it in [humemai/design-system](https://github.com/humemai/design-system) and vendor it again. `bash docs/brand/verify.sh` checks the copy. To build the site as the check does:

```
uv run --no-project --python 3.12 --with-requirements docs-site/requirements.txt mkdocs build --strict
```

The build fails on a link that points nowhere. The workflow `deploy-docs.yml` publishes the site as `dev` when a change to the docs reaches `main`.

## Make a change

1. Fork the repository and branch from `main`.
2. Keep the change small. One pull request does one thing.
3. Add a test. A test for a bug fix must fail on the old code and pass on the new. Say in the pull request how you checked that.
4. Run the fast tests. A change in a kernel must keep the scalar twin and the Vector API form in agreement (see `KernDiffTest`).
5. Update the documentation that your change makes wrong: the README, the files in `docs/`, and the Javadoc.
6. Open a pull request. Say what changed and why, and write `Closes #N` for the issue it fixes.

Commit messages start with the area, then a short summary and the issue number, for example `Tests: replace absolute throughput floors in concurrency tests with an overlap proof (#59)`.

Pull requests are squash-merged into `main`, so the history is linear.

### Checks that must pass

Five checks are required before a merge:

- `fast tests (JDK 21)` (passes when its four parallel shards, `fast shard N (JDK 21)`, pass; the same for the other two)
- `fast tests (JDK 25)`
- `fast tests (Windows x64, JDK 21)`
- `Ensure SHA pinned actions`
- `docs build (strict)`

The other jobs (the benchmark smoke, and the arm64 and native image jobs where they run) are not required. A failure there is read like any other failure.

A fast test check shows as skipped when the pull request changes no file the fast tests read. A skipped check is not a failure, and it is not a pass either: no test ran.

### What CI runs, and when

The checks of an ordinary pull request should end in about 10 minutes, counted as the time in which at least one of its jobs runs (waiting for a runner is not counted), and never take more than 15 ([#154](https://github.com/humemai/tiervec/issues/154), [#285](https://github.com/humemai/tiervec/issues/285)). A test or a job that would make them longer runs on `main` after the merge, on a schedule, or on request instead.

| When | What runs |
| --- | --- |
| Every pull request | The documentation build, which also checks that the tables of `docs/EVIDENCE.md` and the scale row of the README are what the result files say (`scripts/evidence_tables.py --check`), and the workflow check. The fast tests (x86-64 Linux on JDK 21 and 25, Windows x64) without the tests tagged `postmerge`, and the benchmark smoke on JDK 21, each when the pull request changes a file it reads (below). The Maven Central dry run and the measurement workflows start only when the files they cover change (`mapped-rows.yml`, `poll-cost.yml`, `jvector-lost-rows.yml`, and `compactor-merges.yml` run on `main` instead). `scale-gates.yml`, the smoke of the [release gates](docs/BENCHMARKS.md#the-release-gates), starts on a pull request and on a push to `main` that change its program or its bars. |
| A pull request that changes `java/src/smoke`, `META-INF/native-image`, `Kern.java`, `Kernels.java`, `NKernels.java` or `native-image.yml` | The same, and the two x86-64 Linux native image jobs, `native image smoke` and `native image smoke (vector, x86-64 Linux)`. The five others (arm64 Linux, macOS arm64, Windows x64) run on `main`, on a pull request from a `release/` branch, and on one with the label `ci:slow`. |
| A pull request or a push to `main` that changes `rust/`, `java/src/main`, `java/pom.xml` or `rust.yml` | The same, and the Rust jobs on x86-64 and arm64 Linux: format, lints, the tests of the crate (the model test of the write path included), and the [test in which Java writes and Rust reads](rust/README.md#test); and on Linux, macOS, and Windows the job `directory lock`: a Java process holds the lock of an index directory and Rust must be refused, and the other way round ([issue #254](https://github.com/humemai/tiervec/issues/254)); and the jobs `loom`, `shuttle` and `miri` on the write path ([issue #426](https://github.com/humemai/tiervec/issues/426)). |
| A pull request or a push to `main` that changes `SmallMemoryGate.java`, `results/331/bars.properties` or `small-memory-gates.yml` | The same, and the job `small-memory gates smoke (JDK 21)` (about 3 minutes; not required). The rehearsal at 768 and 1,536 dimensions starts by hand only. |
| A pull request or a push to `main` that changes `java/src/main`, `MemoryPerRow.java`, `results/memory-per-row/bars.properties` or `memory-per-row.yml` | The same, and the job `bytes per row (JDK 21)` of `memory-per-row.yml` (about 3 minutes; not required): the bytes per row of the live graph and the tier at 20, 200, and 2,000 rows, with 1,024 and with 64 slots in a chunk. The heap at 100,000 rows with `vectorStorage` AUTO starts by hand only. |
| A pull request or a push to `main` that changes `java/src/main`, `AgeSealCheck.java`, `results/297/bars.properties` or `age-seal-work.yml` | The same, and the job `age seal work (JDK 21)` (about 1 minute; not required): the graph rows that a tier builds per row written for a slow writer, against the same tier without the seal by age ([issue #297](https://github.com/humemai/tiervec/issues/297)). |
| A pull request or a push to `main` that changes `research/`, `results/106`, `results/321`, `results/331` or `research-check.yml` | The same, and the job `research records` of `research-check.yml` (under a minute, not required): the scripts of `research/` parse and pass pyflakes, the JSON files parse, the tables that `read_results.py` prints for [#106](https://github.com/humemai/tiervec/issues/106) are the published ones, and every gate run folder has its files (`uv run --no-project python -I research/check.py` does the same by hand, [#390](https://github.com/humemai/tiervec/issues/390)). |
| A pull request from a `release/` branch | The same with all fast tests, the benchmark smoke on JDK 25 too, and the fast tests on arm64 Linux and arm64 macOS. |
| A pull request with the label `ci:slow` | The same, the benchmark smoke on JDK 25 too (from the next push), the slow tests on JDK 21 and 25 (about 40 minutes each), and the two slow crash tests on Windows x64. When the label is added, also the release gates on runners at 100,000 rows (`release-gates-runner.yml`, below). |
| A push to `main` | The documentation build and the workflow check. Every job of `ci.yml` (all fast tests, the arm64 fast tests, the benchmark smoke on JDK 21 and 25), unless the push changes only text or the results of past runs. The slow tests when it changes `java/src/main`, `java/src/test`, `java/pom.xml` or `slow-tests.yml`. All seven native image jobs when it changes `java/src/main`, `java/src/smoke` or their workflow file. `mapped-rows.yml`, `poll-cost.yml`, `jvector-lost-rows.yml`, and `compactor-merges.yml` when it changes their harness or their workflow file. |
| Every day at 19:17 UTC | The slow tests, on the head of `main`. |
| Every day at 04:31 UTC (100,000 rows), every day at 05:17 UTC (1,000,000 rows), and a push to `main` that changes `java/src/main`, the harness, `results/321/gates.properties`, `bench/vectors`, or `release-gates-runner.yml` | The release gates on runners at 100,000 rows, 768 and 1,536 dimensions (`release-gates-runner.yml`): the 32 checks of the gates that do not depend on timing, on the published data. Not required, and never on the pull request check list. A red run on `main` or on the schedule opens the issue "Release gates on runners failed (100k)", which a person closes. |
| By hand only (`workflow_dispatch`) | The recall sweep over `ef` (`ef-sweep.yml`, issue [#372](https://github.com/humemai/tiervec/issues/372)): the recall of the d768 gate at 100,000 rows with churn, at each `graph.efSearch` given, one job per seed (10 by default, 2 to 4 minutes each, in parallel), and a table of the minimum, median, and maximum over the seeds. It changes no bar and no default: `gh workflow run ef-sweep.yml -f efs=100,120,150,200 -f seeds=10`. |
| By hand only (`workflow_dispatch`) | The recall studies of the quantized codes (`quant-recall.yml`, issues [#73](https://github.com/humemai/tiervec/issues/73) and [#72](https://github.com/humemai/tiervec/issues/72)), all jobs at once, and a table from the result lines. `study=binary`: the recall@10 of `FlatIndex` with `Quant.BINARY` over `rerankFactor` on sift128 (up to 1,000,000 rows), dbpedia768, and dbpedia1536, one job per data set. `study=sq8`: one sealed graph of 100,000 rows, fp32 and with SQ8 codes, recall at `ef` 20 to 400 and the heap after the build, one job per data set and seed. `study=f16` and `study=q4` run the quantization screens S34 and S35 ([#563](https://github.com/humemai/tiervec/issues/563), [#564](https://github.com/humemai/tiervec/issues/564); the rules are in `docs/SCREEN-IDEAS.md`, "The quantization screens"): `-f study=f16 -f seeds=1,2,3`, `-f study=q4 -f seeds=1,2,3`, one job per data set (`dbpedia768`, `dbpedia1536`) and seed. Nothing is timed, and no bar or default changes: `gh workflow run quant-recall.yml -f study=binary`, `gh workflow run quant-recall.yml -f study=sq8 -f seeds=1,2,3`. |

The organization can run a limited number of jobs at once, so a job runs only when it can say something new ([#205](https://github.com/humemai/tiervec/issues/205)). On a pull request the job `changed files` of `ci.yml` decides:

- Neither the fast tests nor the benchmark smoke read text (`docs/`, `docs-site/`, the Markdown files in the root), `research/`, `results/`, `rust/`, `java/src/smoke/`, or the other workflows. The one exception is `docs/API.md`, which a fast test reads.
- The benchmark smoke alone reads `java/src/bench/`, `scripts/` and `.github/scripts/`. The fast tests alone read `java/src/test/`.
- Every other file, `java/src/main/`, `java/pom.xml` and `ci.yml` included, runs both. So does a pull request from a `release/` branch, and a failure of the job `changed files`.

When you add a test or a benchmark step that reads a file from one of the places a job does not read, change the rules in `ci.yml` in the same pull request.

Slow tests of pushes to `main` run one at a time. A run in progress is never cancelled; the newest push waits for it and replaces an older push that was still waiting, which then shows as cancelled. A release commit (message starting with `Release `) has a run of its own.

The tag `postmerge` is for a test of the fast set that takes long and that a pull request can merge without, because a cheaper run of the same check stays in the pull request. Today these are three of the four runs of `RidReuseTest`, about a minute each on a runner; the fourth runs on every pull request. To run all fast tests on a branch before the merge, use `gh workflow run ci.yml --ref <branch>` (it needs write access). On Linux the label `ci:slow` covers the same ground: `RidReuseLongTest` has those configurations and seeds, with every case of the probe.

To ask for the slow tests on a pull request, add the label `ci:slow`. If you cannot set labels, ask for it in the pull request and the maintainer adds it. The slow tests start when the label is added and run again on every later push to that pull request. Ask for them when a change touches what they cover: concurrent readers and writers, seals and merges, record-id reuse, or the batch paths. On a pull request without the label, the slow tests show as one skipped check, which is not a failure.

The slow tests also run by hand on any branch: `gh workflow run slow-tests.yml --ref <branch>`.

The screen of the agent-memory benchmark runs only by hand: `gh workflow run screen.yml --ref <branch>` compares variants of the index without timing anything ([The screen](docs/AGENT-MEMORY-BENCHMARK.md#the-screen)). An idea for the index is listed in [docs/SCREEN-IDEAS.md](docs/SCREEN-IDEAS.md) before its first run.

The arm64 fast tests and the arm64, macOS, and Windows native image jobs do not run on an ordinary pull request. When a change can behave differently on arm64 or in a native image (a kernel, for example), start them on the branch before the merge: `gh workflow run ci.yml --ref <branch>` (every job of `ci.yml`) and `gh workflow run native-image.yml --ref <branch>`. This needs write access, so ask the maintainer if you do not have it. When one of these jobs is red on `main`, the workflow opens the issue "arm64 tests are red on main" or "Native image jobs are red on main", or comments on it when it is already open.

When a fast test job on x86-64 Linux or Windows is red on `main`, the workflow opens the issue "Fast tests are red on main", and when a slow run on `main` is red, the issue "Slow tests are red on main"; it comments on the issue when that is already open. The slow tests are in `.github/workflows/slow-tests.yml`; the other tests are in `ci.yml`.

### Workflow files

Every action in `.github/workflows/` is pinned to a full commit SHA, with the version as a comment. A floating tag fails the check `Ensure SHA pinned actions`.

### Measurements

Do not put a performance number in a pull request or in the documentation unless you can say how it was measured: the hardware, the JDK, the data, the number of runs. Timing numbers from the shared GitHub runners are useful as ratios between two things measured in the same run. They are not absolute speed.

Every study or screen records its rules before the run, and puts its result files in [`results/`](results/) in the same pull request that records the result. This holds for a failed idea too, and the record names the commit of any code that was removed. The files of a screen run go into [`results/screen/`](results/screen/README.md#add-a-run).

## Conduct

Be polite and be specific. Disagree with the code or the idea, not with the person. Harassment is not tolerated, and the maintainer may remove comments and block people who harass others.
