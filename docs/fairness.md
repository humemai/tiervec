# Fairness

## What is equal

- The same rows and the same stream of operations, at the same pace of 300 operations per second.
- The same 2 CPUs and 2 threads, and one memory limit for every library of a test and size.
- The same recall target, and the same grid of search efforts when it is not reached.
- Each library is built with its own default settings. The source of every value is in the comment above its line in `kit/settings.tsv`. Nothing is tuned.
- Only the search effort is chosen, by the same rule, on queries that are separate from the scored ones.
- The same limit on how busy the machine is: never more runs at once than the cores allow, at 2 CPUs for each run.
- Three runs each, and two more when a library misses a limit in some runs and meets it in others.
- A library that misses a limit is shown with the limit it missed.

## What is not equal

- **Vector form.** A library starts with its 8-bit form. If no search effort reaches recall .97 right after the load, it takes its next wider form (16 bit, then 32 bit). Build values stay the library's defaults. What happens to recall while the vectors change is the result, and nothing is tuned for it. A form changes both memory and recall. See [libraries](libraries.md).
- **The adapters are mine.** Every library is called through an adapter written for this benchmark. A library's authors might call it better.
- **Freed memory.** The C allocator can keep memory that a library has freed, and the process then looks bigger than the library is. The adapters of FAISS, DiskANN3, Qdrant, RaBitQ-Library, ScaNN, and VSAG give such memory back to the system once, after the build (`malloc_trim`); FAISS, Qdrant, and RaBitQ-Library also after a rebuild. For hnswlib, NGT, SVS, and USearch it would change the figure by at most 12 MiB at 100,000 vectors, and for zvec by about 30. Lance keeps the most, 500 to 1,000 MiB of about 4,000 to 5,000, but it does so during the stream and not after the build. The full tables have a column without freed memory.
- **Clean-up.** For libraries that mark deletes and have no clean-up of their own (FAISS HNSW and RaBitQ-Library), the adapter rebuilds the index when a tenth of the rows are dead. SVS, VSAG, and others have their own calls, and the adapter decides when to make them.
- **A shared machine.** Up to 4 write-heavy runs and 6 sliding-window runs went side by side, each kind on its own kind of cores. A run may use 2 CPUs' worth of time and has its own memory limit, but it is not tied to two chosen cores: the operating system places it, and all runs share the last cache, memory bandwidth, and the disk. A run did not always have the same neighbors. The repeated runs of a library show how much this changed its numbers: every cell of the [full tables](results.md) gives the lowest and the highest run. In my first runs up to 11 sliding-window runs shared the 12 cores that have room for 6, and the slowest searches of several libraries got slower. None of those runs are counted: all of them were made again. Later the machine ran short of memory while large runs went side by side, and the system dropped mapped files of Qdrant and Lucene that they were using. Those runs, and the Lance runs of that time, were made again with memory set aside for such files.
- **Runtimes.** Lucene and JVector run on a Java virtual machine inside the process. The heap is taken as a whole. Each Java library gets the smallest of 1, 2, 4, 8, or 12 GB with which it finishes the tests: Lucene 1 GB at 100,000 vectors and 4 GB at 1,000,000, JVector 2 GB and 12 GB (its clean-up of deleted vectors ran out of memory with 8 GB). The memory of a Java library mostly shows the heap it was given.
- **Two builds.** All libraries except ScaNN were built and measured at commit `52bb8df2`, ScaNN at `1e8c63a4`. The later commit changes one adapter: ScaNN's now gives freed memory back to the system after the build, as the adapters named under "Freed memory" do. The test program is the same in both. `kit/config.env` now names a later commit, which changes names and comments but not what is measured.
- **Threads.** The threads of an operation are the library's business within the 2 CPUs. A clean-up, merge, or rebuild gets both threads in every library that can use them (FAISS, JVector, RaBitQ-Library, and zvec among them), so it is done sooner but competes with the searches.

The adapters are checked by one conformance test before anything is measured (results against exact search, deleted rows never returned, errors instead of crashes).
