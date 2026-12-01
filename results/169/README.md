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
