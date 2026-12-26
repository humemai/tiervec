# Method

## The two tests

The two tests are separate runs, each from a fresh load, because they ask different things: whether a library keeps up while its collection grows under many writes, and whether it stays good when its rows have been replaced many times. Both load the collection, replay a seeded stream of operations at 300 operations per second, and score ten or more checkpoints against exact answers computed beforehand. Every library gets the same stream: the same operations on the same rows in the same order. Latency is counted from the moment an operation was due, so a library that falls behind pays for it.

One thread sends the operations in order, one at a time. The second thread is for the library's clean-up, when the library allows it beside other calls. So a write that waits for a clean-up also holds up the searches that are due after it, even in a library whose searches can run beside its clean-up. JVector is the clearest case: only its writes have to wait for `cleanup()`, and its long search waits in the stream come from the writes before them. The [full tables](results.md) show the search call alone beside the figure with waits, so the two can be told apart.

| Test | The stream | Collection |
| --- | --- | --- |
| Write-heavy (`write` in the files) | Mostly adds, updates, and deletes, with 1 search for every 8 writes. It ends when a quarter of the stored rows are dead. | Grows and shrinks |
| Sliding window (`aging` in the files) | About 20% searches. Every add is followed by the delete of the oldest row, 10% of the writes are updates of a random row, and halfway the oldest tenth is deleted back to back. New rows arrive in clusters that drift. | Constant size |

| Sliding window | Operations | Adds | Updates | Rows added, as a share of the collection |
| --- | --- | --- | --- | --- |
| 100,000 vectors | 810,000 | 306,774 | 34,059 | 3.07 |
| 1,000,000 vectors | 1,500,000 | 568,287 | 63,323 | 0.57 |

At 100,000 vectors the rows are replaced about three times over. At 1,000,000 vectors a little more than half of them are replaced (0.57), so the test at that size says less about very long use.

## The search effort

After the load, the driver tries the values of one effort grid on queries that are not scored and takes the lowest that reaches recall@10 of 0.97. If none does, it takes the lowest within 0.002 of the best, when the best is at least 0.95. The effort then stays the same for the whole stream. The grid is the same for every library whose effort is a search beam width; a library with another kind of effort has its own grid, given in `kit/settings.tsv` (NGT: 1 plus epsilon; ScaNN: the number of partitions searched). Scored queries and effort queries are separate ranges.

## What is measured

- Recall@10 at every checkpoint, against exact search over the rows that are live at that moment.
- Search p50 and p99 back to back at the checkpoints, when nothing else runs in the library.
- Search p50 and p99 in the stream: the search call alone, while the library also handles writes and its clean-up. A wait inside the library, such as on its own lock, is part of the call.
- Search p99 in the stream with waits, counted from the moment the search was due: it includes the wait behind a slow write or a clean-up. The limit of 100 ms is on this figure.
- Add and update latency in the stream, counted the same way, and the slowest single operation.
- CPU seconds per 1,000 operations, and the load time.
- Memory of the library: the process's memory without what the driver held before the library was opened. The kernel's high-water mark is read for the load and for the stream. RaBitQ-Library stores its codes only, and its rebuild reads the original vectors, which stay with the test program. Those vectors are added to its memory: 293 MiB for 100,000 rows. An application that keeps them on disk would need less memory, and its rebuild would be slower.
- Disk use at the end, new rows that a search for their own vector does not find, and deleted rows that come back.

Each Java library gets the smallest of 1, 2, 4, 8, or 12 GB with which it finishes the tests: Lucene 1 GB at 100,000 vectors and 4 GB at 1,000,000, JVector 2 GB and 12 GB (its clean-up of deleted vectors ran out of memory with 8 GB). The memory of a Java library mostly shows the heap it was given.

The vector form of a library follows one rule. A library starts with its 8-bit form. If no search effort reaches recall .97 right after the load, it takes its next wider form (16 bit, then 32 bit). Build values stay the library's defaults. What happens to recall while the vectors change is the result, and nothing is tuned for it.

## Limits a library has to meet

Recall@10 of at least 0.95 at every checkpoint, search p99 with waits of at most 100 ms, no operation above 1 s, the stream finished, and no deleted row returned. A library that misses one is still shown.

A run stops early when an operation ends more than 30 seconds after it was due: the library cannot keep up, or one clean-up took that long. The table then says "stream not finished", and the figures of that run cover only the part before the stop. They can look better than the library is, because the slowest part is missing from them.

## Repeats

Three runs of every library and test. If a library misses a limit in some of them and meets it in others, two more runs are made. The [full tables](results.md) give the lowest and the highest run beside the median, so the spread is visible. `OUT=summary` names the runs that are still due.

## When a run does not count

A run is repeated, not counted, when it was stopped from outside, the disk failed, rows of the data left memory during the run, more than 1 in 1,000 searches took over 2 ms because a page of a mapped file had to be read from the disk again (unless the run was at its own memory limit, failed, or returned a deleted row: that is the library's own result), more runs went at the same time than the cores of their kind allow, or the processor was slowed by heat for more than 5% of the measured time (the [full tables](results.md) show the share when it is above 1%). The kit measures the heat, checks that the rows stay in memory, and leaves out the runs whose searches waited for the disk; the number of runs side by side is not checked by the kit and is up to whoever starts them. A crash of the library, a kill by the memory limit, and a returned deleted row are the library's results and are counted.

## Running it

You need Linux, a C and C++ compiler, CMake, Rust through rustup, [uv](https://docs.astral.sh/uv/), and for Lucene and JVector a JDK (`KIT_JDK`). Some libraries need more; each adapter folder has its fetch and build scripts.

The data is two files in `KIT_DATA`: a pool of rows and a file of 5,000 queries, both Cohere embeddings of Wikipedia text with 768 numbers. A file is a 32-bit row count, a 32-bit dimension, and 32-bit floats. The names and the row ranges are in `kit/config.env`.

Set `COMMIT` in `kit/config.env` to the commit to build (or `KIT_SRC` to a checkout), then run `bash kit/sums.sh`. A label is one step:

```sh
cd kit
OUT=build bash run_ab.sh
OUT=data bash run_ab.sh
OUT=truth-100k bash run_ab.sh
OUT=smoke bash run_ab.sh
OUT=order bash run_ab.sh
OUT=keep-100k bash run_ab.sh &
systemd-run --user --scope -p CPUQuota=200% -p MemoryMax=8G -p MemorySwapMax=0 env OUT=hnswlib-100k-write-r1 bash run_ab.sh
OUT=summary bash run_ab.sh
```

A timed run refuses to start unless its control group limits it to 2 CPUs and to the memory of its size and test, with no swap (`memory.swap.max` of 0 on a machine that has swap). On a processor with performance and efficiency cores, write-heavy runs go on the first kind and sliding-window runs on the second (`AllowedCPUs=` of systemd, or empty `CORE_write` and `CORE_aging` in the config to switch the check off).
