# streaming-vector-bench

Which vector search library stays fast, small, and accurate when its vectors keep changing (adds, updates, deletes)?

14 libraries that run inside your own program, no database servers.

Every library runs in one process, on the CPU, through the same two tests at 100,000 and 1,000,000 vectors of 768 numbers:

- **Write-heavy**: a stream that is mostly adds, updates, and deletes, with a few searches between them.
- **Sliding window** (long use; `aging` in the files): a collection of constant size whose oldest rows are replaced by new ones, with some updates between them and one burst of deletes halfway. At 100,000 vectors the rows are replaced about three times over; at 1,000,000 vectors a little more than half of them are replaced, so that test says less about very long use. See [the method](docs/method.md).

## Results

One table for each size, with both tests side by side. A library passes only when it meets every limit in both tests.

All runs are on one machine. Within a test every library runs on the same kind of core: performance cores for write-heavy, the slower efficiency cores for the sliding window. So compare the libraries within a test, not the times of one test with those of the other.

### 100,000 vectors

<!-- table:100k -->
No results yet.
<!-- /table -->

### 1,000,000 vectors

<!-- table:1m -->
No results yet.
<!-- /table -->

## How to read the tables

- A cell is the median of the runs that ended with a result; column "runs" gives their number in the two tests. A library has three runs of each test, or five when it missed a limit in only some of the first three. The [full tables](docs/results.md) have each test on its own, with the lowest and the highest run and more measures: the search call alone, adds, updates, processor time, and disk.
- Libraries that passed both tests come first, then the order is by "search p99 with waits" in the test where it is worse. That is the slowest 1% of searches during the stream, including the wait behind a write or a clean-up. One thread sends all operations in order, so a search also waits when the write before it does; an application that searches from its own threads can see shorter waits.
- Every library is shown. One that missed a limit, crashed, or ran out of memory is shown with what happened: recall@10 of at least 0.95 at every checkpoint, search p99 with waits of at most 100 ms, no operation above 1 s, and no deleted row returned.
- "Stream not finished" means that the run stopped because an operation ended more than 30 seconds late. Its other figures cover only the part before that.
- Read recall first: the times of a library that lost recall are not comparable.
- "Peak memory" is the library's own memory without what the test program holds. RaBitQ-Library is the exception: it needs the original vectors for its rebuild and leaves them with the program, so they are added. "Load time" is from the write-heavy test, which runs on the faster cores.
- A line marked "reference" is there to compare against and is not a competitor.
- Several runs went side by side on one machine, never more than its cores allow. Read small differences as equal.

## Libraries

DiskANN3, FAISS, hnswlib, JVector, Lance, Lucene, NGT, Qdrant (Edge), RaBitQ-Library, ScaNN, SVS, USearch, VSAG, zvec, and an exact scan with FAISS as a reference line. Versions, vector forms, how each one changes its data, and what is not in the test: [libraries](docs/libraries.md).

## How the comparison is kept fair

Within a test: same rows, same stream, same pace, same kind of core, 2 CPUs and 2 threads, same recall target. Each library is built with its own default settings (the source of every value is in `kit/settings.tsv`); only the search effort is chosen, on queries that are not scored. Not everything is equal: vector forms differ, the adapters are mine, and some libraries are Java. Details: [fairness](docs/fairness.md).

## How to run it

See [`kit/`](docs/method.md#running-it): put the vector files in place, then run the labels `build`, `data`, `truth-100k`, `smoke`, `keep-100k`, and the timed runs in the order that `OUT=order` prints. To add a library, see [adding a library](docs/adding-a-library.md).

## Related work

Most well-known benchmarks build an index once and then only search it. What others have measured under change: [related work](docs/related-work.md).

## Limits

One machine, one data set, one process, warm caches, and no tuning of any library. The full list: [limits](docs/limits.md). The machine: [machine](docs/machine.md).

## History and license

The Git history before this benchmark belongs to an earlier, discontinued project. The code is licensed under Apache-2.0 (the `LICENSE` file).
