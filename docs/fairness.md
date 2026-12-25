# Fairness

## What is equal

- The same rows and the same stream of operations, at the same pace of 300 operations per second.
- The same 2 CPUs and 2 threads, and one memory limit for every library of a test and size.
- The same recall target, and the same grid of search efforts when it is not reached.
- Each library is built with its own default settings. The source of every value is in the comment above its line in `kit/settings.tsv`. Nothing is tuned.
- Only the search effort is chosen, by the same rule, on queries that are separate from the scored ones.
- Three runs each, up to five when they differ by more than 5%.
- A library that misses a limit is shown with the limit it missed.

## What is not equal

- **Vector form.** A library starts with its 8-bit form. If no search effort reaches recall .97 right after the load, it takes its next wider form (16 bit, then 32 bit). Build values stay the library's defaults. What happens to recall while the vectors change is the result, and nothing is tuned for it. A form changes both memory and recall. See [libraries](libraries.md).
- **The adapters are mine.** Every library is called through an adapter written for this benchmark. A library's authors might call it better.
- **Clean-up.** For libraries that mark deletes and have no clean-up of their own (FAISS HNSW and RaBitQ-Library), the adapter rebuilds the index when a tenth of the rows are dead. SVS, VSAG, and others have their own calls, and the adapter decides when to make them.
- **A shared machine.** Several runs, and at times the build of another library, ran on the machine at the same time, so a run did not always have the same neighbors. Each run has its own 2 CPUs and memory limit, but all share the last cache, memory bandwidth, and the disk. The repeated runs of a library show how much this changed its numbers: every table cell gives the lowest and the highest run.
- **Runtimes.** Lucene and JVector run on a Java virtual machine inside the process. The heap is taken as a whole. Each Java library gets the smallest of 1, 2, 4, 8, or 12 GB with which it finishes the tests: Lucene 1 GB at 100,000 vectors and 4 GB at 1,000,000, JVector 2 GB and 8 GB. The memory of a Java library mostly shows the heap it was given.
- **Threads.** The threads of an operation are the library's business within the 2 CPUs.

The adapters are checked by one conformance test before anything is measured (results against exact search, deleted rows never returned, errors instead of crashes).
