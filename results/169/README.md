# #169: what the fixed lane-sum order of the graph kernels costs

The files of the study whose [rules](https://github.com/humemai/tiervec/issues/169#issuecomment-7224291468) were posted before the first timed run and whose [result](https://github.com/humemai/tiervec/issues/169#issuecomment-7257418051) finds that the fixed order of [#105](https://github.com/humemai/tiervec/pull/105) costs search speed. [BENCHMARKS.md](../../docs/BENCHMARKS.md#the-cost-of-the-fixed-lane-order) has the table and the conditions. Arm `A` is commit `cbc3be7`, the parent of the merge of #105, arm `B` is commit `9128fa7`, that merge, and arm `Z` is the code of `A` again in its own JVMs.

| File | What it holds |
|---|---|
| `runs/r<round>.<jdk>.<kind>.s<slot>.<arm>.txt` | The result file of one run. `j21` and `j25` are the JDKs. The kinds are `micro` (the kernels, written by `KernMicro`) and `search` (written by `SearchP50`). |
| `runs/r<round>.<jdk>.<kind>.s<slot>.<arm>.meta.json` | The command, the cores, the start and end times, and the thermal throttle time of that run. |
| `units/r<round>.<jdk>.<kind>.done` | The runs of one unit (one round, JDK, and kind) in the order they ran, and the temperature at its start. |
| `report.py` | The script that computes every figure and verdict from `runs/` and `units/`. |
| `analysis.txt` | Its output on the benchmark host. |
| `harness/`, `study.py`, `run_ab.sh`, `compile.sh`, `config.env` | The harness: the Java classes that were measured with, the driver of the rounds, the launcher, the compile step, and the pins. |
| `sizing.py`, `sizing.out.txt` | The simulation made before the run to choose the number of rounds, on assumed spreads, and its output. |
| `env.txt` | The machine, the settings, the JDKs, and the SHA-256 of every file of the job. |
| `ident.json`, `classes-*.sha256` | The hashes of the compiled classes. |

To compute the figures again, from this folder:

```
uv run --no-project python report.py main .
```

The output matches `analysis.txt`.

To run the study again, the job folder also needs the two source trees, which are `src/main` of the two commits (`git archive <commit> src/main`, unpacked into `src/before` and `src/after`), a `SHA256SUMS` file over the job, and the paths in `config.env` set for the machine. The launcher also expects the core assignment of the job runner of the benchmark host.

Local paths and the host name are replaced (`kit` is the folder of the job, `kit/main` its output, `study-106` the folder with the JDKs, and `bench-host` the host), and comments in `study.py` and `run_ab.sh` name the job runner in other words. This changed `study.py`, `run_ab.sh`, `config.env`, `env.txt`, and the `meta.json` files, so the sums in `env.txt` of `study.py`, `run_ab.sh`, and `config.env` are those of the files as they ran. Nothing else is changed. Where a script names `PREREG.md`, that is the plan of the job; its rules are the posted comment above. Left out are the compiled classes, the `stderr` file of each run (the one line that the JVM prints about incubator modules), the logs of the job and of the job runner, the short setup run, and the plan.

## Second study: PR #214's lane order against the code before #105

Its [rules](https://github.com/humemai/tiervec/issues/169#issuecomment-7257738225) were posted before its first timed run, and by them its [result](https://github.com/humemai/tiervec/issues/169#issuecomment-7298648680) is `FAIL`. Arm `A` is commit `cbc3be7`, arm `B` is commit `9128fa7` with `VKern.java` of `e17a9d0` (the form of [PR #214](https://github.com/humemai/tiervec/pull/214)), and arm `Z` is the code of `A` again in its own JVMs. The figures, workloads, JDKs, and machine are those of the first study. The files are in `vs-before/`.

The run (`vkern169b-20261129`, finished 2026-11-30) had 1152 runs, 0 failed, and 0 unclean under the throttle rule. All 14 figures were read: 2 `COST`, 4 `AT THE MARGIN`, and 8 `WITHIN`. Neither search figure is `COST`. The outcome is `FAIL` because the `COST` figure `l2` at 768 on JDK 21 has the upper end 1.0449, which is not below the lower end that #105 had for it, 1.0400. The table has the two `COST` figures and the two search figures; [`analysis.txt`](vs-before/main/analysis.txt) has all 14. Above 1 means `B` is slower.

| Figure, dimension | JDK | `B` / `A` [95% interval] | Verdict |
| --- | --- | --- | --- |
| `l2`, 768 | 21 | 1.0389 [1.0331, 1.0449] | COST |
| `dotQ8`, 128 | 25 | 1.0459 [1.0428, 1.0491] | COST |
| search p50, 128 | 21 | 1.0221 [1.0107, 1.0336] | AT THE MARGIN |
| search p50, 128 | 25 | 1.0280 [1.0184, 1.0372] | AT THE MARGIN |

| File in `vs-before/` | What it holds |
|---|---|
| `main/` | The run. `runs/` and `units/` are as in the first study, `analysis.txt` is the output of `report.py` on the benchmark host, `env.txt` the machine, the settings, the JDKs, and the sums of the job files, and `lane-evidence.json` the job runner's record of the cores, temperatures, and throttling over the run. |
| `harness/`, `study.py`, `run_ab.sh`, `compile.sh`, `config.env`, `report.py` | The harness of this run: the Java classes that were measured with, the driver of the rounds, the launcher, the compile step, the pins, and the script that computes every figure and verdict. |
| `sizing.py`, `sizing.out.txt` | The simulation behind the number of rounds, and its output. |
| `ident.json`, `classes-*.sha256`, `SHA256SUMS` | The hashes of the two `VKern.class` files, of all compiled classes, and of the job files. |

To compute the figures again, from this folder:

```
uv run --no-project python vs-before/report.py main vs-before/main
```

The output matches `main/analysis.txt`.

To run the study again, the job folder also needs the two source trees: `src/before` is `src/main` of `cbc3be7`, and `src/after` is `src/main` of `9128fa7` with `VKern.java` of `e17a9d0`. `SHA256SUMS` has their sums. It also lists the plan of the job, so to check only the files that are here, run this in `vs-before/`:

```
grep -v -e '  PREREG.md$' -e '  src/' SHA256SUMS | sha256sum -c
```

The paths in `config.env` need to be set for the machine, with a new `SHA256SUMS` over the job. The launcher also expects the core assignment of the job runner of the benchmark host.

The home directory is written as `~` in `env.txt` and in the `meta.json` files. Nothing else is changed. Where a script names `PREREG.md`, that is the plan of the job; its rules are the posted comment above. Left out are the compiled classes, the `stderr` file of each run, the logs and samples of the job and of the job runner, the file lists given to `javac`, the source trees, the short setup run, and the plan.

## Third study: PR #214 against today's `main` (rules, before any timed run)

The first two studies timed a fixed lane order against the code before #105. This one asks a narrower, paired question on another machine: for the same result bits, is the form of [PR #214](https://github.com/humemai/tiervec/pull/214) faster or slower than the form on `main` today? It changes no rule of the first two studies. Its files go into `vs-main/`. `vs-main/analyze.py` applies the rules below and `vs-main/study.py` runs the rounds; both are committed here before the run, and the launcher, the pins, and the results follow after it.

| Item | Rule |
|---|---|
| Arms | A: `src/main` of `main` at the merge of these rules (the order of #105, computed with `slice`). B: the same tree with `VKern.java` of `e17a9d0`, the head of PR #214 (the same order, with one shuffle and four lane reads). Z: A again, in its own JVMs (the A/A control). A and B differ in `VKern.class` only |
| Figures | The 14 of the first two studies: nanoseconds per call of `dot`, `l2`, and `dotQ8` at 768 and 128 dimensions, and the p50 of single-thread search (20,000 clustered vectors of 128 dimensions, cosine, `efSearch` 100, 1,000 queries, `k` 10), each on JDK 21.0.12 and JDK 25.0.5. The harness is `harness/` of this folder, unchanged |
| Host | A laptop with an Intel Core Ultra X9 388H (AVX2, 8 float lanes): one compare lane of two efficiency cores (6 and 7), with no other lane or job running. Turbo is on and the governor is `powersave` (the laptop's settings, recorded in `env.txt`). Every JVM runs with `-Xms1g -Xmx1g -XX:+AlwaysPreTouch --add-modules jdk.incubator.vector` on both cores of the lane. The JDK 21 compiler builds both arms and the harness, and both JDKs run the same class files |
| Runs | Every run is a fresh JVM. A round has 6 JVMs per arm for the kernels and 2 per arm for the search, on each JDK. The order of the arms turns with the round and the slot, and the order of the JDKs and workloads with the round. 24 rounds, and more only while a figure has fewer than 20 clean rounds, up to 28. No new unit starts after 6 hours, or within 10 minutes of the lane's deadline. A round is clean for a figure when all its runs finished, passed their checks, and lost at most 1 percent of their time to thermal throttling |
| Checks that stop the job | A run on another JDK, on other cores, with other settings, or without the Vector API kernels with 8 float lanes; a run that loads another `VKern.class` than its arm's; a run whose result bits change between its first and last calls (any arm, since both forms are fixed orders); `dot` or `l2` result bits that differ between the arms of one round (both forms compute the same order). The harness reports 0 as the `dotQ8` bits for every class, so `VKernFixedOrderTest` covers the bits of `dotQ8` |

**Measures.** An arm's value in a round is the geometric mean of its JVMs. Per figure, B/A and Z/A are computed per round, and the estimate is the geometric mean of the round ratios with its 95 percent bootstrap interval over rounds (10,000 resamples, seed 1). Above 1 means the form of PR #214 is slower.

**Verdict of a figure**, applied in this order:

| Verdict | Rule |
|---|---|
| NOT READ | fewer than 20 clean rounds; or the Z/A interval neither holds 1 nor lies within 0.97 to 1.03; or (search only) recall B/A or Z/A is outside 0.995 to 1.005; or the upper end of the B/A interval divided by its lower end is above 1.05 |
| FASTER | the upper end is below 0.95 |
| SLOWER | the lower end is above 1.05 |
| SAME | anything else: no difference of 5 percent is shown |

**What a result changes:**

| Outcome | Rule | What follows |
|---|---|---|
| INCOMPLETE | a figure is NOT READ | The whole study runs once more, unchanged, and the second run is the one reported. A figure that is still not read reports no ratio, and no outcome below is drawn from it |
| B SLOWER | a figure is SLOWER | PR #214 is not merged on this result |
| B FASTER | no figure is SLOWER and at least one is FASTER | The form of PR #214 gives the same bits faster on this laptop. This counts for merging PR #214 instead of keeping the form of #105, in the decision on the sum that #169 asks for |
| NO DIFFERENCE | every figure is SAME | Speed on this laptop does not choose between the two forms |

Not covered: performance cores, other machines, aarch64, 16 float lanes, native images, other JDKs, search at 768 dimensions, SQ8 search, and concurrent search. The figures of this laptop are not comparable with those of the first two studies (another machine, with turbo on). There is no correction for testing 14 figures.

### Third study: result

**Outcome: B FASTER.** Of the 14 figures 11 are `FASTER`, 0 are `SLOWER`, and 3 are `NOT READ`. The 11 read ratios (#214 over `main`) lie between 0.7085 and 0.9278; search p50 is 0.8739 on JDK 21 and 0.8974 on JDK 25. Below 1 means the form of #214 is faster. The three unread figures are `dot` at 128 on JDK 21, `l2` at 128 on JDK 21, and `dotQ8` at 128 on JDK 25: no ratio is reported for them, and the outcome says nothing about them.

The first run (`vs-main/main/`, 13:08 to 14:18 KST on 2026-12-01) left three figures unread, so the whole study ran once more, unchanged (`vs-main/main-r2/`, 15:10 to 16:20). The second run is the one reported. It left the same three figures unread, each because the upper end of its B/A interval divided by the lower end is above 1.05. `analyze.py` does not know which run it reads, so `main-r2/analysis.txt` also ends with `outcome: INCOMPLETE` and asks for the rerun that this run is. The rules allow no further run: the unread figures stay unread, and the outcome table, applied to the other 11, gives B FASTER.

| Figure, dimension | JDK | `main` | #214 | #214 / `main` [95% interval] | Verdict |
| --- | --- | ---: | ---: | --- | --- |
| search p50, 128 | 21 | 97.89 µs | 84.96 µs | 0.8739 [0.8664, 0.8817] | FASTER |
| search p50, 128 | 25 | 96.68 µs | 86.83 µs | 0.8974 [0.8928, 0.9020] | FASTER |
| `dot`, 128 | 21 | not read | not read | not read | NOT READ |
| `dot`, 128 | 25 | 17.80 ns | 13.57 ns | 0.7732 [0.7560, 0.7923] | FASTER |
| `l2`, 128 | 21 | not read | not read | not read | NOT READ |
| `l2`, 128 | 25 | 19.24 ns | 15.33 ns | 0.8026 [0.7886, 0.8182] | FASTER |
| `dotQ8`, 128 | 21 | 26.49 ns | 18.87 ns | 0.7085 [0.7046, 0.7120] | FASTER |
| `dotQ8`, 128 | 25 | not read | not read | not read | NOT READ |
| `dot`, 768 | 21 | 76.77 ns | 68.13 ns | 0.8888 [0.8845, 0.8934] | FASTER |
| `dot`, 768 | 25 | 72.56 ns | 66.52 ns | 0.9168 [0.9129, 0.9206] | FASTER |
| `l2`, 768 | 21 | 84.21 ns | 74.28 ns | 0.8842 [0.8805, 0.8879] | FASTER |
| `l2`, 768 | 25 | 80.05 ns | 72.64 ns | 0.9075 [0.9057, 0.9094] | FASTER |
| `dotQ8`, 768 | 21 | 116.64 ns | 106.38 ns | 0.9126 [0.9100, 0.9148] | FASTER |
| `dotQ8`, 768 | 25 | 113.69 ns | 105.48 ns | 0.9278 [0.9229, 0.9326] | FASTER |

The second run had 1152 runs, 0 failed, and 0 unclean under the throttle rule. The first had 1152 runs, 0 failed, and 6 unclean. Recall was the same in all arms.

**One rule was not kept.** During the second run, another job on the same laptop used one core among cores 12 to 15 from 15:30:15 to 15:33:51 KST. The study ran on cores 6 and 7, and its rules say that no other job runs. Six units overlap that time, at least in part: `r07.j25.search`, `r07.j25.micro`, `r08.j25.search`, `r08.j25.micro`, `r08.j21.search`, and `r08.j21.micro`. No run in them failed or was throttled. As a recount made after the run, for information only, `analyze.py` on a copy of `main-r2` without the `units/*.done` files of those six units gives the same verdict for all 14 figures. `lane-evidence.json` does not show that job (its `host_co_runners` is empty).

The arms are `main` at `4acabf0` (A and Z) and the same tree with `VKern.java` of `e17a9d0` (B). That file is the one merged with #214, and `VKern.java` on `main` had not changed since `4acabf0`. `main` had changed four other files under `src/main` by then ([#312](https://github.com/humemai/tiervec/pull/312), the plan of filtered searches; the study times no filtered search).

This is not a comparison with the code before #105. [The second study](https://github.com/humemai/tiervec/issues/169#issuecomment-7298648680) made that one for the same `VKern.java`, and by its rules it did not pass.

| File in `vs-main/` | What it holds |
|---|---|
| `main/`, `main-r2/` | The first run and the rerun. `runs/` and `units/` are as in the first study, `analysis.txt` is the output of `analyze.py` on the laptop, `env.txt` the machine, the settings, the JDKs, and the sums of the job files, and `lane-evidence.json` the job runner's record of the cores, temperatures, and throttling over the run. |
| `analyze.py`, `study.py` | The rules as code and the driver of the rounds, committed before the run. |
| `run_ab.sh`, `lanes_idle.py`, `pin.sh`, `config.env` | The launcher, its check that no other job of the job runner is active, the script that built and pinned the arms, and the pins. |
| `ident.json`, `classes.sha256`, `sources.sha256`, `jdk.sha256`, `SHA256SUMS` | The hashes of the two `VKern.class` files, of all compiled classes and their sources, of the JDKs, and of the job files. |

To compute the figures of the reported run again, from this folder:

```
uv run --no-project python vs-main/analyze.py main vs-main/main-r2
```

The output matches `main-r2/analysis.txt`. The command exits with status 3, because three figures are not read.

The home directory is written as `~` in `env.txt` and in the `meta.json` files. Nothing else is changed. Left out are the compiled classes, the `stderr` file of each run, the logs and samples of the job and of the job runner, and the short setup run.
