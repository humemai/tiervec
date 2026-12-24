# Results of the core bake-off

<!-- Written by results/make_tables.py from results/*/*.json, *.jsonl, and results/fair-752-clean-*/*/*.json. Do not edit by hand. -->


> **Warning: do not compare libraries with the tables of the earlier rounds (1,000,000 vectors, 100,000 vectors, and aging).** Checks after those runs found faults, and a clean round on fixed code replaces them.
>
> - **DiskANN3, every figure of speed, CPU, and build time: void.** It was compiled for the baseline x86-64 instruction set, without AVX2. At 100,000 vectors a build for the right CPU made searches about 1.5 times as fast, and writes and the build 2 times or more. Recall was not affected.
> - **CPU s per 1,000 operations, every library: void.** It counted the test program's own checking searches, which favoured tiervec by an estimated 8 to 9% against FAISS and Qdrant, and it left out maintenance still owed at the end.
> - **RaBitQ-Library at 1,000,000 vectors: CPU and latency figures hold no cleanup.** The stream left 18.7% of the rows dead, under its limit of 20%, so it never rebuilt. This holds for every setting with such a limit. About 1.4 GiB of its build peak came from the way our adapter called it.
> - **Add p99, update p99, and the slowest operation, every library:** the timer included the test program's read of the vector from a mapped file, which can stall for about 9 ms.
> - **vsag, memory:** about 180 MB too much at 100,000 vectors, from a 128 MiB block size that we left at its default. The same blocks lengthened its slowest calls.
> - **FAISS, memory:** our adapter kept one more copy of up to 100,000 rows during the build, so its peak can be up to about 300 MB too high.
> - **Own memory, every library:** it left out mapped index files (such as Qdrant's graph) and the vectors that RaBitQ-Library reads from the test program (about 3 GB at 1,000,000).
> - **Recall, every library:** 100 queries at a checkpoint leave a noise of about 0.005, so "meets the limits" near 0.95 is uncertain.


## Earlier rounds

This page lists the runs of the core bake-off ([#752](https://github.com/humemai/tiervec/issues/752)). It tests vector index libraries with one program and one stream of operations ([README](README.md)), on 768-dimensional text embeddings with cosine distance. The **write mix** loads 1,000,000 vectors and then runs 600,000 operations at 200 per second, mostly adds, updates, and deletes. The **aging** test holds 100,000 live vectors and replaces them about three times, in 810,000 operations at 300 per second. A run meets the limits when recall@10 is at least 0.95 at every checkpoint, the search p99 is at most 100 ms, no operation takes more than 1 second, and the run does not fall more than 30 seconds behind.

**These are single runs on a shared machine.** They are good for "meets the limits or not" and for large differences. They do not rank results that are close. The finalists run again alone, three times each.

How to read the tables:

- Each table of the write mix and of aging holds one stored form (what the index keeps of each vector) and one number of cores. Tables with 2 cores and tables with 4 cores cannot be compared.
- The sections on searches beside writes and on searches limited to one user's rows are different: their tables mix stored forms (the column says which), and their times count from the moment an operation was due.
- Rows that meet the limits come first, with the lowest peak of own memory first (the higher of the build and the stream). The other rows follow, each with the reason.
- **Own memory** is anonymous memory of the process. It includes about 0.1 GiB of the test program at 1,000,000 vectors. It does not include the mapped input file of vectors (about 3 GiB resident at 1,000,000).
- **Mapped files** is file-backed memory at the peak of the stream without the input file of vectors: index files that the library maps and that were in memory. A page mapped twice counts twice. The figure is approximate, and it is shown above 0.25 GiB.
- Latencies are work times. "due" adds the figure counted from the moment the operation was due, when it is much higher. The limits and the slowest operation are judged from the due moment.
- **Links** is the number of links per row on the base layer of the graph. Rows with different numbers are not on equal terms. "+ slack" (DiskANN3) means that a row may keep up to 1.3 times as many before its list is pruned.
- CPU time (of the earlier rounds) is for the whole process during the stream, so it includes merges, rebuilds, and the checks of the test program. The clean round counts it differently: see its section.
- **Effort** is the search effort that the test program chose: the least of its grid that reached recall 0.97 on queries that are not scored. "tuning target missed" means that no effort reached it: the latencies of the row are those of the effort with the best recall in the tuning, not of the target. In the fair round, they are those of the least effort within 0.002 of that best recall, and at least 0.95 when the best is. "top of the grid" means that the chosen effort is the highest that was tried.
- **Disk** is the size of a save at the end. "of it full vectors" is the part that is 16 or 32 bit vectors, where the adapter can tell; the rest is codes, graph, and ids.
- **Written** is what the process wrote to disk (`/proc/self/io`), for the build, for the save and the choice of the effort, and for the stream. A page counts when it is changed; "cancelled" bytes were removed again before they reached the disk. The test program writes no file in these windows.
- **Build** is the first load of all rows into an empty index. Every run builds with 3 threads, also on 2 cores.
- "-" means not measured or not there. A stopped run has figures only for the part that it ran.

Deleted rows that a search returned, over all runs: 0.


## Write mix at 1,000,000 vectors

The lowest recall is over 100 queries at each checkpoint.


### 8-bit codes only

Qdrant and Lance also keep the 32-bit rows on disk here. No search reads them.


**4 cores**

| Library | Run and settings | Links | Effort | Lowest recall@10 | Search p50 ms | Search p99 ms | Add p50 ms | Add p99 ms | Update p50 ms | Update p99 ms | Delete p50 ms | Delete p99 ms | Slowest op ms | Build s | Peak own GiB, build | Peak own GiB, stream | Own GiB, end | Mapped files GiB | Disk GiB | of it full vectors GiB | Written GiB, build | Written GiB, save and tune | Written GiB, stream | CPU s per 1,000 ops | New rows not found | Meets the limits |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| tiervec `67236473` | [`tv-c-onegraph-t5000`](results/bakeoff-752-1m-y-20261223/tv-c-onegraph-t5000-write.json): sq8=true, sq8Centered=true, sq8Only=true, maxSegments=1, mergeMode=INSERT, tailLimit=5000 | 32 | 240 | 0.977 | 1.56 | 2.96 | 0.03 | 0.07 | 0.03 | 0.07 | 0.01 | 0.03 | 23.7 | 200 | 1.7 | 2.0 | 1.4 | - | 1.01 | not measured | not measured | not measured | not measured | 1.48 | 0 of 21,425 | yes |
| tiervec `67236473` | [`tv-c-segments`](results/bakeoff-752-1m-y-20261223/tv-c-segments-write.json): sq8=true, sq8Centered=true, sq8Only=true, mergeMode=INSERT | 32 | 240 | 0.979 | 2.04 | 3.87 | 0.03 | 0.07 | 0.03 | 0.07 | 0.01 | 0.03 | 14.9 | 194 | 1.7 | 2.0 | 1.4 | - | 1.01 | not measured | not measured | not measured | not measured | 1.39 | 0 of 21,425 | yes |
| tiervec `b9226011` | [`tv-c-onegraph-t5000`](results/bakeoff-752-1m-z-20261224/tv-c-onegraph-t5000-write.json): sq8=true, sq8Centered=true, sq8Only=true, maxSegments=1, mergeMode=INSERT, tailLimit=5000 | 32 | 240 | 0.976 | 1.44 | 2.48 | 0.03 | 0.07 | 0.04 | 0.07 | 0.02 | 0.03 | 17.5 | 196 | 1.7 | 2.1 | 1.6 | - | 1.01 | 0.00 | 0.00 | 0.82 | 0.00 | 1.53 | 0 of 21,425 | yes |
| tiervec `b9226011` | [`tv-c-segments`](results/bakeoff-752-1m-z-20261224/tv-c-segments-write.json): sq8=true, sq8Centered=true, sq8Only=true, mergeMode=INSERT | 32 | 240 | 0.975 | 1.86 | 3.00 | 0.04 | 0.07 | 0.04 | 0.08 | 0.02 | 0.03 | 7.04 | 208 | 1.7 | 2.2 | 1.6 | - | 1.01 | 0.01 | 0.00 | 0.82 | 0.00 | 1.42 | 0 of 21,425 | yes |
| FAISS 1.16.1 | [`faiss-hnswsq8-m16`](results/bakeoff-752-1m-f-20261223/faiss-hnswsq8-m16-write.json): hnswsq, M=16, ef_construction=200, rerank_k=0 | 32 | 256 | 0.965 | 0.96 | 1.42 | 0.80 | 1.58 | 0.80 | 1.59 | 0.00 | 0.01 | 31.2 | 202 | 1.7 | 2.3 | 1.3 | - | 1.11 | not measured | not measured | not measured | not measured | 1.80 | 13 of 21,425 | yes |
| tiervec `96c684e5` | [`tv-c-onegraph-t5000`](results/bakeoff-752-1m-x-20261223/tv-c-onegraph-t5000-write.json): sq8=true, sq8Centered=true, sq8Only=true, maxSegments=1, mergeMode=INSERT, tailLimit=5000 | 32 | 240 | 0.977 | 1.68 | 3.61 | 0.02 | 0.04 | 0.02 | 0.04 | 0.01 | 0.03 | 18.0 | 202 | 2.4 | 2.0 | 1.4 | - | 1.01 | not measured | not measured | not measured | not measured | 2.41 | 0 of 21,425 | yes |
| tiervec `96c684e5` | [`tv-c-segments`](results/bakeoff-752-1m-x-20261223/tv-c-segments-write.json): sq8=true, sq8Centered=true, sq8Only=true, mergeMode=INSERT | 32 | 240 | 0.979 | 2.00 | 4.00 | 0.02 | 0.04 | 0.02 | 0.05 | 0.01 | 0.03 | 8.21 | 187 | 2.4 | 2.1 | 1.4 | - | 1.01 | not measured | not measured | not measured | not measured | 5.61 | 0 of 21,425 | yes |
| FAISS 1.16.1 | [`faiss-hnswsq8`](results/bakeoff-752-1m-20261222/faiss-hnswsq8-write.json): hnswsq, rerank_k=0 | 64 | 192 | 0.974 | 0.95 | 1.38 | 0.90 | 1.74 | 0.90 | 1.74 | 0.00 | 0.01 | 29.1 | 271 | 1.8 | 2.6 | 1.5 | - | 1.26 | not measured | not measured | not measured | not measured | 2.03 | 1 of 21,425 | yes |
| tiervec `0419bb98` | [`tv-sq8only-lean-centered`](results/bakeoff-752-1m-p4c-20261223/tv-sq8only-lean-centered-write.json): sq8=true, sq8Centered=true, sq8Only=true, mergeMode=INSERT | 32 | 240 | 0.975 | 1.83 | 4.53 | 0.02 | 0.04 | 0.02 | 0.04 | 0.01 | 0.02 | 65.1 | 201 | 2.4 | 3.7 | 1.4 | - | 1.01 | not measured | not measured | not measured | not measured | 5.36 | 0 of 21,425 | yes |
| tiervec `ee3519cb` | [`tiervec-sq8only`](results/bakeoff-752-1m-s-20261222/tiervec-sq8only-write.json): sq8=true, sq8Only=true | 32 | 640 (top of the grid, tuning target missed) | 0.950 | 6.94 | 19.0 (due 31.3) | 0.04 | 0.07 (due 14.7) | 0.04 | 0.07 (due 14.7) | 0.03 | 0.06 (due 14.8) | 488.2 | 411 | 7.7 | 7.8 | 1.2 | - | 0.96 | not measured | not measured | not measured | not measured | 15.27 | 0 of 21,425 | yes |
| tiervec `ee3519cb` | [`tiervec-sq8only-onegraph`](results/bakeoff-752-1m-one-20261222/tiervec-sq8only-onegraph-write.json): sq8=true, sq8Only=true, maxSegments=1, mergeMode=INSERT, tailLimit=10000 | 32 | 640 (top of the grid, tuning target missed) | 0.950 | 4.09 | 7.32 (due 30.5) | 0.03 | 0.05 (due 22.5) | 0.03 | 0.05 (due 24.7) | 0.02 | 0.03 (due 18.6) | 613.8 | 411 | 7.7 | 11.3 | 1.2 | - | 1.02 | not measured | not measured | not measured | not measured | 3.53 | 0 of 21,425 | yes |
| usearch 2.26.6 | [`usearch-i8`](results/bakeoff-752-1m-20261222/usearch-i8-write.json): dtype=i8 | 32 | 2048 (top of the grid, tuning target missed) | 0.854 | 8.01 | 11.2 (due 15.2) | 0.63 | 1.27 (due 6.76) | 0.63 | 1.26 (due 6.76) | 0.00 | 0.01 (due 6.07) | 99.9 | 363 | 1.1 | 1.3 | 1.3 | - | 0.99 | not measured | not measured | not measured | not measured | 1.67 | 56 of 21,425 | no: lowest recall 0.854 |
| DiskANN3 0.64.0+main | [`diskann3-sq8-r32-codes`](results/bakeoff-752-1m-f-20261223/diskann3-sq8-r32-codes-write.json): L_build=200, R=32, alpha=1.2, bits=8, repr=scalar, rerank=none | 32 + slack | 768 (top of the grid, tuning target missed) | 0.922 | 6.17 | 9.16 | 2.02 | 3.09 (due 5.81) | 3.03 | 4.45 (due 6.90) | 1.02 | 1.77 (due 4.50) | 143.7 | 528 | 1.6 | 1.4 | 1.4 | - | - | not measured | not measured | not measured | not measured | 2.88 | 0 of 21,425 | no: lowest recall 0.922 |
| Qdrant (`qdrant-edge`) 0.10.0 | [`qdrant-sq8-m16-codes`](results/bakeoff-752-1m-q4c-20261223/qdrant-sq8-m16-codes-write.json): rescore=false | 32 | 768 (top of the grid, tuning target missed) | 0.883 | 2.28 | 5.63 | 0.07 | 0.13 | 0.08 | 0.14 | 0.02 | 0.04 | 103.7 | 117 | 1.3 | 2.5 | 1.6 | 8.1 | 4.57 | not measured | not measured | not measured | not measured | 1.54 | 0 of 21,425 | no: lowest recall 0.883 |


**2 cores**

| Library | Run and settings | Links | Effort | Lowest recall@10 | Search p50 ms | Search p99 ms | Add p50 ms | Add p99 ms | Update p50 ms | Update p99 ms | Delete p50 ms | Delete p99 ms | Slowest op ms | Build s | Peak own GiB, build | Peak own GiB, stream | Own GiB, end | Mapped files GiB | Disk GiB | of it full vectors GiB | Written GiB, build | Written GiB, save and tune | Written GiB, stream | CPU s per 1,000 ops | New rows not found | Meets the limits |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| vsag 1.1.0 | [`vsag-sq8-b16`](results/bakeoff-752-1m-v2-20261223/vsag-sq8-b16-write.json): base=sq8, remove_batch=16, rerank=none | 32 | 640 | 0.964 | 2.07 | 3.94 (due 20.2) | 1.05 | 13.3 (due 20.2) | 1.07 | 25.6 | 0.01 | 11.7 (due 18.6) | 75.1 | 288 | 1.7 | 1.9 | 1.9 | - | 1.00 | not measured | not measured | not measured | not measured | 1.60 | 39 of 21,425 | yes |
| FAISS 1.16.1 | [`faiss-hnswsq8-m16`](results/bakeoff-752-1m-f2c-20261223/faiss-hnswsq8-m16-write.json): hnswsq, M=16, ef_construction=200, rerank_k=0 | 32 | 256 | 0.965 | 0.98 | 1.37 | 0.82 | 1.58 | 0.82 | 1.58 | 0.00 | 0.01 | 33.1 | 326 | 1.8 | 2.4 | 1.3 | - | 1.11 | not measured | not measured | not measured | not measured | 1.90 | 15 of 21,425 | yes |
| tiervec `0419bb98` | [`tv-sq8only-lean-centered`](results/bakeoff-752-1m-p-20261222/tv-sq8only-lean-centered-write.json): sq8=true, sq8Centered=true, sq8Only=true, mergeMode=INSERT | 32 | 240 | 0.978 | 1.84 | 5.07 | 0.01 | 0.05 (due 2.91) | 0.02 | 0.05 (due 2.93) | 0.01 | 0.03 (due 2.91) | 15.5 | 286 | 2.4 | 3.6 | 1.2 | - | 1.01 | not measured | not measured | not measured | not measured | 5.95 | 0 of 21,425 | yes |
| RaBitQ-Library 0.10.1 | [`rabitq8-m16`](results/bakeoff-752-1m-r2-20261223/rabitq8-m16-write.json): nbits=8 | 32 | 240 | 0.966 | 0.35 | 0.49 | 2.09 | 4.31 | 2.09 | 4.32 | 0.00 | 0.01 | 19.8 | 475 | 5.3 | 10.8 | 1.5 | - | 1.04 | not measured | not measured | not measured | not measured | 3.86 | 42 of 21,425 | yes |
| tiervec `0419bb98` | [`tv-sq8only-lean`](results/bakeoff-752-1m-p-20261222/tv-sq8only-lean-write.json): sq8=true, sq8Only=true, mergeMode=INSERT | 32 | 640 (top of the grid, tuning target missed) | 0.949 | 3.96 | 12.2 (due 16.6) | 0.01 | 0.03 (due 5.73) | 0.02 | 0.04 (due 5.77) | 0.01 | 0.02 (due 5.70) | 100.2 | 284 | 2.0 | 3.6 | 1.3 | - | 1.01 | not measured | not measured | not measured | not measured | 5.98 | 0 of 21,425 | no: lowest recall 0.949 |
| Lance 15.0.0 | [`lance-sq8-m16-codes`](results/bakeoff-752-1m-q-20261223/lance-sq8-m16-codes-write.json): rescore=false | 32 | 768 (top of the grid, tuning target missed) | 0.958 | 9.15 (due 2,817) | 139.6 (due 26,942) | 0.84 (due 3,340) | 14.9 (due 27,181) | 6.94 (due 3,507) | 35.3 (due 26,928) | 3.52 (due 3,623) | 19.9 (due 28,026) | 30,002 | 268 | 5.2 | 7.4 | 7.4 | - | 3.83 | not measured | not measured | not measured | not measured | 10.28 | 0 of 1,028 | stopped: more than 30 s behind the stream after 28,817 of 600,000 operations |


### 8-bit codes, 16-bit recheck


**4 cores**

| Library | Run and settings | Links | Effort | Lowest recall@10 | Search p50 ms | Search p99 ms | Add p50 ms | Add p99 ms | Update p50 ms | Update p99 ms | Delete p50 ms | Delete p99 ms | Slowest op ms | Build s | Peak own GiB, build | Peak own GiB, stream | Own GiB, end | Mapped files GiB | Disk GiB | of it full vectors GiB | Written GiB, build | Written GiB, save and tune | Written GiB, stream | CPU s per 1,000 ops | New rows not found | Meets the limits |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| DiskANN3 0.64.0+main | [`diskann3-sq8-r32`](results/bakeoff-752-1m-c-20261222/diskann3-sq8-r32-write.json): L_build=200, R=32, alpha=1.2, bits=8, repr=scalar, rerank=f16 | 32 + slack | 128 | 0.969 | 1.25 | 1.73 | 1.85 | 2.77 | 2.81 | 4.06 | 0.97 | 1.68 | 127.7 | 373 | 3.5 | 3.3 | 3.3 | - | - | not measured | not measured | not measured | not measured | 2.00 | 0 of 21,425 | yes |
| DiskANN3 0.64.0+main | [`diskann3-sq8`](results/bakeoff-752-1m-20261222/diskann3-sq8-write.json): bits=8, repr=scalar, rerank=f16 | 64 + slack | 64 | 0.957 | 1.22 | 1.95 | 1.64 | 3.21 | 3.08 | 7.31 | 1.31 | 5.29 | 98.2 | 341 | 3.7 | 3.5 | 3.5 | - | - | not measured | not measured | not measured | not measured | 2.21 | 0 of 21,425 | yes |
| tiervec `ec5af9bb` | [`tv-sq8-lean`](results/bakeoff-752-1m-w-20261223/tv-sq8-lean-write.json): fp16=true, sq8=true, mergeMode=INSERT | 32 | 240 | 0.980 | 1.74 | 3.32 | 0.02 | 0.04 | 0.02 | 0.04 | 0.01 | 0.02 | 15.0 | 189 | 2.7 | 7.0 | 2.9 | - | 2.68 | not measured | not measured | not measured | not measured | 5.24 | 0 of 21,425 | yes |
| tiervec `95f9ee32` | [`tv-sq8-lean-disk`](results/bakeoff-752-1m-n-20261222/tv-sq8-lean-disk-write.json): fp16=true, sq8=true, fp16 in a mapped file, mergeMode=INSERT | 32 | 240 | 0.982 | 1.66 | 4.01 | 0.02 | 0.05 | 0.02 | 0.05 | 0.01 | 0.03 | 15.2 | 162 | 4.9 | 7.0 | 1.4 | 1.7 | 2.68 | not measured | not measured | not measured | not measured | 5.20 | 0 of 21,425 | yes |
| tiervec `95f9ee32` | [`tv-sq8-lean`](results/bakeoff-752-1m-n-20261222/tv-sq8-lean-write.json): fp16=true, sq8=true, mergeMode=INSERT | 32 | 240 | 0.982 | 1.61 | 3.25 | 0.02 | 0.05 | 0.02 | 0.05 | 0.01 | 0.03 | 113.2 | 152 | 4.9 | 8.8 | 3.1 | - | 2.68 | not measured | not measured | not measured | not measured | 4.90 | 0 of 21,425 | yes |
| tiervec `ee3519cb` | [`tiervec-sq8`](results/bakeoff-752-1m-t-20261222/tiervec-sq8-write.json): fp16=true, sq8=true | 32 | 160 | 0.968 | 1.73 | 4.81 | 0.02 | 0.05 (due 2.27) | 0.02 | 0.06 (due 2.29) | 0.01 | 0.04 (due 2.25) | 594.4 | 301 | 9.2 | 11.1 | 2.9 | - | 2.63 | not measured | not measured | not measured | not measured | 12.22 | 0 of 21,425 | yes |
| tiervec `ee3519cb` | [`tiervec-sq8-insert`](results/bakeoff-752-1m-t3-20261222/tiervec-sq8-insert-write.json): fp16=true, sq8=true, mergeMode=INSERT | 32 | 160 | 0.971 | 2.18 | 5.03 | 0.03 | 0.07 | 0.03 | 0.07 | 0.02 | 0.04 | 533.4 | 284 | 9.2 | 12.2 | 2.9 | - | 2.67 | not measured | not measured | not measured | not measured | 10.62 | 0 of 21,425 | yes |
| tiervec `311e2b57` | [`tiervec-sq8`](results/bakeoff-752-1m-20261222/tiervec-sq8-write.json): sq8=true, fp16=true | 32 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | stopped: it reached its 16 GB memory limit after 63 minutes (a merge fault, fixed in #772). Replaced by `bakeoff-752-1m-t-20261222/tiervec-sq8-write` |


**2 cores**

| Library | Run and settings | Links | Effort | Lowest recall@10 | Search p50 ms | Search p99 ms | Add p50 ms | Add p99 ms | Update p50 ms | Update p99 ms | Delete p50 ms | Delete p99 ms | Slowest op ms | Build s | Peak own GiB, build | Peak own GiB, stream | Own GiB, end | Mapped files GiB | Disk GiB | of it full vectors GiB | Written GiB, build | Written GiB, save and tune | Written GiB, stream | CPU s per 1,000 ops | New rows not found | Meets the limits |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| tiervec `ec5af9bb` | [`tv-sq8-lean`](results/bakeoff-752-1m-w2c-20261223/tv-sq8-lean-write.json): fp16=true, sq8=true, mergeMode=INSERT | 32 | 240 | 0.978 | 1.67 | 3.73 (due 5.21) | 0.01 | 0.03 (due 2.86) | 0.02 | 0.04 (due 2.86) | 0.01 | 0.02 (due 2.87) | 100.2 | 301 | 2.7 | 7.0 | 2.9 | - | 2.67 | not measured | not measured | not measured | not measured | 5.08 | 0 of 21,425 | yes |
| vsag 1.1.0 | [`vsag-sq8-fp16`](results/bakeoff-752-1m-v-20261223/vsag-sq8-fp16-write.json): base=sq8, rerank=fp16 | 32 | 200 | 0.975 | 0.91 (due 5,601) | 1.17 (due 18,980) | 1.39 (due 5,407) | 13.4 (due 18,923) | 13.1 (due 5,417) | 17.4 (due 18,996) | 0.46 (due 5,384) | 3.85 (due 18,988) | 30,040 | 413 | 3.2 | 3.2 | 3.2 | - | 2.33 | not measured | not measured | not measured | not measured | 5.41 | 4 of 2,140 | stopped: more than 30 s behind the stream after 60,080 of 600,000 operations. Replaced by `bakeoff-752-1m-v2-20261223/vsag-sq8-fp16-b16-write`. One delete per call made each later add slow (#795) |
| vsag 1.1.0 | [`vsag-sq8-fp16-b16`](results/bakeoff-752-1m-v2-20261223/vsag-sq8-fp16-b16-write.json): base=sq8, remove_batch=16, rerank=fp16 | 32 | 160 | 0.946 | 0.85 | 1.19 (due 22.4) | 1.40 | 15.6 (due 23.7) | 1.42 | 28.4 | 0.01 | 12.2 (due 21.5) | 168.2 | 455 | 3.2 | 3.6 | 3.6 | - | 2.66 | not measured | not measured | not measured | not measured | 1.72 | 73 of 21,425 | no: lowest recall 0.946 |


### 8-bit codes, 32-bit recheck


**4 cores**

| Library | Run and settings | Links | Effort | Lowest recall@10 | Search p50 ms | Search p99 ms | Add p50 ms | Add p99 ms | Update p50 ms | Update p99 ms | Delete p50 ms | Delete p99 ms | Slowest op ms | Build s | Peak own GiB, build | Peak own GiB, stream | Own GiB, end | Mapped files GiB | Disk GiB | of it full vectors GiB | Written GiB, build | Written GiB, save and tune | Written GiB, stream | CPU s per 1,000 ops | New rows not found | Meets the limits |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| Qdrant (`qdrant-edge`) 0.10.0 | [`qdrant-sq8-m16-recheck`](results/bakeoff-752-1m-q4c-20261223/qdrant-sq8-m16-recheck-write.json) | 32 | 192 | 0.974 | 0.93 | 2.33 | 0.06 | 0.12 | 0.07 | 0.13 | 0.02 | 0.04 | 68.4 | 103 | 1.3 | 2.5 | 1.8 | 11.3 | 4.49 | not measured | not measured | not measured | not measured | 1.03 | 0 of 21,425 | yes |
| FAISS 1.16.1 | [`faiss-sq8-m16-recheck`](results/bakeoff-752-1m-f-20261223/faiss-sq8-m16-recheck-write.json): hnswsq, M=16, ef_construction=200, rerank_k=100 | 32 | 192 | 0.963 | 0.83 | 1.15 | 0.84 | 1.61 | 0.84 | 1.62 | 0.00 | 0.01 | 31.5 | 245 | 4.2 | 9.1 | 5.0 | - | 4.43 | not measured | not measured | not measured | not measured | 1.78 | 13 of 21,425 | yes |
| Lucene 10.6.1 | [`lucene-sq8`](results/bakeoff-752-1m-20261222/lucene-sq8-write.json): encoding=UNSIGNED_BYTE, format=sq | 32 | 96 | 0.943 | 3.35 | 6.33 | 0.79 | 1.27 | 0.91 | 1.41 | 0.23 | 0.49 | 2,255 | 152 | 10.2 | 10.3 | 10.3 | 5.8 | 4.35 | not measured | not measured | not measured | not measured | 2.75 | 0 of 21,425 | no: lowest recall 0.943, slowest operation 2.3 s |


**2 cores**

| Library | Run and settings | Links | Effort | Lowest recall@10 | Search p50 ms | Search p99 ms | Add p50 ms | Add p99 ms | Update p50 ms | Update p99 ms | Delete p50 ms | Delete p99 ms | Slowest op ms | Build s | Peak own GiB, build | Peak own GiB, stream | Own GiB, end | Mapped files GiB | Disk GiB | of it full vectors GiB | Written GiB, build | Written GiB, save and tune | Written GiB, stream | CPU s per 1,000 ops | New rows not found | Meets the limits |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| Qdrant (`qdrant-edge`) 0.10.0 | [`qdrant-sq8-m16-recheck`](results/bakeoff-752-1m-q-20261223/qdrant-sq8-m16-recheck-write.json) | 32 | 192 | 0.982 | 1.12 | 6.37 (due 8.48) | 0.07 | 0.11 | 0.08 | 0.12 | 0.02 | 0.04 | 76.1 | 198 | 1.3 | 2.5 | 1.7 | 11.4 | 4.48 | not measured | not measured | not measured | not measured | 1.03 | 0 of 21,425 | yes |
| Lance 15.0.0 | [`lance-sq8-m16-recheck`](results/bakeoff-752-1m-q-20261223/lance-sq8-m16-recheck-write.json) | 32 | 128 | 0.961 | 8.23 (due 4,260) | 140.0 (due 28,626) | 0.80 (due 4,454) | 16.8 (due 28,610) | 6.66 (due 5,059) | 35.8 (due 28,598) | 3.46 (due 5,160) | 20.7 (due 28,596) | 30,024 | 272 | 5.1 | 7.7 | 7.6 | - | 3.83 | not measured | not measured | not measured | not measured | 9.97 | 0 of 1,095 | stopped: more than 30 s behind the stream after 30,695 of 600,000 operations |


### 32-bit floats only


**4 cores**

| Library | Run and settings | Links | Effort | Lowest recall@10 | Search p50 ms | Search p99 ms | Add p50 ms | Add p99 ms | Update p50 ms | Update p99 ms | Delete p50 ms | Delete p99 ms | Slowest op ms | Build s | Peak own GiB, build | Peak own GiB, stream | Own GiB, end | Mapped files GiB | Disk GiB | of it full vectors GiB | Written GiB, build | Written GiB, save and tune | Written GiB, stream | CPU s per 1,000 ops | New rows not found | Meets the limits |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| hnswlib 0.8.0+ | [`hnswlib-f32`](results/bakeoff-752-1m-20261222/hnswlib-f32-write.json) | 32 | 160 | 0.950 | 0.85 | 1.16 (due 2.72) | 1.21 | 7.28 (due 10.5) | 1.71 | 5.38 | 0.01 | 0.01 (due 1.62) | 81.6 | 319 | 3.3 | 3.8 | 3.8 | - | 3.48 | not measured | not measured | not measured | not measured | 1.34 | 61 of 21,425 | yes |
| DiskANN3 0.64.0+main | [`diskann3-f32`](results/bakeoff-752-1m-20261222/diskann3-f32-write.json): L_build=100, R=64, alpha=1.2, repr=full | 64 + slack | 64 | 0.956 | 1.06 | 1.46 | 1.38 | 2.23 | 2.19 | 4.47 | 0.73 | 2.90 | 11.2 | 353 | 4.5 | 4.3 | 4.3 | - | - | not measured | not measured | not measured | not measured | 1.63 | 0 of 21,425 | yes |
| FAISS 1.16.1 | [`faiss-hnswflat`](results/bakeoff-752-1m-20261222/faiss-hnswflat-write.json): hnswflat, M=32, ef_construction=200 | 64 | 128 | 0.973 | 0.86 | 1.27 | 1.17 | 2.11 | 1.18 | 2.10 | 0.00 | 0.01 | 31.4 | 422 | 5.5 | 8.3 | 4.2 | - | 3.97 | not measured | not measured | not measured | not measured | 2.72 | 4 of 21,425 | yes |
| SVS 0.5.1 | [`svs-f32`](results/bakeoff-752-1m-b4c-20261223/svs-f32-write.json): L_build=200, R=64, repr=full | 64 | 60 | 0.955 | 0.85 | 1.18 | 2.82 | 4.51 | 2.83 | 4.53 | 0.00 | 0.01 | 230.9 | 1,604 | 10.3 | 9.0 | 8.9 | - | 3.61 | not measured | not measured | not measured | not measured | 4.49 | 1 of 21,425 | yes |
| usearch 2.26.6 | [`usearch-f32`](results/bakeoff-752-1m-20261222/usearch-f32-write.json) | 32 | 192 | 0.947 | 1.94 | 2.66 | 1.31 | 2.62 | 1.31 | 2.60 | 0.00 | 0.01 | 5.17 | 1,199 | 3.3 | 3.8 | 3.8 | - | 3.48 | not measured | not measured | not measured | not measured | 1.28 | 40 of 21,425 | no: lowest recall 0.947 |
| Lucene 10.6.1 | [`lucene-f32`](results/bakeoff-752-1m-20261222/lucene-f32-write.json): M=16, beam_width=100, format=hnsw | 32 | 96 | 0.953 | 1.74 | 4.58 | 0.81 | 1.32 | 0.92 | 1.48 | 0.23 | 0.51 | 1,865 | 172 | 10.2 | 10.3 | 10.3 | 5.8 | 3.83 | not measured | not measured | not measured | not measured | 2.42 | 0 of 21,425 | no: slowest operation 1.9 s |


**2 cores**

| Library | Run and settings | Links | Effort | Lowest recall@10 | Search p50 ms | Search p99 ms | Add p50 ms | Add p99 ms | Update p50 ms | Update p99 ms | Delete p50 ms | Delete p99 ms | Slowest op ms | Build s | Peak own GiB, build | Peak own GiB, stream | Own GiB, end | Mapped files GiB | Disk GiB | of it full vectors GiB | Written GiB, build | Written GiB, save and tune | Written GiB, stream | CPU s per 1,000 ops | New rows not found | Meets the limits |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| DiskANN3 0.64.0+main | [`diskann3-f32-r32`](results/bakeoff-752-1m-c-20261222/diskann3-f32-r32-write.json): L_build=200, R=32, alpha=1.2, repr=full | 32 + slack | 96 | 0.953 | 1.01 | 1.38 | 1.91 | 2.71 | 2.53 | 3.53 | 0.65 | 1.08 | 39.7 | 824 | 4.3 | 4.1 | 4.1 | - | - | not measured | not measured | not measured | not measured | 1.86 | 1 of 21,425 | yes |
| FAISS 1.16.1 | [`faiss-ivfflat`](results/bakeoff-752-1m-20261222/faiss-ivfflat-write.json): ivfflat | - | 192 | 0.981 | 12.3 | 22.3 (due 42.9) | 0.59 | 0.88 (due 25.8) | 0.60 | 0.89 (due 25.9) | 0.01 | 0.03 (due 25.1) | 204.0 | 110 | 4.1 | 4.9 | 4.9 | - | 3.37 | not measured | not measured | not measured | not measured | 2.50 | 0 of 21,425 | yes |
| FAISS 1.16.1 | [`faiss-hnswflat-m16`](results/bakeoff-752-1m-c-20261222/faiss-hnswflat-m16-write.json): hnswflat, M=16, ef_construction=200 | 32 | 192 | 0.960 | 0.90 | 1.25 | 0.94 | 1.73 | 0.94 | 1.73 | 0.00 | 0.01 | 33.1 | 499 | 5.4 | 8.0 | 4.1 | - | 3.85 | not measured | not measured | not measured | not measured | 2.14 | 18 of 21,425 | yes |
| JVector 4.1.0-rc.2 | [`jvector-f32`](results/bakeoff-752-1m-b-20261222/jvector-f32-write.json): repr=full | 32 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | stopped: ended by hand in the final cleanup, before a result was written. The cleanup needs the same memory as in the two JVector runs that ran out of it |


### 16-bit floats only


**4 cores**

| Library | Run and settings | Links | Effort | Lowest recall@10 | Search p50 ms | Search p99 ms | Add p50 ms | Add p99 ms | Update p50 ms | Update p99 ms | Delete p50 ms | Delete p99 ms | Slowest op ms | Build s | Peak own GiB, build | Peak own GiB, stream | Own GiB, end | Mapped files GiB | Disk GiB | of it full vectors GiB | Written GiB, build | Written GiB, save and tune | Written GiB, stream | CPU s per 1,000 ops | New rows not found | Meets the limits |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| NGT 2.9.3 | [`ngt-f16`](results/bakeoff-752-1m-v4c-20261223/ngt-f16-write.json): object=f16 | about 32 | 1.15 | 0.984 | 1.11 | 10.6 | 0.71 | 5.43 (due 7.15) | 1.11 | 6.42 (due 8.27) | 0.25 | 3.45 (due 5.27) | 7,373 | 441 | 2.1 | 2.5 | 2.5 | - | 2.01 | not measured | not measured | not measured | not measured | 1.32 | 4 of 21,425 | no: slowest operation 7.4 s |
| SVS 0.5.1 | [`svs-f16`](results/bakeoff-752-1m-b4c-20261223/svs-f16-write.json): L_build=200, R=64, repr=f16 | 64 | 60 | 0.949 | 0.59 | 0.88 | 1.98 | 3.34 | 1.98 | 3.35 | 0.00 | 0.01 | 226.3 | 1,053 | 8.9 | 7.3 | 7.2 | - | 1.95 | not measured | not measured | not measured | not measured | 3.34 | 0 of 21,425 | no: lowest recall 0.949 |


**2 cores**

| Library | Run and settings | Links | Effort | Lowest recall@10 | Search p50 ms | Search p99 ms | Add p50 ms | Add p99 ms | Update p50 ms | Update p99 ms | Delete p50 ms | Delete p99 ms | Slowest op ms | Build s | Peak own GiB, build | Peak own GiB, stream | Own GiB, end | Mapped files GiB | Disk GiB | of it full vectors GiB | Written GiB, build | Written GiB, save and tune | Written GiB, stream | CPU s per 1,000 ops | New rows not found | Meets the limits |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| NGT 2.9.3 | [`ngt-f16`](results/bakeoff-752-1m-v-20261223/ngt-f16-write.json): object=f16 | about 32 | 1.15 | 0.984 | 1.10 | 10.4 | 0.71 | 5.32 (due 7.00) | 1.10 | 6.24 (due 8.06) | 0.25 | 3.40 (due 5.23) | 8,717 | 642 | 2.1 | 2.5 | 2.5 | - | 2.01 | not measured | not measured | not measured | not measured | 1.30 | 2 of 21,425 | no: slowest operation 8.7 s |
| SVS 0.5.1 | [`svs-f16`](results/bakeoff-752-1m-b-20261222/svs-f16-write.json): repr=f16, R=64, L_build=200 | 64 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | stopped: the load was not done after 90 minutes on 2 cores, and no result was written. The 3 build threads of SVS wait by spinning, and 84% of the CPU samples were in that wait. A repeat on 4 cores is queued |


### 4-bit codes, 16-bit recheck


**4 cores**

| Library | Run and settings | Links | Effort | Lowest recall@10 | Search p50 ms | Search p99 ms | Add p50 ms | Add p99 ms | Update p50 ms | Update p99 ms | Delete p50 ms | Delete p99 ms | Slowest op ms | Build s | Peak own GiB, build | Peak own GiB, stream | Own GiB, end | Mapped files GiB | Disk GiB | of it full vectors GiB | Written GiB, build | Written GiB, save and tune | Written GiB, stream | CPU s per 1,000 ops | New rows not found | Meets the limits |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| tiervec `95f9ee32` | [`tv-rabitq4-lean-disk`](results/bakeoff-752-1m-n-20261222/tv-rabitq4-lean-disk-write.json): codes=rabitq4, fp16=true, fp16 in a mapped file, mergeMode=INSERT | 32 | 160 | 0.969 | 1.29 | 7.73 | 0.02 | 0.04 | 0.03 | 0.04 | 0.02 | 0.03 | 18.8 | 287 | 4.2 | 5.8 | 0.8 | 1.8 | 2.27 | not measured | not measured | not measured | not measured | 6.84 | 0 of 21,425 | yes |
| tiervec `95f9ee32` | [`tv-rabitq4-lean`](results/bakeoff-752-1m-n-20261222/tv-rabitq4-lean-write.json): codes=rabitq4, fp16=true, mergeMode=INSERT | 32 | 160 | 0.964 | 1.35 | 8.15 | 0.02 | 0.04 | 0.02 | 0.04 | 0.01 | 0.02 | 23.3 | 302 | 4.2 | 7.6 | 2.5 | - | 2.27 | not measured | not measured | not measured | not measured | 6.94 | 0 of 21,425 | yes |
| tiervec `3f226d03` | [`tiervec-rabitq4-mapped`](results/bakeoff-752-1m-m-20261222/tiervec-rabitq4-mapped-write.json): codes=rabitq4, fp16=true, fp16 in a mapped file | 32 | 160 | 0.969 | 2.17 | 9.38 | 0.03 | 0.06 (due 1.76) | 0.03 | 0.07 (due 1.63) | 0.02 | 0.04 (due 1.56) | 557.0 | 505 | 8.4 | 8.7 | 0.7 | 1.8 | 2.21 | not measured | not measured | not measured | not measured | 11.16 | 0 of 21,425 | yes |
| tiervec `ee3519cb` | [`tiervec-rabitq4-insert`](results/bakeoff-752-1m-t3-20261222/tiervec-rabitq4-insert-write.json): codes=rabitq4, fp16=true, mergeMode=INSERT | 32 | 160 | 0.969 | 2.01 | 13.3 | 0.03 | 0.06 (due 3.69) | 0.03 | 0.06 (due 3.56) | 0.02 | 0.04 (due 3.66) | 555.4 | 621 | 8.5 | 10.5 | 2.5 | - | 2.26 | not measured | not measured | not measured | not measured | 9.80 | 0 of 21,425 | yes |
| tiervec `ee3519cb` | [`tiervec-rabitq4`](results/bakeoff-752-1m-t-20261222/tiervec-rabitq4-write.json): codes=rabitq4, fp16=true | 32 | 160 | 0.967 | 1.94 | 8.43 | 0.03 | 0.05 (due 1.11) | 0.03 | 0.05 | 0.02 | 0.03 | 573.0 | 419 | 8.5 | 11.0 | 2.4 | - | 2.22 | not measured | not measured | not measured | not measured | 10.90 | 0 of 21,425 | yes |


**2 cores**

| Library | Run and settings | Links | Effort | Lowest recall@10 | Search p50 ms | Search p99 ms | Add p50 ms | Add p99 ms | Update p50 ms | Update p99 ms | Delete p50 ms | Delete p99 ms | Slowest op ms | Build s | Peak own GiB, build | Peak own GiB, stream | Own GiB, end | Mapped files GiB | Disk GiB | of it full vectors GiB | Written GiB, build | Written GiB, save and tune | Written GiB, stream | CPU s per 1,000 ops | New rows not found | Meets the limits |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| ScaNN 1.4.2+ | [`scann-bf16`](results/bakeoff-752-1m-r2-20261223/scann-bf16-write.json): reorder=bfloat16 | - | 768 | 0.962 | 5.97 | 8.21 (due 24.1) | 0.81 | 0.99 (due 20.0) | 0.82 | 1.02 (due 24.3) | 0.07 | 0.10 (due 22.4) | 105.9 | 483 | 6.1 | 2.3 | 2.3 | - | 2.12 | not measured | not measured | not measured | not measured | 1.73 | 5 of 21,425 | yes |
| DiskANN3 0.64.0+main | [`diskann3-sph4-r32`](results/bakeoff-752-1m-d-20261222/diskann3-sph4-r32-write.json): L_build=200, R=32, alpha=1.2, bits=4, repr=spherical, rerank=f16 | 32 + slack | 96 | 0.963 | 0.75 (due 13,374) | 0.98 (due 29,759) | 8.02 (due 13,881) | 10.4 (due 29,716) | 8.46 (due 13,891) | 10.9 (due 29,714) | 0.46 (due 14,089) | 0.74 (due 29,768) | 30,001 | 3,718 | 3.0 | 2.8 | 2.8 | - | - | not measured | not measured | not measured | not measured | 6.03 | 0 of 1,144 | stopped: more than 30 s behind the stream after 32,258 of 600,000 operations |
| vsag 1.1.0 | [`vsag-sq4-fp16-b16`](results/bakeoff-752-1m-v2-20261223/vsag-sq4-fp16-b16-write.json): base=sq4, remove_batch=16, rerank=fp16 | 32 | 200 | 0.949 | 0.84 | 1.29 (due 22.1) | 1.24 | 15.0 (due 23.1) | 1.26 | 28.0 | 0.01 | 12.1 (due 21.0) | 145.1 | 420 | 2.8 | 3.3 | 3.3 | - | 2.24 | not measured | not measured | not measured | not measured | 1.64 | 57 of 21,425 | no: lowest recall 0.949 |


### 4-bit codes, 8-bit recheck


**2 cores**

| Library | Run and settings | Links | Effort | Lowest recall@10 | Search p50 ms | Search p99 ms | Add p50 ms | Add p99 ms | Update p50 ms | Update p99 ms | Delete p50 ms | Delete p99 ms | Slowest op ms | Build s | Peak own GiB, build | Peak own GiB, stream | Own GiB, end | Mapped files GiB | Disk GiB | of it full vectors GiB | Written GiB, build | Written GiB, save and tune | Written GiB, stream | CPU s per 1,000 ops | New rows not found | Meets the limits |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| ScaNN 1.4.2+ | [`scann-int8`](results/bakeoff-752-1m-r2-20261223/scann-int8-write.json): reorder=int8 | - | 5000 (top of the grid, tuning target missed) | 0.949 | 23.7 (due 30.7) | 33.6 (due 154.0) | 0.71 (due 7.53) | 0.99 (due 127.5) | 0.72 (due 7.48) | 1.03 (due 128.7) | 0.03 (due 6.95) | 0.09 (due 127.3) | 361.4 | 445 | 6.1 | 1.5 | 1.5 | - | 1.29 | not measured | not measured | not measured | not measured | 4.35 | 0 of 21,425 | no: lowest recall 0.949, search p99 154 ms |


### 4-bit codes, 32-bit recheck


**2 cores**

| Library | Run and settings | Links | Effort | Lowest recall@10 | Search p50 ms | Search p99 ms | Add p50 ms | Add p99 ms | Update p50 ms | Update p99 ms | Delete p50 ms | Delete p99 ms | Slowest op ms | Build s | Peak own GiB, build | Peak own GiB, stream | Own GiB, end | Mapped files GiB | Disk GiB | of it full vectors GiB | Written GiB, build | Written GiB, save and tune | Written GiB, stream | CPU s per 1,000 ops | New rows not found | Meets the limits |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| ScaNN 1.4.2+ | [`scann-f32`](results/bakeoff-752-1m-r2-20261223/scann-f32-write.json) | - | 384 | 0.978 | 3.92 | 5.03 (due 17.7) | 0.71 | 1.14 (due 16.1) | 0.71 | 1.35 (due 20.8) | 0.05 | 0.08 (due 18.9) | 119.9 | 485 | 6.2 | 4.0 | 4.0 | - | 3.77 | not measured | not measured | not measured | not measured | 1.31 | 35 of 21,425 | yes |


### 4-bit PQ codes, 32-bit recheck


**2 cores**

| Library | Run and settings | Links | Effort | Lowest recall@10 | Search p50 ms | Search p99 ms | Add p50 ms | Add p99 ms | Update p50 ms | Update p99 ms | Delete p50 ms | Delete p99 ms | Slowest op ms | Build s | Peak own GiB, build | Peak own GiB, stream | Own GiB, end | Mapped files GiB | Disk GiB | of it full vectors GiB | Written GiB, build | Written GiB, save and tune | Written GiB, stream | CPU s per 1,000 ops | New rows not found | Meets the limits |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| FAISS 1.16.1 | [`faiss-ivfpqfs`](results/bakeoff-752-1m-20261222/faiss-ivfpqfs-write.json): ivfpqfs, rerank_k=400 | - | 192 | 0.814 | 1.77 | 2.32 | 0.61 | 0.80 | 2.73 | 3.42 | 2.13 | 2.65 | 138.7 | 117 | 3.5 | 3.7 | 3.7 | - | 3.46 | not measured | not measured | not measured | not measured | 1.84 | 7,968 of 21,425 | no: lowest recall 0.814 |


### 1-bit codes, 32-bit recheck


**4 cores**

| Library | Run and settings | Links | Effort | Lowest recall@10 | Search p50 ms | Search p99 ms | Add p50 ms | Add p99 ms | Update p50 ms | Update p99 ms | Delete p50 ms | Delete p99 ms | Slowest op ms | Build s | Peak own GiB, build | Peak own GiB, stream | Own GiB, end | Mapped files GiB | Disk GiB | of it full vectors GiB | Written GiB, build | Written GiB, save and tune | Written GiB, stream | CPU s per 1,000 ops | New rows not found | Meets the limits |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| FAISS 1.16.1 | [`faiss-ivfrabitqfs`](results/bakeoff-752-1m-20261222/faiss-ivfrabitqfs-write.json): ivfrabitqfs, rerank_k=400 | - | 192 | 0.899 | 2.82 | 3.39 | 0.70 | 0.83 | 3.03 | 3.49 | 2.33 | 2.70 | 43.9 | 83 | 3.5 | 3.8 | 3.8 | - | 3.47 | not measured | not measured | not measured | not measured | 2.08 | 2,754 of 21,425 | no: lowest recall 0.899 |


**2 cores**

| Library | Run and settings | Links | Effort | Lowest recall@10 | Search p50 ms | Search p99 ms | Add p50 ms | Add p99 ms | Update p50 ms | Update p99 ms | Delete p50 ms | Delete p99 ms | Slowest op ms | Build s | Peak own GiB, build | Peak own GiB, stream | Own GiB, end | Mapped files GiB | Disk GiB | of it full vectors GiB | Written GiB, build | Written GiB, save and tune | Written GiB, stream | CPU s per 1,000 ops | New rows not found | Meets the limits |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| Lucene 10.6.1 | [`lucene-bin1`](results/bakeoff-752-1m-20261222/lucene-bin1-write.json): encoding=SINGLE_BIT_QUERY_NIBBLE, format=sq | 32 | 192 | 0.927 | 2.29 | 5.44 | 0.88 | 1.48 | 0.99 | 2.02 | 0.22 | 0.47 | 184.7 | 267 | 10.2 | 10.3 | 10.3 | 4.1 | 4.07 | not measured | not measured | not measured | not measured | 2.49 | 0 of 21,425 | no: lowest recall 0.927 |


### PQ codes, 32-bit recheck


**2 cores**

| Library | Run and settings | Links | Effort | Lowest recall@10 | Search p50 ms | Search p99 ms | Add p50 ms | Add p99 ms | Update p50 ms | Update p99 ms | Delete p50 ms | Delete p99 ms | Slowest op ms | Build s | Peak own GiB, build | Peak own GiB, stream | Own GiB, end | Mapped files GiB | Disk GiB | of it full vectors GiB | Written GiB, build | Written GiB, save and tune | Written GiB, stream | CPU s per 1,000 ops | New rows not found | Meets the limits |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| JVector 4.1.0-rc.2 | [`jvector-pq96-c5`](results/bakeoff-752-1m-b5-20261223/jvector-pq96-c5-write.json): cleanup_deleted_pct=5, pq_m=96, repr=pq | 32 | 192 | 0.971 | 1.25 | 1.81 | 0.94 | 1.81 | 0.94 | 1.83 | 0.01 | 0.03 | 94,287 | 468 | 9.7 | 10.4 | 10.4 | - | 3.23 | not measured | not measured | not measured | not measured | 2.45 | 0 of 4,338 | stopped: more than 30 s behind the stream after 121,851 of 600,000 operations |
| JVector 4.1.0-rc.2 | [`jvector-pq96`](results/bakeoff-752-1m-b-20261222/jvector-pq96-write.json): repr=pq, pq_m=96 | 32 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | stopped: JVector ran out of its 10 GB Java heap in the final cleanup and then hung. A repeat with earlier cleanups is queued |


### 2-bit ASH codes, 32-bit recheck


**2 cores**

| Library | Run and settings | Links | Effort | Lowest recall@10 | Search p50 ms | Search p99 ms | Add p50 ms | Add p99 ms | Update p50 ms | Update p99 ms | Delete p50 ms | Delete p99 ms | Slowest op ms | Build s | Peak own GiB, build | Peak own GiB, stream | Own GiB, end | Mapped files GiB | Disk GiB | of it full vectors GiB | Written GiB, build | Written GiB, save and tune | Written GiB, stream | CPU s per 1,000 ops | New rows not found | Meets the limits |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| JVector 4.1.0-rc.2 | [`jvector-ash2`](results/bakeoff-752-1m-b-20261222/jvector-ash2-write.json): repr=ash, ash_dims=384, ash_bits=2 | 32 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | stopped: JVector ran out of its 10 GB Java heap in the final cleanup |


## Tuning at 100,000 vectors

These are the tuning runs of the [fair round](README.md#the-fair-round-the-rules-written-before-its-runs): one run of each setting, 42 runs with the repeats, each of 60,000 operations, with up to two runs beside each other on a shared machine, and seed 2. **They are only for choosing the settings of each library. They do not compare the libraries.** A run that was repeated on newer code is marked as replaced.

Picked by the rule of [`pick.py`](results/pick.py):

- tiervec: `tiervec-s4` (eligible).
- FAISS: `faiss-s1` (eligible).
- DiskANN3: `diskann3-s5` (eligible).
- RaBitQ-Library: `rabitq-s6` (eligible).
- vsag: `vsag-s6` (no setting is eligible: it missed the tuning target of recall 0.97).
- Qdrant (`qdrant-edge`): `qdrant-s4` (no setting is eligible: it missed the tuning target of recall 0.97 and its lowest recall 0.879 is under the limit of 0.95).

The lowest recall is over 100 queries at each checkpoint.


### 8-bit codes only

Qdrant and Lance also keep the 32-bit rows on disk here. No search reads them.


**4 cores**

| Library | Run and settings | Links | Effort | Lowest recall@10 | Search p50 ms | Search p99 ms | Add p50 ms | Add p99 ms | Update p50 ms | Update p99 ms | Delete p50 ms | Delete p99 ms | Slowest op ms | Build s | Peak own GiB, build | Peak own GiB, stream | Own GiB, end | Mapped files GiB | Disk GiB | of it full vectors GiB | Written GiB, build | Written GiB, save and tune | Written GiB, stream | CPU s per 1,000 ops | New rows not found | Meets the limits |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| tiervec `eed77cb7` | [`tiervec-s4`](results/fair-752-tune-100k-20261224c/tiervec-s4-write.json): sq8=true, sq8Only=true, mergeMode=INSERT | 32 | 120 | 0.967 | 1.03 | 1.76 | 0.03 | 0.05 | 0.03 | 0.06 | 0.01 | 0.03 | 5.04 | 13 | 0.2 | 0.2 | 0.2 | - | 0.11 | 0.00 | 0.00 | 0.08 | 0.00 | 0.83 | 0 of 2,124 | yes |
| tiervec `5e21e834` | [`tiervec-s4`](results/fair-752-tune-100k-20261224b/tiervec-s4-write.json): sq8=true, sq8Only=true, mergeMode=INSERT | 32 | 120 | 0.968 | 0.61 | 0.89 | 0.03 | 0.07 | 0.04 | 0.07 | 0.01 | 0.03 | 1.97 | 12 | 0.2 | 0.2 | 0.2 | - | 0.11 | 0.00 | 0.00 | 0.08 | 0.00 | 0.72 | 0 of 2,124 | yes. Replaced by `fair-752-tune-100k-20261224c/tiervec-s4-write` |
| tiervec `eed77cb7` | [`tiervec-s5`](results/fair-752-tune-100k-20261224c/tiervec-s5-write.json): sq8=true, sq8Only=true, maxSegments=1, mergeMode=INSERT, tailLimit=5000 | 32 | 120 | 0.967 | 1.01 | 1.73 | 0.02 | 0.05 | 0.03 | 0.06 | 0.01 | 0.02 | 12.0 | 11 | 0.2 | 0.3 | 0.2 | - | 0.11 | 0.01 | 0.00 | 0.08 | 0.00 | 0.85 | 0 of 2,124 | yes |
| tiervec `5e21e834` | [`tiervec-s5`](results/fair-752-tune-100k-20261224b/tiervec-s5-write.json): sq8=true, sq8Only=true, maxSegments=1, mergeMode=INSERT, tailLimit=5000 | 32 | 120 | 0.967 | 0.62 | 1.65 | 0.03 | 0.06 | 0.04 | 0.06 | 0.01 | 0.02 | 9.51 | 11 | 0.2 | 0.3 | 0.2 | - | 0.11 | 0.01 | 0.00 | 0.08 | 0.00 | 0.81 | 0 of 2,124 | yes. Replaced by `fair-752-tune-100k-20261224c/tiervec-s5-write` |
| tiervec `eed77cb7` | [`tiervec-s2`](results/fair-752-tune-100k-20261224c/tiervec-s2-write.json): efConstruction=100, sq8=true, sq8Only=true | 32 | 120 | 0.955 | 1.02 | 1.59 | 0.02 | 0.06 | 0.03 | 0.07 | 0.01 | 0.03 | 6.22 | 5 | 0.2 | 0.3 | 0.1 | - | 0.10 | 0.00 | 0.00 | 0.08 | 0.00 | 1.26 | 0 of 2,124 | yes |
| tiervec `5e21e834` | [`tiervec-s2`](results/fair-752-tune-100k-20261224b/tiervec-s2-write.json): efConstruction=100, sq8=true, sq8Only=true | 32 | 120 | 0.954 | 0.57 | 0.88 | 0.03 | 0.06 | 0.04 | 0.07 | 0.01 | 0.03 | 2.12 | 6 | 0.2 | 0.3 | 0.2 | - | 0.10 | 0.00 | 0.00 | 0.08 | 0.00 | 1.28 | 0 of 2,124 | yes. Replaced by `fair-752-tune-100k-20261224c/tiervec-s2-write` |
| tiervec `eed77cb7` | [`tiervec-s1`](results/fair-752-tune-100k-20261224c/tiervec-s1-write.json): sq8=true, sq8Only=true | 32 | 120 | 0.962 | 0.98 | 1.62 | 0.02 | 0.06 | 0.03 | 0.06 | 0.01 | 0.03 | 6.37 | 11 | 0.2 | 0.3 | 0.2 | - | 0.10 | 0.00 | 0.00 | 0.08 | 0.00 | 2.11 | 0 of 2,124 | yes |
| tiervec `eed77cb7` | [`tiervec-s3`](results/fair-752-tune-100k-20261224c/tiervec-s3-write.json): efConstruction=400, sq8=true, sq8Only=true | 32 | 120 | 0.965 | 1.09 | 1.70 | 0.03 | 0.06 | 0.03 | 0.06 | 0.01 | 0.03 | 5.01 | 21 | 0.2 | 0.3 | 0.2 | - | 0.10 | 0.00 | 0.00 | 0.08 | 0.00 | 4.63 | 0 of 2,124 | yes |
| tiervec `5e21e834` | [`tiervec-s3`](results/fair-752-tune-100k-20261224b/tiervec-s3-write.json): efConstruction=400, sq8=true, sq8Only=true | 32 | 120 | 0.966 | 0.76 | 1.58 | 0.03 | 0.08 | 0.04 | 0.08 | 0.01 | 0.03 | 4.91 | 24 | 0.2 | 0.3 | 0.2 | - | 0.10 | 0.00 | 0.00 | 0.08 | 0.00 | 4.06 | 0 of 2,124 | yes. Replaced by `fair-752-tune-100k-20261224c/tiervec-s3-write` |
| tiervec `5e21e834` | [`tiervec-s1`](results/fair-752-tune-100k-20261224b/tiervec-s1-write.json): sq8=true, sq8Only=true | 32 | 120 | 0.963 | 0.58 | 0.99 | 0.03 | 0.06 | 0.04 | 0.07 | 0.01 | 0.03 | 4.41 | 12 | 0.2 | 0.3 | 0.2 | - | 0.10 | 0.00 | 0.00 | 0.08 | 0.00 | 2.35 | 0 of 2,124 | yes. Replaced by `fair-752-tune-100k-20261224c/tiervec-s1-write` |
| tiervec `eed77cb7` | [`tiervec-s6`](results/fair-752-tune-100k-20261224c/tiervec-s6-write.json): sq8=true, sq8Only=true, tailLimit=5000 | 32 | 120 | 0.964 | 1.25 | 2.16 | 0.03 | 0.05 | 0.03 | 0.06 | 0.01 | 0.03 | 13.5 | 12 | 0.2 | 0.3 | 0.2 | - | 0.10 | 0.01 | 0.00 | 0.08 | 0.00 | 2.18 | 0 of 2,124 | yes |
| tiervec `5e21e834` | [`tiervec-s6`](results/fair-752-tune-100k-20261224b/tiervec-s6-write.json): sq8=true, sq8Only=true, tailLimit=5000 | 32 | 120 | 0.964 | 0.93 | 1.98 | 0.03 | 0.07 | 0.04 | 0.07 | 0.01 | 0.03 | 10.2 | 11 | 0.2 | 0.3 | 0.2 | - | 0.10 | 0.01 | 0.00 | 0.08 | 0.00 | 2.21 | 0 of 2,124 | yes. Replaced by `fair-752-tune-100k-20261224c/tiervec-s6-write` |
| FAISS 1.16.1 | [`faiss-s1`](results/fair-752-tune-100k-20261224b/faiss-s1-write.json): hnswsq, M=16, ef_construction=40, rerank_k=0 | 32 | 320 | 0.963 | 0.78 | 1.06 | 0.18 | 0.33 | 0.18 | 0.34 | 0.00 | 0.01 | 38.9 | 4 | 0.4 | 0.3 | 0.2 | - | 0.10 | 0.00 | 0.00 | 0.09 | 0.00 | 0.61 | 1 of 2,124 | yes |
| FAISS 1.16.1 | [`faiss-s2`](results/fair-752-tune-100k-20261224b/faiss-s2-write.json): hnswsq, M=16, ef_construction=100, rerank_k=0 | 32 | 160 | 0.960 | 0.51 | 0.74 | 0.34 | 0.63 | 0.34 | 0.63 | 0.00 | 0.01 | 37.1 | 8 | 0.4 | 0.3 | 0.2 | - | 0.11 | 0.00 | 0.00 | 0.09 | 0.00 | 0.96 | 0 of 2,124 | yes |
| FAISS 1.16.1 | [`faiss-s6`](results/fair-752-tune-100k-20261224b/faiss-s6-write.json): hnswsq, M=16, ef_construction=200, rebuild_dead_frac=0.2, rerank_k=0 | 32 | 120 | 0.967 | 0.53 | 0.94 | 0.81 | 1.72 | 0.81 | 1.76 | 0.00 | 0.01 | 34.7 | 16 | 0.4 | 0.2 | 0.2 | - | 0.12 | 0.00 | 0.00 | 0.09 | 0.00 | 0.81 | 3 of 2,124 | yes |
| FAISS 1.16.1 | [`faiss-s3`](results/fair-752-tune-100k-20261224b/faiss-s3-write.json): hnswsq, M=16, ef_construction=200, rerank_k=0 | 32 | 120 | 0.963 | 0.45 | 0.85 | 0.65 | 1.51 | 0.66 | 1.52 | 0.00 | 0.01 | 34.7 | 16 | 0.4 | 0.3 | 0.2 | - | 0.11 | 0.00 | 0.00 | 0.09 | 0.00 | 1.33 | 4 of 2,124 | yes |
| FAISS 1.16.1 | [`faiss-s5`](results/fair-752-tune-100k-20261224b/faiss-s5-write.json): hnswsq, M=16, ef_construction=200, rebuild_dead_frac=0.05, rerank_k=0 | 32 | 120 | 0.968 | 0.48 | 0.89 | 0.72 | 1.61 | 0.72 | 1.59 | 0.00 | 0.01 | 36.0 | 15 | 0.4 | 0.3 | 0.2 | - | 0.11 | 0.00 | 0.00 | 0.09 | 0.00 | 2.57 | 2 of 2,124 | yes |
| FAISS 1.16.1 | [`faiss-s4`](results/fair-752-tune-100k-20261224b/faiss-s4-write.json): hnswsq, M=16, ef_construction=400, rerank_k=0 | 32 | 120 | 0.971 | 0.45 | 0.64 | 1.17 | 2.10 | 1.17 | 2.14 | 0.00 | 0.01 | 38.6 | 31 | 0.4 | 0.3 | 0.2 | - | 0.11 | 0.00 | 0.00 | 0.09 | 0.00 | 2.48 | 2 of 2,124 | yes |
| DiskANN3 0.64.0+main | [`diskann3-s5`](results/fair-752-tune-100k-20261224b/diskann3-s5-write.json): L_build=100, R=28, alpha=1.2, bits=8, max_degree=32, repr=scalar, rerank=none, scalar_std=3.0 | 32 | 96 | 0.963 | 0.67 | 0.88 | 0.78 | 1.17 | 1.37 | 2.16 | 0.64 | 1.26 | 3.46 | 16 | 0.4 | 0.2 | 0.2 | - | - | not measured | 0.00 | 0.00 | 0.00 | 1.03 | 0 of 2,124 | yes |
| DiskANN3 0.64.0+main | [`diskann3-s6`](results/fair-752-tune-100k-20261224b/diskann3-s6-write.json): L_build=100, R=28, alpha=1.4, bits=8, max_degree=32, repr=scalar, rerank=none, scalar_std=2.0 | 32 | 192 | 0.959 | 1.10 | 1.44 | 0.81 | 1.17 | 1.51 | 2.17 | 0.72 | 1.30 | 5.40 | 22 | 0.4 | 0.2 | 0.2 | - | - | not measured | 0.00 | 0.00 | 0.00 | 1.17 | 0 of 2,124 | yes |
| DiskANN3 0.64.0+main | [`diskann3-s2`](results/fair-752-tune-100k-20261224b/diskann3-s2-write.json): L_build=200, R=28, alpha=1.2, bits=8, max_degree=32, repr=scalar, rerank=none, scalar_std=2.0 | 32 | 192 | 0.963 | 1.18 | 1.57 | 1.37 | 1.93 | 2.09 | 2.87 | 0.76 | 1.27 | 4.07 | 31 | 0.4 | 0.2 | 0.2 | - | - | not measured | 0.00 | 0.00 | 0.00 | 1.60 | 0 of 2,124 | yes |
| DiskANN3 0.64.0+main | [`diskann3-s1`](results/fair-752-tune-100k-20261224b/diskann3-s1-write.json): L_build=100, R=28, alpha=1.2, bits=8, max_degree=32, repr=scalar, rerank=none, scalar_std=2.0 | 32 | 240 | 0.961 | 1.41 | 1.79 | 0.79 | 1.14 | 1.39 | 2.06 | 0.64 | 1.24 | 38.4 | 17 | 0.4 | 0.2 | 0.2 | - | - | not measured | 0.00 | 0.00 | 0.00 | 1.17 | 0 of 2,124 | yes |
| DiskANN3 0.64.0+main | [`diskann3-s3`](results/fair-752-tune-100k-20261224b/diskann3-s3-write.json): L_build=400, R=28, alpha=1.2, bits=8, max_degree=32, repr=scalar, rerank=none, scalar_std=2.0 | 32 | 192 | 0.965 | 1.02 | 1.44 | 1.96 | 2.91 | 2.75 | 3.76 | 0.79 | 1.21 | 4.66 | 42 | 0.5 | 0.2 | 0.2 | - | - | not measured | 0.00 | 0.00 | 0.00 | 2.02 | 0 of 2,124 | yes |
| RaBitQ-Library 0.10.1 | [`rabitq-s6`](results/fair-752-tune-100k-20261224b/rabitq-s6-write.json): M=16, ef_construction=200, nbits=8, num_clusters=16, rebuild_dead_frac=0.2 | 32 | 160 | 0.967 | 0.24 | 0.32 | 1.60 | 3.17 | 1.61 | 3.18 | 0.00 | 0.01 | 5.38 | 18 | 0.5 | 0.2 | 0.2 | - | 0.13 | 0.00 | 0.00 | 0.09 | 0.00 | 1.31 | 1 of 2,124 | yes |
| vsag 1.1.0 | [`vsag-s1`](results/fair-752-tune-100k-20261224b/vsag-s1-write.json): base=sq8, ef_construction=400, max_degree=32, remove_batch=1, rerank=none | 32 | 384 (tuning target missed) | 0.965 | 1.09 | 1.36 | 1.47 | 3.16 | 3.20 | 4.91 | 0.55 | 2.17 | 8.38 | 30 | 0.7 | 0.4 | 0.4 | - | 0.10 | 0.00 | 0.00 | 0.09 | 0.00 | 1.84 | 3 of 2,124 | yes |
| vsag 1.1.0 | [`vsag-s3`](results/fair-752-tune-100k-20261224b/vsag-s3-write.json): base=sq8, ef_construction=100, max_degree=32, remove_batch=1, rerank=none | 32 | 480 (tuning target missed) | 0.963 | 1.24 | 2.29 | 0.67 | 2.23 | 2.20 | 3.95 | 0.33 | 2.03 | 6.64 | 7 | 0.7 | 0.4 | 0.4 | - | 0.10 | 0.00 | 0.00 | 0.09 | 0.00 | 1.23 | 4 of 2,124 | yes |
| vsag 1.1.0 | [`vsag-s4`](results/fair-752-tune-100k-20261224b/vsag-s4-write.json): base=sq8, ef_construction=400, max_degree=32, remove_batch=16, rerank=none | 32 | 384 (tuning target missed) | 0.961 | 1.20 | 2.20 (due 8.29) | 1.51 | 2.93 (due 8.81) | 1.54 | 14.0 | 0.01 | 11.1 | 20.0 | 30 | 0.7 | 0.4 | 0.4 | - | 0.10 | 0.00 | 0.00 | 0.09 | 0.00 | 1.55 | 2 of 2,124 | yes |
| vsag 1.1.0 | [`vsag-s5`](results/fair-752-tune-100k-20261224b/vsag-s5-write.json): base=sq8, ef_construction=400, max_degree=32, remove_batch=64, rerank=none | 32 | 384 (tuning target missed) | 0.964 | 1.18 | 2.14 (due 31.3) | 1.47 | 2.70 (due 31.2) | 1.48 | 36.6 | 0.01 | 33.8 | 53.9 | 30 | 0.7 | 0.4 | 0.4 | - | 0.10 | 0.00 | 0.00 | 0.09 | 0.00 | 1.46 | 1 of 2,124 | yes |
| vsag 1.1.0 | [`vsag-s2`](results/fair-752-tune-100k-20261224b/vsag-s2-write.json): base=sq8, ef_construction=200, max_degree=32, remove_batch=1, rerank=none | 32 | 384 (tuning target missed) | 0.967 | 1.15 | 1.93 | 1.03 | 2.70 | 2.71 | 4.75 | 0.47 | 2.44 | 8.22 | 16 | 0.7 | 0.4 | 0.4 | - | 0.10 | 0.00 | 0.00 | 0.09 | 0.00 | 1.54 | 4 of 2,124 | yes |
| vsag 1.1.0 | [`vsag-s6`](results/fair-752-tune-100k-20261224b/vsag-s6-write.json): base=sq8, ef_construction=200, max_degree=32, remove_batch=16, rerank=none | 32 | 320 (tuning target missed) | 0.964 | 0.94 | 2.33 (due 5.53) | 0.91 | 2.12 (due 5.74) | 0.93 | 11.2 | 0.01 | 9.12 | 16.0 | 14 | 0.7 | 0.4 | 0.4 | - | 0.10 | 0.00 | 0.00 | 0.09 | 0.00 | 0.99 | 4 of 2,124 | yes |
| RaBitQ-Library 0.10.1 | [`rabitq-s3`](results/fair-752-tune-100k-20261224b/rabitq-s3-write.json): M=16, ef_construction=400, nbits=8, num_clusters=16 | 32 | 120 | 0.959 | 0.25 | 0.34 | 3.27 | 6.00 | 3.27 | 6.02 | 0.00 | 0.01 (due 1.09) | 16.2 | 38 | 0.5 | 1.0 | 0.2 | - | 0.12 | 0.00 | 0.00 | 0.09 | 0.00 | 5.27 | 1 of 2,124 | yes |
| RaBitQ-Library 0.10.1 | [`rabitq-s4`](results/fair-752-tune-100k-20261224b/rabitq-s4-write.json): M=16, ef_construction=200, nbits=8, num_clusters=64 | 32 | 160 | 0.969 | 0.28 | 0.36 | 1.82 | 3.49 | 1.83 | 3.57 | 0.00 | 0.01 | 33.2 | 22 | 0.5 | 1.1 | 0.2 | - | 0.10 | 0.00 | 0.00 | 0.09 | 0.00 | 3.25 | 1 of 2,124 | yes |
| RaBitQ-Library 0.10.1 | [`rabitq-s2`](results/fair-752-tune-100k-20261224b/rabitq-s2-write.json): M=16, ef_construction=100, nbits=8, num_clusters=16 | 32 | 160 | 0.960 | 0.24 | 0.35 | 0.98 | 2.06 | 0.99 | 2.08 | 0.01 | 0.01 | 4.61 | 11 | 0.5 | 1.1 | 0.2 | - | 0.10 | 0.00 | 0.00 | 0.09 | 0.00 | 1.86 | 1 of 2,124 | yes |
| RaBitQ-Library 0.10.1 | [`rabitq-s1`](results/fair-752-tune-100k-20261224b/rabitq-s1-write.json): M=16, ef_construction=200, nbits=8, num_clusters=16 | 32 | 160 | 0.966 | 0.24 | 0.38 | 1.66 | 3.29 | 1.67 | 3.35 | 0.00 | 0.01 | 30.5 | 17 | 0.5 | 1.1 | 0.2 | - | 0.10 | 0.00 | 0.00 | 0.09 | 0.00 | 3.05 | 1 of 2,124 | yes |
| RaBitQ-Library 0.10.1 | [`rabitq-s5`](results/fair-752-tune-100k-20261224b/rabitq-s5-write.json): M=16, ef_construction=200, nbits=8, num_clusters=256 | 32 | 120 | 0.962 | 0.26 | 0.33 | 1.83 | 3.51 | 1.84 | 3.54 | 0.00 | 0.01 | 65.5 | 21 | 0.7 | 1.2 | 0.2 | - | 0.10 | 0.00 | 0.00 | 0.09 | 0.00 | 3.19 | 2 of 2,124 | yes |
| Qdrant (`qdrant-edge`) 0.10.0 | [`qdrant-s6`](results/fair-752-tune-100k-20261224b/qdrant-s6-write.json): ef_construct=100, m=16, quantile=0.99, rescore=false, segments=4 | 32 | 480 (tuning target missed) | 0.860 | 1.34 | 2.14 | 0.08 | 0.14 | 0.09 | 0.16 | 0.02 | 0.04 | 77.4 | 5 | 0.1 | 0.3 | 0.2 | 0.9 | 0.58 | 0.36 | 0.66 | 0.43 | 1.00 | 0.74 | 0 of 2,124 | no: lowest recall 0.860 |
| Qdrant (`qdrant-edge`) 0.10.0 | [`qdrant-s4`](results/fair-752-tune-100k-20261224b/qdrant-s4-write.json): ef_construct=100, m=16, quantile=1.0, rescore=false | 32 | 480 (tuning target missed) | 0.879 | 1.05 | 2.22 | 0.08 | 0.13 | 0.09 | 0.15 | 0.02 | 0.04 | 54.0 | 5 | 0.1 | 0.3 | 0.2 | 1.2 | 0.52 | 0.36 | 0.66 | 0.43 | 5.00 | 0.80 | 0 of 2,124 | no: lowest recall 0.879 |
| Qdrant (`qdrant-edge`) 0.10.0 | [`qdrant-s1`](results/fair-752-tune-100k-20261224b/qdrant-s1-write.json): ef_construct=100, m=16, quantile=0.99, rescore=false | 32 | 480 (tuning target missed) | 0.870 | 1.04 | 1.40 | 0.07 | 0.12 | 0.08 | 0.13 | 0.02 | 0.04 | 48.2 | 5 | 0.1 | 0.3 | 0.2 | 1.2 | 0.52 | 0.36 | 0.66 | 0.43 | 5.00 | 0.78 | 0 of 2,124 | no: lowest recall 0.870 |
| Qdrant (`qdrant-edge`) 0.10.0 | [`qdrant-s2`](results/fair-752-tune-100k-20261224b/qdrant-s2-write.json): ef_construct=200, m=16, quantile=0.99, rescore=false | 32 | 320 (tuning target missed) | 0.875 | 0.87 | 1.72 | 0.07 | 0.13 | 0.08 | 0.14 | 0.02 | 0.04 | 47.8 | 9 | 0.1 | 0.3 | 0.2 | 1.2 | 0.52 | 0.36 | 0.66 | 0.43 | 5.01 | 0.89 | 0 of 2,124 | no: lowest recall 0.875 |
| Qdrant (`qdrant-edge`) 0.10.0 | [`qdrant-s3`](results/fair-752-tune-100k-20261224b/qdrant-s3-write.json): ef_construct=400, m=16, quantile=0.99, rescore=false | 32 | 240 (tuning target missed) | 0.870 | 0.76 | 1.36 | 0.05 | 0.11 | 0.06 | 0.12 | 0.01 | 0.04 | 50.5 | 14 | 0.1 | 0.3 | 0.2 | 1.2 | 0.52 | 0.36 | 0.66 | 0.43 | 5.01 | 1.01 | 0 of 2,124 | no: lowest recall 0.870 |
| Qdrant (`qdrant-edge`) 0.10.0 | [`qdrant-s5`](results/fair-752-tune-100k-20261224b/qdrant-s5-write.json): ef_construct=100, m=16, quantile=0.95, rescore=false | 32 | 320 (tuning target missed) | 0.817 | 0.97 | 1.75 | 0.09 | 0.14 | 0.10 | 0.16 | 0.02 | 0.05 | 57.2 | 5 | 0.1 | 0.3 | 0.2 | 1.2 | 0.52 | 0.36 | 0.66 | 0.43 | 5.00 | 0.80 | 0 of 2,124 | no: lowest recall 0.817 |
| DiskANN3 0.64.0+main | [`diskann3-s4`](results/fair-752-tune-100k-20261224b/diskann3-s4-write.json): L_build=100, R=28, alpha=1.2, bits=8, max_degree=32, repr=scalar, rerank=none, scalar_std=1.5 | 32 | 240 (tuning target missed) | 0.904 | 1.38 | 1.81 | 0.79 | 1.18 | 1.43 | 2.15 | 0.68 | 1.28 | 2.80 | 17 | 0.5 | 0.2 | 0.2 | - | - | not measured | 0.00 | 0.00 | 0.00 | 1.19 | 0 of 2,124 | no: lowest recall 0.904 |


## Aging at 100,000 vectors

The lowest recall is over 500 queries at each checkpoint. **Aged minus fresh** compares the recall at the end with a fresh index of the same rows (negative: the old index is worse).


### 8-bit codes only


**4 cores**

| Library | Run and settings | Links | Effort | Lowest recall@10 | Search p50 ms | Search p99 ms | Add p50 ms | Add p99 ms | Update p50 ms | Update p99 ms | Delete p50 ms | Delete p99 ms | Slowest op ms | Build s | Peak own GiB, build | Peak own GiB, stream | Own GiB, end | Mapped files GiB | Disk GiB | of it full vectors GiB | Written GiB, build | Written GiB, save and tune | Written GiB, stream | CPU s per 1,000 ops | New rows not found | Recall start | Recall end | Aged minus fresh | Renewals | Meets the limits |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| FAISS 1.16.1 | [`faiss-hnswsq8`](results/aging-752-100k-20261222/faiss-hnswsq8-aging.json): hnswsq, rerank_k=0 | 64 | 192 | 0.963 | 0.80 | 1.16 | 0.68 | 1.22 | 0.84 | 1.50 | 0.00 | 0.01 | 38.9 | 17 | 0.42 | 0.38 | 0.30 | - | 0.11 | not measured | not measured | not measured | not measured | 1.87 | 1 of 17,034 | 0.965 | 0.967 | -0.009 | 3.07 | yes |


**2 cores**

| Library | Run and settings | Links | Effort | Lowest recall@10 | Search p50 ms | Search p99 ms | Add p50 ms | Add p99 ms | Update p50 ms | Update p99 ms | Delete p50 ms | Delete p99 ms | Slowest op ms | Build s | Peak own GiB, build | Peak own GiB, stream | Own GiB, end | Mapped files GiB | Disk GiB | of it full vectors GiB | Written GiB, build | Written GiB, save and tune | Written GiB, stream | CPU s per 1,000 ops | New rows not found | Recall start | Recall end | Aged minus fresh | Renewals | Meets the limits |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| RaBitQ-Library 0.10.1 | [`rabitq8-m16`](results/aging-752-100k-r2-20261223/rabitq8-m16-aging.json): nbits=8 | 32 | 400 | 0.966 | 0.53 | 0.74 | 1.83 | 3.69 | 2.05 | 4.72 (due 8.30) | 0.00 | 0.01 (due 1.33) | 67.2 | 41 | 0.55 | 1.02 | 0.22 | - | 0.10 | not measured | not measured | not measured | not measured | 3.77 | 17 of 17,034 | 0.969 | 0.972 | -0.009 | 3.07 | yes |
| tiervec `93b98205` | [`tv-sq8only-centered`](results/aging-752-100k-20261222/tv-sq8only-centered-aging.json): sq8=true, sq8Centered=true, sq8Only=true, mergeMode=INSERT | 32 | 320 | 0.966 | 1.54 | 3.08 (due 5.06) | 0.02 | 0.03 (due 1.93) | 0.02 | 0.04 (due 2.14) | 0.01 | 0.02 | 90.0 | 38 | 0.78 | 1.18 | 0.18 | - | 0.09 | not measured | not measured | not measured | not measured | 1.08 | 0 of 17,034 | 0.968 | 0.971 | -0.010 | 3.07 | yes |


### 8-bit codes, 16-bit recheck


**4 cores**

| Library | Run and settings | Links | Effort | Lowest recall@10 | Search p50 ms | Search p99 ms | Add p50 ms | Add p99 ms | Update p50 ms | Update p99 ms | Delete p50 ms | Delete p99 ms | Slowest op ms | Build s | Peak own GiB, build | Peak own GiB, stream | Own GiB, end | Mapped files GiB | Disk GiB | of it full vectors GiB | Written GiB, build | Written GiB, save and tune | Written GiB, stream | CPU s per 1,000 ops | New rows not found | Recall start | Recall end | Aged minus fresh | Renewals | Meets the limits |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| DiskANN3 0.64.0+main | [`diskann3-sq8-r32`](results/aging-752-100k-20261222/diskann3-sq8-r32-aging.json): L_build=200, R=32, alpha=1.2, bits=8, repr=scalar, rerank=f16 | 32 + slack | 192 | 0.970 | 1.34 | 1.82 | 1.30 | 1.97 | 2.13 | 3.83 (due 11.0) | 0.69 | 1.42 | 118.6 | 33 | 0.64 | 0.43 | 0.43 | - | - | not measured | not measured | not measured | not measured | 1.21 | 0 of 17,034 | 0.979 | 0.977 | -0.009 | 3.07 | yes |
| tiervec `93b98205` | [`tv-sq8`](results/aging-752-100k-20261222/tv-sq8-aging.json): fp16=true, sq8=true, mergeMode=INSERT | 32 | 320 | 0.970 | 1.36 | 2.30 | 0.01 | 0.03 | 0.02 | 0.03 | 0.01 | 0.02 | 15.7 | 11 | 0.50 | 0.87 | 0.36 | - | 0.23 | not measured | not measured | not measured | not measured | 0.73 | 0 of 17,034 | 0.970 | 0.973 | -0.006 | 3.07 | yes |


**2 cores**

| Library | Run and settings | Links | Effort | Lowest recall@10 | Search p50 ms | Search p99 ms | Add p50 ms | Add p99 ms | Update p50 ms | Update p99 ms | Delete p50 ms | Delete p99 ms | Slowest op ms | Build s | Peak own GiB, build | Peak own GiB, stream | Own GiB, end | Mapped files GiB | Disk GiB | of it full vectors GiB | Written GiB, build | Written GiB, save and tune | Written GiB, stream | CPU s per 1,000 ops | New rows not found | Recall start | Recall end | Aged minus fresh | Renewals | Meets the limits |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| vsag 1.1.0 | [`vsag-sq8-fp16-b16`](results/aging-752-100k-v2-20261223/vsag-sq8-fp16-b16-aging.json): base=sq8, remove_batch=16, rerank=fp16 | 32 | 320 | 0.966 | 1.16 | 2.09 (due 9.27) | 1.23 | 2.51 (due 10.3) | 1.47 | 14.0 | 0.01 | 11.6 | 30.4 | 32 | 0.80 | 0.66 | 0.66 | - | 0.23 | not measured | not measured | not measured | not measured | 1.03 | 44 of 17,034 | 0.972 | 0.975 | -0.006 | 3.07 | yes |


### 8-bit codes, 32-bit recheck


**2 cores**

| Library | Run and settings | Links | Effort | Lowest recall@10 | Search p50 ms | Search p99 ms | Add p50 ms | Add p99 ms | Update p50 ms | Update p99 ms | Delete p50 ms | Delete p99 ms | Slowest op ms | Build s | Peak own GiB, build | Peak own GiB, stream | Own GiB, end | Mapped files GiB | Disk GiB | of it full vectors GiB | Written GiB, build | Written GiB, save and tune | Written GiB, stream | CPU s per 1,000 ops | New rows not found | Recall start | Recall end | Aged minus fresh | Renewals | Meets the limits |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| Qdrant (`qdrant-edge`) 0.10.0 | [`qdrant-sq8-m16-recheck`](results/aging-752-100k-q-20261223/qdrant-sq8-m16-recheck-aging.json) | 32 | 256 | 0.972 | 0.83 | 3.80 | 0.06 | 0.11 (due 2.21) | 0.07 | 0.13 (due 2.25) | 0.01 | 0.03 (due 1.73) | 106.0 | 15 | 0.15 | 0.31 | 0.23 | 1.26 | 0.46 | not measured | not measured | not measured | not measured | 0.80 | 0 of 17,034 | 0.974 | 0.983 | +0.003 | 3.07 | yes |
| Lance 15.0.0 | [`lance-sq8-m16-recheck`](results/aging-752-100k-q-20261223/lance-sq8-m16-recheck-aging.json) | 32 | 256 | 0.975 | 7.94 (due 11,096) | 134.9 (due 28,486) | 0.78 (due 11,238) | 16.0 (due 28,483) | 5.06 (due 11,106) | 23.9 (due 28,435) | 2.53 (due 11,238) | 16.9 (due 28,484) | 30,063 | 25 | 1.13 | 2.87 | 2.87 | - | 0.41 | not measured | not measured | not measured | not measured | 6.86 | 0 of 491 | 0.975 | - | - | 0.09 | stopped: more than 30 s behind the stream after 23,948 of 810,000 operations |


### 32-bit floats only


**2 cores**

| Library | Run and settings | Links | Effort | Lowest recall@10 | Search p50 ms | Search p99 ms | Add p50 ms | Add p99 ms | Update p50 ms | Update p99 ms | Delete p50 ms | Delete p99 ms | Slowest op ms | Build s | Peak own GiB, build | Peak own GiB, stream | Own GiB, end | Mapped files GiB | Disk GiB | of it full vectors GiB | Written GiB, build | Written GiB, save and tune | Written GiB, stream | CPU s per 1,000 ops | New rows not found | Recall start | Recall end | Aged minus fresh | Renewals | Meets the limits |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| hnswlib 0.8.0+ | [`hnswlib-f32`](results/aging-752-100k-20261222/hnswlib-f32-aging.json) | 32 | 320 | 0.969 | 1.27 | 1.62 | 1.06 | 3.93 | 1.25 | 3.95 | 0.00 | 0.01 | 34.2 | 28 | 0.34 | 0.38 | 0.38 | - | 0.30 | not measured | not measured | not measured | not measured | 0.88 | 28 of 17,034 | 0.976 | 0.974 | -0.011 | 3.07 | yes |


### 16-bit floats only


**2 cores**

| Library | Run and settings | Links | Effort | Lowest recall@10 | Search p50 ms | Search p99 ms | Add p50 ms | Add p99 ms | Update p50 ms | Update p99 ms | Delete p50 ms | Delete p99 ms | Slowest op ms | Build s | Peak own GiB, build | Peak own GiB, stream | Own GiB, end | Mapped files GiB | Disk GiB | of it full vectors GiB | Written GiB, build | Written GiB, save and tune | Written GiB, stream | CPU s per 1,000 ops | New rows not found | Recall start | Recall end | Aged minus fresh | Renewals | Meets the limits |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| NGT 2.9.3 | [`ngt-f16`](results/aging-752-100k-v-20261223/ngt-f16-aging.json): object=f16 | about 32 | 1.1 | 0.954 | 1.05 | 3.22 | 0.43 | 2.26 | 0.81 | 4.11 | 0.32 | 2.26 | 224.4 | 30 | 0.23 | 0.27 | 0.27 | - | 0.18 | not measured | not measured | not measured | not measured | 0.76 | 3 of 17,034 | 0.979 | 0.959 | -0.022 | 3.07 | yes |


### 4-bit codes, 16-bit recheck


**2 cores**

| Library | Run and settings | Links | Effort | Lowest recall@10 | Search p50 ms | Search p99 ms | Add p50 ms | Add p99 ms | Update p50 ms | Update p99 ms | Delete p50 ms | Delete p99 ms | Slowest op ms | Build s | Peak own GiB, build | Peak own GiB, stream | Own GiB, end | Mapped files GiB | Disk GiB | of it full vectors GiB | Written GiB, build | Written GiB, save and tune | Written GiB, stream | CPU s per 1,000 ops | New rows not found | Recall start | Recall end | Aged minus fresh | Renewals | Meets the limits |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| tiervec `93b98205` | [`tv-rabitq4`](results/aging-752-100k-20261222/tv-rabitq4-aging.json): codes=rabitq4, fp16=true, mergeMode=INSERT | 32 | 320 | 0.970 | 1.40 | 2.32 | 0.02 | 0.05 | 0.02 | 0.05 | 0.01 | 0.03 | 18.3 | 32 | 0.44 | 0.80 | 0.37 | - | 0.21 | not measured | not measured | not measured | not measured | 1.46 | 0 of 17,034 | 0.970 | 0.976 | -0.003 | 3.07 | yes |
| ScaNN 1.4.2+ | [`scann-bf16`](results/aging-752-100k-r2-20261223/scann-bf16-aging.json): reorder=bfloat16 | - | 384 (tuning target missed) | 0.965 | 3.33 | 4.10 (due 75.6) | 0.24 | 0.34 (due 81.2) | 0.24 | 0.35 (due 83.5) | 0.07 | 0.10 (due 38.9) | 555.6 | 11 | 0.80 | 1.17 | 1.16 | - | 0.18 | not measured | not measured | not measured | not measured | 1.08 | 0 of 17,034 | 0.967 | 0.968 | -0.007 | 3.07 | yes |


## Searches beside writes

One run of each library, 100,000 vectors, 20,000 operations of the write mix, 4 cores. The host was not quiet: its 1-minute load average at the start of these runs was 10 to 49. Times count from the moment a search was due. One thread searches while a second one writes. Under "driver lock" the test program lets only one of the two call the library at a time ([README](README.md#searches-beside-writes-beside)).

| Library | Stored form | Effort | Lowest recall@10 | Lock | Search p50 / p99 / max ms, writes stopped | Search p50 / p99 / max ms, beside writes | Beside writes without the wait, p50 / p99 ms | Write p99 ms alone | Write p99 ms beside searches | Overlap searches / writes | Deleted returned / probes missed | Meets the limits |
|---|---|---|---|---|---|---|---|---|---|---|---|---|
| DiskANN3 0.64.0+main | 8-bit codes, 16-bit recheck | 64 | 0.965 | none | 0.8 / 1.0 / 1.1 | 0.7 / 1.0 / 1.1 | 0.61 / 0.82 | 3.3 | 3.3 | 1.00 / 0.99 | 0 / 0 of 711 | yes |
| FAISS 1.16.1 | 32-bit floats only | 64 | 0.972 | driver lock | 0.6 / 0.8 / 2.5 | 0.6 / 1.7 / 112.2 | 0.42 / 0.69 | 1.6 | 1.7 | 1.00 / 0.99 | 0 / 0 of 711 | yes |
| hnswlib 0.8.0+ | 32-bit floats only | 120 | 0.972 | driver lock | 0.7 / 0.9 / 1.1 | 0.7 / 3.2 / 4.5 | 0.55 / 0.75 | 4.0 | 4.0 | 1.00 / 0.99 | 0 / 2 of 711 | yes |
| Qdrant (`qdrant-edge`) 0.10.0 | 8-bit codes, 32-bit recheck | 96 | 0.966 | none | 1.0 / 1.7 / 1.8 | 0.9 / 1.7 / 13.0 | 0.84 / 1.58 | 0.3 | 0.4 | 1.00 / 0.99 | 0 / 0 of 711 | yes |
| tiervec `021f8d88` | 8-bit codes, 16-bit recheck | 120 | 0.978 | none | 0.8 / 1.2 / 1.4 | 0.8 / 1.2 / 1.5 | 0.62 / 1.05 | 0.3 | 0.3 | 1.00 / 0.99 | 0 / 0 of 711 | yes |
| vsag 1.1.0 | 8-bit codes, 16-bit recheck | 120 | 0.962 | none | 1.3 / 1.8 / 1.8 | 0.8 / 7.8 / 10.3 | 0.62 / 7.68 | 12.0 | 11.4 | 1.00 / 0.99 | 0 / 2 of 711 | yes |


## Searches limited to one user's rows

One run of each library, 100,000 vectors, 20,000 operations of the write mix, 4 cores. The host was not quiet: its 1-minute load average at the start of these runs was 7 to 46. Times count from the moment a search was due. Every row belongs to one user, and every search asks for the ten nearest rows of one user, with the library's own filter ([README](README.md#search-with-a-filter-filtered)). The column names give the share of all rows that the user has. One thread asks all four shares in turn, so a slow share also makes the p99 of the other shares worse, and the p50 too when the thread cannot keep up. Where the time from the due moment is much higher than the time of the call, the second is in brackets (no wait). A host can also scan the rows of a very small group exactly, which this test does not do.

Rows of another user, deleted rows, or repeated rows returned, over these runs: 0.


### Users' rows drawn at random

| Library | Stored form | 0.1%: effort | 0.1%: lowest recall | 0.1%: p50 / p99 ms | 1%: effort | 1%: lowest recall | 1%: p50 / p99 ms | 10%: effort | 10%: lowest recall | 10%: p50 / p99 ms | 50%: effort | 50%: lowest recall | 50%: p50 / p99 ms |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| DiskANN3 0.64.0+main | 8-bit codes, 16-bit recheck | 768 | 0.973 | 18.8 / 28.8 | 192 | 0.958 | 6.4 / 25.4 (no wait 5.26 / 7.52) | 96 | 0.976 | 2.9 / 17.4 (no wait 2.75 / 3.41) | 96 | 0.975 | 2.4 / 8.6 (no wait 2.30 / 3.28) |
| FAISS 1.16.1 | 32-bit floats only | 4096 | 0.962 | 16.9 / 19.6 | 768 | 0.964 | 3.7 / 17.3 (no wait 3.30 / 4.22) | 192 | 0.971 | 1.2 / 11.1 (no wait 1.06 / 1.47) | 96 | 0.979 | 0.8 / 1.0 |
| hnswlib 0.8.0+ | 32-bit floats only | 10 | 0.992 | 15.6 / 24.5 | 20 | 0.982 | 6.0 / 21.0 (no wait 5.28 / 7.79) | 30 | 0.966 | 1.3 / 12.8 (no wait 1.17 / 1.71) | 80 | 0.977 | 0.9 / 1.2 |
| Qdrant (`qdrant-edge`) 0.10.0 | 8-bit codes, 32-bit recheck | 16 | 1.000 | 0.5 / 0.8 | 16 | 0.997 | 0.7 / 0.9 | 48 | 0.976 | 1.0 / 1.2 | 384 | 0.977 | 2.2 / 2.6 |
| tiervec `021f8d88` | 8-bit codes, 16-bit recheck | 20 | 0.997 | 0.6 / 0.9 | 20 | 0.996 | 0.9 / 1.3 | 40 | 0.994 | 2.4 / 3.0 | 80 | 0.981 | 0.9 / 1.3 |
| vsag 1.1.0 | 8-bit codes, 16-bit recheck | 10 | 0.988 | 13.2 / 21.9 | 20 | 0.982 | 4.8 / 16.9 (no wait 4.26 / 6.17) | 30 | 0.974 | 1.2 / 8.4 (no wait 1.04 / 1.50) | 80 | 0.971 | 0.9 / 5.6 (no wait 0.74 / 1.02) |

- hnswlib 0.8.0+: 1 of 541 new rows not found by their user right after the write.


### Users' rows close together (by topic)

| Library | Stored form | 0.1%: effort | 0.1%: lowest recall | 0.1%: p50 / p99 ms | 1%: effort | 1%: lowest recall | 1%: p50 / p99 ms | 10%: effort | 10%: lowest recall | 10%: p50 / p99 ms | 50%: effort | 50%: lowest recall | 50%: p50 / p99 ms |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| DiskANN3 0.64.0+main | 8-bit codes, 16-bit recheck | 768 | 0.945 | 23.5 / 65.4 (no wait 21.9 / 37.2) | 1536 | 0.973 | 33.0 / 76.4 (no wait 25.7 / 57.6) | 768 | 0.990 | 21.6 / 71.5 (no wait 12.6 / 19.6) | 192 | 0.981 | 3.9 / 58.8 (no wait 2.83 / 4.40) |
| FAISS 1.16.1 | 32-bit floats only | 12288 | 0.976 | 16999.7 / 28353.5 (no wait 78.3 / 83.3) | 16384 (top of the grid, tuning target missed) | 0.958 | 17085.6 / 28428.3 (no wait 125.7 / 133.3) | 3072 | 0.983 | 17077.0 / 28409.8 (no wait 12.2 / 14.3) | 256 | 0.978 | 17052.1 / 28337.8 (no wait 1.30 / 1.73) |
| hnswlib 0.8.0+ | 32-bit floats only | 10 | 0.993 | 15.5 / 35.6 | 20 | 0.986 | 10.6 / 46.7 (no wait 8.10 / 42.0) | 30 | 0.972 | 7.5 / 40.8 (no wait 6.11 / 14.7) | 80 | 0.972 | 0.7 / 26.2 (no wait 0.54 / 4.00) |
| Qdrant (`qdrant-edge`) 0.10.0 | 8-bit codes, 32-bit recheck | 16 | 1.000 | 0.5 / 0.7 | 16 | 0.995 | 0.6 / 0.8 | 64 | 0.967 | 0.9 / 1.2 | 192 | 0.931 | 1.1 / 1.8 |
| tiervec `021f8d88` | 8-bit codes, 16-bit recheck | 20 | 0.997 | 0.6 / 0.8 | 20 | 0.991 | 0.7 / 1.0 | 20 | 0.986 | 2.2 / 2.7 | 80 | 0.977 | 0.8 / 4.9 |
| vsag 1.1.0 | 8-bit codes, 16-bit recheck | 10 | 0.989 | 14.1 / 38.9 | 20 | 0.984 | 9.4 / 49.8 (no wait 7.03 / 41.0) | 30 | 0.965 | 6.5 / 40.7 (no wait 5.33 / 11.9) | 80 | 0.969 | 0.9 / 32.2 (no wait 0.66 / 4.16) |

- DiskANN3 0.64.0+main at 0.1%: lowest recall 0.945, under the limit of 0.95.
- DiskANN3 0.64.0+main at 0.1%: fewer than ten rows in 10 of 1651 searches.
- FAISS 1.16.1 at 0.1%: p99 from the due moment over the limit of 100 ms.
- FAISS 1.16.1 at 0.1%: slowest search 28.5 s, over the limit of 1 s.
- FAISS 1.16.1 at 1%: p99 from the due moment over the limit of 100 ms.
- FAISS 1.16.1 at 1%: slowest search 28.6 s, over the limit of 1 s.
- FAISS 1.16.1 at 10%: p99 from the due moment over the limit of 100 ms.
- FAISS 1.16.1 at 10%: slowest search 28.5 s, over the limit of 1 s.
- FAISS 1.16.1 at 50%: p99 from the due moment over the limit of 100 ms.
- FAISS 1.16.1 at 50%: slowest search 28.4 s, over the limit of 1 s.
- FAISS 1.16.1: slowest write 28.6 s, over the limit of 1 s.
- hnswlib 0.8.0+: 1 of 534 new rows not found by their user right after the write.
- Qdrant (`qdrant-edge`) 0.10.0 at 50%: lowest recall 0.931, under the limit of 0.95.
- vsag 1.1.0: 1 of 534 new rows not found by their user right after the write.
