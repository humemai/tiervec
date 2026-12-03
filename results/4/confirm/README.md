# #4: the confirmatory run of the merge policy study

This folder is for the one confirmatory run that I named in [comment 7298727816](https://github.com/humemai/tiervec/issues/4#issuecomment-7298727816): the deciding arms of the [first study](../README.md) (`def`, `defaa`, `r10`, and `ref`), run again under its [rules](https://github.com/humemai/tiervec/issues/4#issuecomment-7213369181) and [write amplification bound](https://github.com/humemai/tiervec/issues/4#issuecomment-7202728329), unchanged, on new code. The files of the first study in `results/4/` stay as they are.

| What | First study | This run |
|---|---|---|
| Measured code | `6088804` | `4acabf0` (`main` on 2026-12-01, which has #234: the tail is sealed beside a long merge) |
| Arms | all 8 | `def`, `defaa`, `r10`, and `ref` |
| Setup smoke (never a result) | `def`, `r10`, `cap1`, and `ref` | `def`, `r10`, and `ref` |
| Busy share | seal seconds plus merge seconds | the time during which a seal or a merge ran: since #234 a seal can run inside a merge, so `PacedWrites` takes the union of the intervals |

Unchanged: the JDK, the JVM flags, both data sets and their checksums, the host and its checks (the solo lane of the benchmark host, 12 cpus, turbo off, governor `powersave`, 4 build threads), the workload, the figures, gates 1 to 3, the revert line, the validity and throttle rules, the stopping rule (rounds 1 to 5, then rounds 6 to 8 only for a data set that lacks clean pairs), one rerun of a data set after INVALID or WEAK, and every number printed by `report.py`.

**Decision**, as written in that comment: if gate 3 passes and gates 1 and 2 still pass on both data sets, I make the candidate (`maxSegments` 2, `mergeFan` 2, `mergeTriggerRatio` 0.10, `splitBeam` true) the default in a separate pull request, with the revert line figures written beside it. Otherwise the default stays. GRAY counts as not shown, and there is no further rerun after PASS, FAIL, or GRAY. `report.py` prints the DECISION line of the posted rules and, below it, a CONFIRMATORY READING line with this decision.

The kit (the rules, the scripts, and `src/main` and `src/bench` of `4acabf0`) is listed in its `SHA256SUMS`, whose sha256 is `56bb15b4f6187157f118f0af1d5705333f8366ba953f7363ea16075e575ae5d9`. ## Result

The run finished on 2026-12-02: 40 timed runs (4 arms, 2 data sets, 5 rounds), none unclean. The verdict is posted on [the issue](https://github.com/humemai/tiervec/issues/4#issuecomment-7365068299). The files:

| File | What it holds |
|---|---|
| `analysis.txt` | the output of `report.py` on `runs/` |
| `runs/` | one `.txt` (the harness output) and one `.meta.json` (the checks of the run) per timed run |
| `report.py`, `study.py`, `run_ab.sh`, `config.env` | the scripts and pins of the kit |
| `SHA256SUMS`, `data-dbpedia.sha256`, `data-sift.sha256` | the checksums of the kit and of the data |
| `env.txt`, `sources.txt`, `log.txt` | the host and the pins as run, the sources that were compiled, and the job log |
| `lane-evidence.json`, `lane-usage.json` | what the job runner recorded about the lane |

The per-sample lane log (`lane-samples.jsonl`, 800 KB) and the stdout logs of the runs stay on the benchmark host.
