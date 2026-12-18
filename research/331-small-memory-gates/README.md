# Small-memory gates on the benchmark host (#331)

The kit of the first run of the small-memory gates of [#331](https://github.com/humemai/tiervec/issues/331) on the benchmark host, and the result files of its finished claims. The bars are in [`results/331/bars.properties`](../../results/331/bars.properties). The program is `SmallMemoryGate` in `src/bench`. These files are records of what ran, not supported code.

| File | What it is |
|---|---|
| `README.txt` | The harness commit, the claims, and the way the cold opens were done. |
| `run_ab.sh` | The script of one claim (`build`, `smoke`, `s10-768`, `s10-1536`, and later `s100-768`, `s100-1536`). |
| `dropcache.py` | Drops the file cache of the gate directory with `posix_fadvise(DONTNEED)` for the cold opens, because the host has no passwordless `sudo` for a global drop. Say so with any figure of gate 6. |
| `config.env`, `SHA256SUMS` | The pins, and the checksums that `run_ab.sh` checks. They cover the `src/` archive of the kit, which is `git archive` of the harness commit and is not copied here. |

The result files are in [`results/331/runs/20261207/<claim>/`](../../results/331/runs/20261207). The data are generated. Gates 8 and 11 are not in the program, so the exit code 3 is the expected one. The two runs here are at 1,000 collections, the rehearsal scale. To print the counts per run:

```
uv run --no-project python -I research/321-release-gates/summarize.py
```

As in [`research/README.md`](../README.md#edits), I replaced the home directory in paths with `~`. The plumbing claims (`build`, `smoke`) report nothing and are not copied.

## Kit 20261209: all eleven gates at 10,000 collections

[`kits/20261209/`](kits/20261209) is the kit of the first run of gates 8 (one hour of mixed load) and 11 (SIGKILLs across collections) and of the 10,000-collection scale (`s100-768`, `s100-1536`). Its `src/` is `git archive` of `3d7878c3` ([#473](https://github.com/humemai/tiervec/pull/473)) and is not copied here. `run_ab.sh` takes a `flock` on `$GATE_WORK/.kit.lock` and uses a work folder of its own, so no other kit can share it. The claims run on the mini's whole-host lane after the gate jobs of #321.

## Kit 20261218: the Rust build, all eleven gates

The Java program was removed with the Java build ([#651](https://github.com/humemai/tiervec/issues/651)), so the gate has a Rust program: [`rust/examples/small_gate.rs`](../../rust/examples/small_gate.rs), which shares its host, output, and random-number code with [`scale_gate.rs`](../../rust/examples/scale_gate.rs) (`rust/examples/gate_common/mod.rs`). [`kits/20261218/`](kits/20261218) is its kit: `README.txt` (the question, the gates, the claims with their cpu, memory, and hours, and how a loaded host affects each gate, written before any run), `run_ab.sh` (claims `build`, `smoke`, and `s100-768-r1` to `r3` and `s100-1536-r1` to `r3`), `config.env`, `dropcache.py`, and `assemble.sh`, which builds the folder of the kit from a commit (`src/rust` and `results/331/bars.properties` are `git archive` of it, `SHA256SUMS` covers them). `score.py` reads [`results/331/bars.properties`](../../results/331/bars.properties), works the bar of every check out again from the run's own shape, compares it with the program's rows, and sets the exit code of the claim:

```
uv run --no-project python -I research/331-small-memory-gates/score.py results/331/bars.properties RUN_DIR
```

Where it differs from the Java program: the heap is the count of a counting global allocator and not the live heap of a JVM, and the mix is the one of the issue (450 collections of 2,000 rows and 50 of 20,000), where the Java program built 400 and 100. Both are written in `docs/BENCHMARKS.md`, "The small-memory gates". No run of this kit exists yet; the result files of the first runs go to `results/331/runs/`.

## Kit 20261218b: the same program on the published vectors

[`kits/20261218b/`](kits/20261218b) amends the kit above: the program reads the published vectors of the #321 gates (`--data`, `--queries`: one contiguous slice for each collection, held-out rows for every added row, queries from the query file of the set), the claims are `build`, `check`, `smoke`, `smoke-data-768`, `smoke-data-1536`, `s100-768-r1` to `r3` and `s100-1536-r1` to `r3`, and the memory claims are the expected use (20 GB at 768, 32 GB at 1,536) and not the bar. Gate 1 is reported only in a smoke. The runs of `20261218` used generated data: a first look, not the gate.
