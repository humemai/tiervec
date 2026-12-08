# Many writers and readers on one index (#60)

The measurement kit for the concurrency half of [#60](https://github.com/humemai/tiervec/issues/60): throughput and tail latency of one `TieredIndex` with several writer threads and several reader threads at once, while seals and merges run. It is a measurement, not a gate: it has no bar. The program is `ConcurrentWriters` in `src/bench`.

## What a run does

1. Loads 1,000,000 rows (the first 1,000,000 rows of the Cohere Wikipedia base file, 768 dimensions, dot product) with 4 writer threads, and waits until no seal or merge is due.
2. Runs cells of 60 s on that index, in this order. A cell is `w` writer threads and `r` reader threads. One writer step adds a fresh id (the vector of row `id mod n`) and then deletes the oldest live id, so the index holds 1,000,000 live rows after every cell; every cell ends with that count check.
   - Closed loop: `w` in 0, 1, 2, 4, 8 and `r` in 0, 1, 4, 8 (19 cells, without 0 and 0). A reader starts its next search when the last one ends.
   - Open loop: `w` in 0, 1, 2, 4, 8 with 4 readers at 100 searches per second each (latency counted from the scheduled start, so a stall is not hidden).
3. Prints one `CELL` line per cell and writes `results.tsv`, then a self check (a live id finds its own vector in the top 10) and the peak memory.

The answer to #60 is the table: write steps per second, add p50 / p99 / p999 / max, searches per second, search p50 / p99 / p999 / max, and the busy cores, per `(w, r)`. The columns `seals`, `merges`, `backpressureWaits` and `settleSeconds` say how much of a tail is the maintenance and not the index. `wrongAnswers` (a malformed answer or an id never issued) must be 0.

## Run it

```
cd research/60-concurrent-writers
OUT=build bash ./run_ab.sh                    # compile src/ (seconds)
CPUS=0-3 NICE=10 OUT=smoke bash ./run_ab.sh   # 20,000 rows, 3 s cells, about 2.5 minutes
OUT=w768-1m bash ./run_ab.sh                  # the measurement, on cores 4-15 (the laptop solo lane)
```

`SRC` (checkout holding `src/`), `CPUS`, `NICE`, `BUDGET_GB` (default 12, also the JVM's maximum heap) and `HOST_LABEL` are environment variables. The paths of the JDK and the data are in `config.env`. The data are the files of [`bench/vectors/manifest.json`](../../bench/vectors/manifest.json).

## Size

Memory: raw vectors are 3.1 GB at 1,000,000 rows and 768 dimensions; the run needs a heap and budget of 12 GiB (peak anonymous memory is printed on the `PEAK` line). Time: about 1.5 to 2 hours (load, then 24 cells of 60 s plus the wait for maintenance after each). Use a solo lane or the whole laptop: the largest cell has 16 threads.
