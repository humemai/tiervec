# Results of the core bake-off

<!-- Written by results/make_tables.py from results/*/*.json. Do not edit by hand. -->

This page lists the runs of the core bake-off ([#752](https://github.com/humemai/tiervec/issues/752)). It tests vector index libraries with one program and one stream of operations ([README](README.md)), on 768-dimensional text embeddings with cosine distance. The **write mix** loads 1,000,000 vectors and then runs 600,000 operations at 200 per second, mostly adds, updates, and deletes. The **aging** test holds 100,000 live vectors and replaces them about three times, in 810,000 operations at 300 per second. A run meets the limits when recall@10 is at least 0.95 at every checkpoint, the search p99 is at most 100 ms, no operation takes more than 1 second, and the run does not fall more than 30 seconds behind.

**These are single runs on a shared machine.** They are good for "meets the limits or not" and for large differences. They do not rank results that are close. The finalists run again alone, three times each.

How to read the tables:

- Each table holds one stored form (what the index keeps of each vector) and one number of cores. Tables with 2 cores and tables with 4 cores cannot be compared.
- Rows that meet the limits come first, with the lowest peak of own memory first (the higher of the load and the stream). The other rows follow, each with the reason.
- **Own memory** is anonymous memory of the process. It includes about 0.1 GiB of the test program at 1,000,000 vectors. It does not include the mapped input file of vectors (about 3 GiB resident at 1,000,000).
- **Mapped files** is file-backed memory at the peak of the stream without the input file of vectors: index files that the library maps and that were in memory. A page mapped twice counts twice. The figure is approximate, and it is shown above 0.25 GiB.
- Latencies are work times. "due" adds the figure counted from the moment the operation was due, when it is much higher. The limits and the slowest operation are judged from the due moment.
- **Links** is the number of links per row on the base layer of the graph. Rows with different numbers are not on equal terms.
- CPU time is for the whole process during the stream, so it includes merges, rebuilds, and the checks of the test program.
- Every run builds with 3 threads, also on 2 cores.
- "-" means not measured or not there. A stopped run has figures only for the part that it ran.

Deleted rows that a search returned, over all runs: 0.


## Write mix at 1,000,000 vectors

The lowest recall is over 100 queries at each checkpoint.


### 8-bit codes only

Qdrant and Lance also keep the 32-bit rows on disk here. No search reads them.


**4 cores**

| Library | Run and settings | Links | Lowest recall@10 | Search p50 ms | Search p99 ms | Add p50 ms | Add p99 ms | Update p99 ms | Slowest op ms | Load s | Peak own GiB, load | Peak own GiB, stream | Own GiB, end | Mapped files GiB | Disk GiB | CPU s per 1,000 ops | New rows not found | Meets the limits |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| FAISS 1.16.1 | [`faiss-hnswsq8-m16`](results/bakeoff-752-1m-f-20261223/faiss-hnswsq8-m16-write.json): hnswsq, M=16, ef_construction=200, rerank_k=0 | 32 | 0.965 | 0.96 | 1.42 | 0.80 | 1.58 | 1.59 | 31.2 | 202 | 1.7 | 2.3 | 1.3 | - | 1.11 | 1.80 | 13 of 21,425 | yes |
| tiervec `96c684e5` | [`tv-c-onegraph-t5000`](results/bakeoff-752-1m-x-20261223/tv-c-onegraph-t5000-write.json): sq8=true, sq8Centered=true, sq8Only=true, maxSegments=1, mergeMode=INSERT, tailLimit=5000 | 32 | 0.977 | 1.68 | 3.61 | 0.02 | 0.04 | 0.04 | 18.0 | 202 | 2.4 | 2.0 | 1.4 | - | 1.01 | 2.41 | 0 of 21,425 | yes |
| tiervec `96c684e5` | [`tv-c-segments`](results/bakeoff-752-1m-x-20261223/tv-c-segments-write.json): sq8=true, sq8Centered=true, sq8Only=true, mergeMode=INSERT | 32 | 0.979 | 2.00 | 4.00 | 0.02 | 0.04 | 0.05 | 8.21 | 187 | 2.4 | 2.1 | 1.4 | - | 1.01 | 5.61 | 0 of 21,425 | yes |
| FAISS 1.16.1 | [`faiss-hnswsq8`](results/bakeoff-752-1m-20261222/faiss-hnswsq8-write.json): hnswsq, rerank_k=0 | 64 | 0.974 | 0.95 | 1.38 | 0.90 | 1.74 | 1.74 | 29.1 | 271 | 1.8 | 2.6 | 1.5 | - | 1.26 | 2.03 | 1 of 21,425 | yes |
| tiervec `0419bb98` | [`tv-sq8only-lean-centered`](results/bakeoff-752-1m-p4c-20261223/tv-sq8only-lean-centered-write.json): sq8=true, sq8Centered=true, sq8Only=true, mergeMode=INSERT | 32 | 0.975 | 1.83 | 4.53 | 0.02 | 0.04 | 0.04 | 65.1 | 201 | 2.4 | 3.7 | 1.4 | - | 1.01 | 5.36 | 0 of 21,425 | yes |
| tiervec `ee3519cb` | [`tiervec-sq8only`](results/bakeoff-752-1m-s-20261222/tiervec-sq8only-write.json): sq8=true, sq8Only=true | 32 | 0.950 | 6.94 | 19.0 (due 31.3) | 0.04 | 0.07 (due 14.7) | 0.07 (due 14.7) | 488.2 | 411 | 7.7 | 7.8 | 1.2 | - | 0.96 | 15.27 | 0 of 21,425 | yes |
| tiervec `ee3519cb` | [`tiervec-sq8only-onegraph`](results/bakeoff-752-1m-one-20261222/tiervec-sq8only-onegraph-write.json): sq8=true, sq8Only=true, maxSegments=1, mergeMode=INSERT, tailLimit=10000 | 32 | 0.950 | 4.09 | 7.32 (due 30.5) | 0.03 | 0.05 (due 22.5) | 0.05 (due 24.7) | 613.8 | 411 | 7.7 | 11.3 | 1.2 | - | 1.02 | 3.53 | 0 of 21,425 | yes |
| usearch 2.26.6 | [`usearch-i8`](results/bakeoff-752-1m-20261222/usearch-i8-write.json): dtype=i8 | 32 | 0.854 | 8.01 | 11.2 (due 15.2) | 0.63 | 1.27 (due 6.76) | 1.26 (due 6.76) | 99.9 | 363 | 1.1 | 1.3 | 1.3 | - | 0.99 | 1.67 | 56 of 21,425 | no: lowest recall 0.854 |
| DiskANN3 0.64.0+main | [`diskann3-sq8-r32-codes`](results/bakeoff-752-1m-f-20261223/diskann3-sq8-r32-codes-write.json): L_build=200, R=32, alpha=1.2, bits=8, repr=scalar, rerank=none | 32 | 0.922 | 6.17 | 9.16 | 2.02 | 3.09 (due 5.81) | 4.45 (due 6.90) | 143.7 | 528 | 1.6 | 1.4 | 1.4 | - | - | 2.88 | 0 of 21,425 | no: lowest recall 0.922 |
| Qdrant (`qdrant-edge`) 0.10.0 | [`qdrant-sq8-m16-codes`](results/bakeoff-752-1m-q4c-20261223/qdrant-sq8-m16-codes-write.json): rescore=false | 32 | 0.883 | 2.28 | 5.63 | 0.07 | 0.13 | 0.14 | 103.7 | 117 | 1.3 | 2.5 | 1.6 | 8.1 | 4.57 | 1.54 | 0 of 21,425 | no: lowest recall 0.883 |


**2 cores**

| Library | Run and settings | Links | Lowest recall@10 | Search p50 ms | Search p99 ms | Add p50 ms | Add p99 ms | Update p99 ms | Slowest op ms | Load s | Peak own GiB, load | Peak own GiB, stream | Own GiB, end | Mapped files GiB | Disk GiB | CPU s per 1,000 ops | New rows not found | Meets the limits |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| FAISS 1.16.1 | [`faiss-hnswsq8-m16`](results/bakeoff-752-1m-f2c-20261223/faiss-hnswsq8-m16-write.json): hnswsq, M=16, ef_construction=200, rerank_k=0 | 32 | 0.965 | 0.98 | 1.37 | 0.82 | 1.58 | 1.58 | 33.1 | 326 | 1.8 | 2.4 | 1.3 | - | 1.11 | 1.90 | 15 of 21,425 | yes |
| tiervec `0419bb98` | [`tv-sq8only-lean-centered`](results/bakeoff-752-1m-p-20261222/tv-sq8only-lean-centered-write.json): sq8=true, sq8Centered=true, sq8Only=true, mergeMode=INSERT | 32 | 0.978 | 1.84 | 5.07 | 0.01 | 0.05 (due 2.91) | 0.05 (due 2.93) | 15.5 | 286 | 2.4 | 3.6 | 1.2 | - | 1.01 | 5.95 | 0 of 21,425 | yes |
| RaBitQ-Library 0.10.1 | [`rabitq8-m16`](results/bakeoff-752-1m-r2-20261223/rabitq8-m16-write.json): nbits=8 | 32 | 0.966 | 0.35 | 0.49 | 2.09 | 4.31 | 4.32 | 19.8 | 475 | 5.3 | 10.8 | 1.5 | - | 1.04 | 3.86 | 42 of 21,425 | yes |
| tiervec `0419bb98` | [`tv-sq8only-lean`](results/bakeoff-752-1m-p-20261222/tv-sq8only-lean-write.json): sq8=true, sq8Only=true, mergeMode=INSERT | 32 | 0.949 | 3.96 | 12.2 (due 16.6) | 0.01 | 0.03 (due 5.73) | 0.04 (due 5.77) | 100.2 | 284 | 2.0 | 3.6 | 1.3 | - | 1.01 | 5.98 | 0 of 21,425 | no: lowest recall 0.949 |
| Lance 15.0.0 | [`lance-sq8-m16-codes`](results/bakeoff-752-1m-q-20261223/lance-sq8-m16-codes-write.json): rescore=false | 32 | 0.958 | 9.15 (due 2,817) | 139.6 (due 26,942) | 0.84 (due 3,340) | 14.9 (due 27,181) | 35.3 (due 26,928) | 30,002 | 268 | 5.2 | 7.4 | 7.4 | - | 3.83 | 10.28 | 0 of 1,028 | stopped: more than 30 s behind the stream after 28,817 of 600,000 operations |


### 8-bit codes, 16-bit recheck


**4 cores**

| Library | Run and settings | Links | Lowest recall@10 | Search p50 ms | Search p99 ms | Add p50 ms | Add p99 ms | Update p99 ms | Slowest op ms | Load s | Peak own GiB, load | Peak own GiB, stream | Own GiB, end | Mapped files GiB | Disk GiB | CPU s per 1,000 ops | New rows not found | Meets the limits |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| DiskANN3 0.64.0+main | [`diskann3-sq8-r32`](results/bakeoff-752-1m-c-20261222/diskann3-sq8-r32-write.json): L_build=200, R=32, alpha=1.2, bits=8, repr=scalar, rerank=f16 | 32 | 0.969 | 1.25 | 1.73 | 1.85 | 2.77 | 4.06 | 127.7 | 373 | 3.5 | 3.3 | 3.3 | - | - | 2.00 | 0 of 21,425 | yes |
| DiskANN3 0.64.0+main | [`diskann3-sq8`](results/bakeoff-752-1m-20261222/diskann3-sq8-write.json): bits=8, repr=scalar, rerank=f16 | 64 | 0.957 | 1.22 | 1.95 | 1.64 | 3.21 | 7.31 | 98.2 | 341 | 3.7 | 3.5 | 3.5 | - | - | 2.21 | 0 of 21,425 | yes |
| tiervec `ec5af9bb` | [`tv-sq8-lean`](results/bakeoff-752-1m-w-20261223/tv-sq8-lean-write.json): fp16=true, sq8=true, mergeMode=INSERT | 32 | 0.980 | 1.74 | 3.32 | 0.02 | 0.04 | 0.04 | 15.0 | 189 | 2.7 | 7.0 | 2.9 | - | 2.68 | 5.24 | 0 of 21,425 | yes |
| tiervec `95f9ee32` | [`tv-sq8-lean-disk`](results/bakeoff-752-1m-n-20261222/tv-sq8-lean-disk-write.json): fp16=true, sq8=true, fp16 in a mapped file, mergeMode=INSERT | 32 | 0.982 | 1.66 | 4.01 | 0.02 | 0.05 | 0.05 | 15.2 | 162 | 4.9 | 7.0 | 1.4 | 1.7 | 2.68 | 5.20 | 0 of 21,425 | yes |
| tiervec `95f9ee32` | [`tv-sq8-lean`](results/bakeoff-752-1m-n-20261222/tv-sq8-lean-write.json): fp16=true, sq8=true, mergeMode=INSERT | 32 | 0.982 | 1.61 | 3.25 | 0.02 | 0.05 | 0.05 | 113.2 | 152 | 4.9 | 8.8 | 3.1 | - | 2.68 | 4.90 | 0 of 21,425 | yes |
| tiervec `ee3519cb` | [`tiervec-sq8`](results/bakeoff-752-1m-t-20261222/tiervec-sq8-write.json): fp16=true, sq8=true | 32 | 0.968 | 1.73 | 4.81 | 0.02 | 0.05 (due 2.27) | 0.06 (due 2.29) | 594.4 | 301 | 9.2 | 11.1 | 2.9 | - | 2.63 | 12.22 | 0 of 21,425 | yes |
| tiervec `ee3519cb` | [`tiervec-sq8-insert`](results/bakeoff-752-1m-t3-20261222/tiervec-sq8-insert-write.json): fp16=true, sq8=true, mergeMode=INSERT | 32 | 0.971 | 2.18 | 5.03 | 0.03 | 0.07 | 0.07 | 533.4 | 284 | 9.2 | 12.2 | 2.9 | - | 2.67 | 10.62 | 0 of 21,425 | yes |
| tiervec `311e2b57` | [`tiervec-sq8`](results/bakeoff-752-1m-20261222/tiervec-sq8-write.json): sq8=true, fp16=true | 32 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | stopped: it reached its 16 GB memory limit after 63 minutes (a merge fault, fixed in #772). Replaced by `bakeoff-752-1m-t-20261222/tiervec-sq8-write` |


**2 cores**

| Library | Run and settings | Links | Lowest recall@10 | Search p50 ms | Search p99 ms | Add p50 ms | Add p99 ms | Update p99 ms | Slowest op ms | Load s | Peak own GiB, load | Peak own GiB, stream | Own GiB, end | Mapped files GiB | Disk GiB | CPU s per 1,000 ops | New rows not found | Meets the limits |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| tiervec `ec5af9bb` | [`tv-sq8-lean`](results/bakeoff-752-1m-w2c-20261223/tv-sq8-lean-write.json): fp16=true, sq8=true, mergeMode=INSERT | 32 | 0.978 | 1.67 | 3.73 (due 5.21) | 0.01 | 0.03 (due 2.86) | 0.04 (due 2.86) | 100.2 | 301 | 2.7 | 7.0 | 2.9 | - | 2.67 | 5.08 | 0 of 21,425 | yes |
| vsag 1.1.0 | [`vsag-sq8-fp16`](results/bakeoff-752-1m-v-20261223/vsag-sq8-fp16-write.json): base=sq8, rerank=fp16 | 32 | 0.975 | 0.91 (due 5,601) | 1.17 (due 18,980) | 1.39 (due 5,407) | 13.4 (due 18,923) | 17.4 (due 18,996) | 30,040 | 413 | 3.2 | 3.2 | 3.2 | - | 2.33 | 5.41 | 4 of 2,140 | stopped: more than 30 s behind the stream after 60,080 of 600,000 operations. Replaced by `bakeoff-752-1m-v2-20261223/vsag-sq8-fp16-b16-write`. One delete per call made each later add slow (#795) |
| vsag 1.1.0 | [`vsag-sq8-fp16-b16`](results/bakeoff-752-1m-v2-20261223/vsag-sq8-fp16-b16-write.json): base=sq8, remove_batch=16, rerank=fp16 | 32 | 0.946 | 0.85 | 1.19 (due 22.4) | 1.40 | 15.6 (due 23.7) | 28.4 | 168.2 | 455 | 3.2 | 3.6 | 3.6 | - | 2.66 | 1.72 | 73 of 21,425 | no: lowest recall 0.946 |


### 8-bit codes, 32-bit recheck


**4 cores**

| Library | Run and settings | Links | Lowest recall@10 | Search p50 ms | Search p99 ms | Add p50 ms | Add p99 ms | Update p99 ms | Slowest op ms | Load s | Peak own GiB, load | Peak own GiB, stream | Own GiB, end | Mapped files GiB | Disk GiB | CPU s per 1,000 ops | New rows not found | Meets the limits |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| Qdrant (`qdrant-edge`) 0.10.0 | [`qdrant-sq8-m16-recheck`](results/bakeoff-752-1m-q4c-20261223/qdrant-sq8-m16-recheck-write.json) | 32 | 0.974 | 0.93 | 2.33 | 0.06 | 0.12 | 0.13 | 68.4 | 103 | 1.3 | 2.5 | 1.8 | 11.3 | 4.49 | 1.03 | 0 of 21,425 | yes |
| FAISS 1.16.1 | [`faiss-sq8-m16-recheck`](results/bakeoff-752-1m-f-20261223/faiss-sq8-m16-recheck-write.json): hnswsq, M=16, ef_construction=200, rerank_k=100 | 32 | 0.963 | 0.83 | 1.15 | 0.84 | 1.61 | 1.62 | 31.5 | 245 | 4.2 | 9.1 | 5.0 | - | 4.43 | 1.78 | 13 of 21,425 | yes |
| Lucene 10.6.1 | [`lucene-sq8`](results/bakeoff-752-1m-20261222/lucene-sq8-write.json): encoding=UNSIGNED_BYTE, format=sq | 32 | 0.943 | 3.35 | 6.33 | 0.79 | 1.27 | 1.41 | 2,255 | 152 | 10.2 | 10.3 | 10.3 | 5.8 | 4.35 | 2.75 | 0 of 21,425 | no: lowest recall 0.943, slowest operation 2.3 s |


**2 cores**

| Library | Run and settings | Links | Lowest recall@10 | Search p50 ms | Search p99 ms | Add p50 ms | Add p99 ms | Update p99 ms | Slowest op ms | Load s | Peak own GiB, load | Peak own GiB, stream | Own GiB, end | Mapped files GiB | Disk GiB | CPU s per 1,000 ops | New rows not found | Meets the limits |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| Qdrant (`qdrant-edge`) 0.10.0 | [`qdrant-sq8-m16-recheck`](results/bakeoff-752-1m-q-20261223/qdrant-sq8-m16-recheck-write.json) | 32 | 0.982 | 1.12 | 6.37 (due 8.48) | 0.07 | 0.11 | 0.12 | 76.1 | 198 | 1.3 | 2.5 | 1.7 | 11.4 | 4.48 | 1.03 | 0 of 21,425 | yes |
| Lance 15.0.0 | [`lance-sq8-m16-recheck`](results/bakeoff-752-1m-q-20261223/lance-sq8-m16-recheck-write.json) | 32 | 0.961 | 8.23 (due 4,260) | 140.0 (due 28,626) | 0.80 (due 4,454) | 16.8 (due 28,610) | 35.8 (due 28,598) | 30,024 | 272 | 5.1 | 7.7 | 7.6 | - | 3.83 | 9.97 | 0 of 1,095 | stopped: more than 30 s behind the stream after 30,695 of 600,000 operations |


### 32-bit floats only


**4 cores**

| Library | Run and settings | Links | Lowest recall@10 | Search p50 ms | Search p99 ms | Add p50 ms | Add p99 ms | Update p99 ms | Slowest op ms | Load s | Peak own GiB, load | Peak own GiB, stream | Own GiB, end | Mapped files GiB | Disk GiB | CPU s per 1,000 ops | New rows not found | Meets the limits |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| hnswlib 0.8.0+ | [`hnswlib-f32`](results/bakeoff-752-1m-20261222/hnswlib-f32-write.json) | 32 | 0.950 | 0.85 | 1.16 (due 2.72) | 1.21 | 7.28 (due 10.5) | 5.38 | 81.6 | 319 | 3.3 | 3.8 | 3.8 | - | 3.48 | 1.34 | 61 of 21,425 | yes |
| DiskANN3 0.64.0+main | [`diskann3-f32`](results/bakeoff-752-1m-20261222/diskann3-f32-write.json): L_build=100, R=64, alpha=1.2, repr=full | 64 | 0.956 | 1.06 | 1.46 | 1.38 | 2.23 | 4.47 | 11.2 | 353 | 4.5 | 4.3 | 4.3 | - | - | 1.63 | 0 of 21,425 | yes |
| FAISS 1.16.1 | [`faiss-hnswflat`](results/bakeoff-752-1m-20261222/faiss-hnswflat-write.json): hnswflat, M=32, ef_construction=200 | 64 | 0.973 | 0.86 | 1.27 | 1.17 | 2.11 | 2.10 | 31.4 | 422 | 5.5 | 8.3 | 4.2 | - | 3.97 | 2.72 | 4 of 21,425 | yes |
| usearch 2.26.6 | [`usearch-f32`](results/bakeoff-752-1m-20261222/usearch-f32-write.json) | 32 | 0.947 | 1.94 | 2.66 | 1.31 | 2.62 | 2.60 | 5.17 | 1,199 | 3.3 | 3.8 | 3.8 | - | 3.48 | 1.28 | 40 of 21,425 | no: lowest recall 0.947 |
| Lucene 10.6.1 | [`lucene-f32`](results/bakeoff-752-1m-20261222/lucene-f32-write.json): M=16, beam_width=100, format=hnsw | 32 | 0.953 | 1.74 | 4.58 | 0.81 | 1.32 | 1.48 | 1,865 | 172 | 10.2 | 10.3 | 10.3 | 5.8 | 3.83 | 2.42 | 0 of 21,425 | no: slowest operation 1.9 s |


**2 cores**

| Library | Run and settings | Links | Lowest recall@10 | Search p50 ms | Search p99 ms | Add p50 ms | Add p99 ms | Update p99 ms | Slowest op ms | Load s | Peak own GiB, load | Peak own GiB, stream | Own GiB, end | Mapped files GiB | Disk GiB | CPU s per 1,000 ops | New rows not found | Meets the limits |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| DiskANN3 0.64.0+main | [`diskann3-f32-r32`](results/bakeoff-752-1m-c-20261222/diskann3-f32-r32-write.json): L_build=200, R=32, alpha=1.2, repr=full | 32 | 0.953 | 1.01 | 1.38 | 1.91 | 2.71 | 3.53 | 39.7 | 824 | 4.3 | 4.1 | 4.1 | - | - | 1.86 | 1 of 21,425 | yes |
| FAISS 1.16.1 | [`faiss-ivfflat`](results/bakeoff-752-1m-20261222/faiss-ivfflat-write.json): ivfflat | - | 0.981 | 12.3 | 22.3 (due 42.9) | 0.59 | 0.88 (due 25.8) | 0.89 (due 25.9) | 204.0 | 110 | 4.1 | 4.9 | 4.9 | - | 3.37 | 2.50 | 0 of 21,425 | yes |
| FAISS 1.16.1 | [`faiss-hnswflat-m16`](results/bakeoff-752-1m-c-20261222/faiss-hnswflat-m16-write.json): hnswflat, M=16, ef_construction=200 | 32 | 0.960 | 0.90 | 1.25 | 0.94 | 1.73 | 1.73 | 33.1 | 499 | 5.4 | 8.0 | 4.1 | - | 3.85 | 2.14 | 18 of 21,425 | yes |
| JVector 4.1.0-rc.2 | [`jvector-f32`](results/bakeoff-752-1m-b-20261222/jvector-f32-write.json): repr=full | 32 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | stopped: ended by hand in the final cleanup, before a result was written. The cleanup needs the same memory as in the two JVector runs that ran out of it |


### 16-bit floats only


**2 cores**

| Library | Run and settings | Links | Lowest recall@10 | Search p50 ms | Search p99 ms | Add p50 ms | Add p99 ms | Update p99 ms | Slowest op ms | Load s | Peak own GiB, load | Peak own GiB, stream | Own GiB, end | Mapped files GiB | Disk GiB | CPU s per 1,000 ops | New rows not found | Meets the limits |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| NGT 2.9.3 | [`ngt-f16`](results/bakeoff-752-1m-v-20261223/ngt-f16-write.json): object=f16 | about 32 | 0.984 | 1.10 | 10.4 | 0.71 | 5.32 (due 7.00) | 6.24 (due 8.06) | 8,717 | 642 | 2.1 | 2.5 | 2.5 | - | 2.01 | 1.30 | 2 of 21,425 | no: slowest operation 8.7 s |
| SVS 0.5.1 | [`svs-f16`](results/bakeoff-752-1m-b-20261222/svs-f16-write.json): repr=f16, R=64, L_build=200 | 64 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | stopped: the load was not done after 90 minutes on 2 cores, and no result was written. The 3 build threads of SVS wait by spinning, and 84% of the CPU samples were in that wait. A repeat on 4 cores is queued |


### 4-bit codes, 16-bit recheck


**4 cores**

| Library | Run and settings | Links | Lowest recall@10 | Search p50 ms | Search p99 ms | Add p50 ms | Add p99 ms | Update p99 ms | Slowest op ms | Load s | Peak own GiB, load | Peak own GiB, stream | Own GiB, end | Mapped files GiB | Disk GiB | CPU s per 1,000 ops | New rows not found | Meets the limits |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| tiervec `95f9ee32` | [`tv-rabitq4-lean-disk`](results/bakeoff-752-1m-n-20261222/tv-rabitq4-lean-disk-write.json): codes=rabitq4, fp16=true, fp16 in a mapped file, mergeMode=INSERT | 32 | 0.969 | 1.29 | 7.73 | 0.02 | 0.04 | 0.04 | 18.8 | 287 | 4.2 | 5.8 | 0.8 | 1.8 | 2.27 | 6.84 | 0 of 21,425 | yes |
| tiervec `95f9ee32` | [`tv-rabitq4-lean`](results/bakeoff-752-1m-n-20261222/tv-rabitq4-lean-write.json): codes=rabitq4, fp16=true, mergeMode=INSERT | 32 | 0.964 | 1.35 | 8.15 | 0.02 | 0.04 | 0.04 | 23.3 | 302 | 4.2 | 7.6 | 2.5 | - | 2.27 | 6.94 | 0 of 21,425 | yes |
| tiervec `3f226d03` | [`tiervec-rabitq4-mapped`](results/bakeoff-752-1m-m-20261222/tiervec-rabitq4-mapped-write.json): codes=rabitq4, fp16=true, fp16 in a mapped file | 32 | 0.969 | 2.17 | 9.38 | 0.03 | 0.06 (due 1.76) | 0.07 (due 1.63) | 557.0 | 505 | 8.4 | 8.7 | 0.7 | 1.8 | 2.21 | 11.16 | 0 of 21,425 | yes |
| tiervec `ee3519cb` | [`tiervec-rabitq4-insert`](results/bakeoff-752-1m-t3-20261222/tiervec-rabitq4-insert-write.json): codes=rabitq4, fp16=true, mergeMode=INSERT | 32 | 0.969 | 2.01 | 13.3 | 0.03 | 0.06 (due 3.69) | 0.06 (due 3.56) | 555.4 | 621 | 8.5 | 10.5 | 2.5 | - | 2.26 | 9.80 | 0 of 21,425 | yes |
| tiervec `ee3519cb` | [`tiervec-rabitq4`](results/bakeoff-752-1m-t-20261222/tiervec-rabitq4-write.json): codes=rabitq4, fp16=true | 32 | 0.967 | 1.94 | 8.43 | 0.03 | 0.05 (due 1.11) | 0.05 | 573.0 | 419 | 8.5 | 11.0 | 2.4 | - | 2.22 | 10.90 | 0 of 21,425 | yes |


**2 cores**

| Library | Run and settings | Links | Lowest recall@10 | Search p50 ms | Search p99 ms | Add p50 ms | Add p99 ms | Update p99 ms | Slowest op ms | Load s | Peak own GiB, load | Peak own GiB, stream | Own GiB, end | Mapped files GiB | Disk GiB | CPU s per 1,000 ops | New rows not found | Meets the limits |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| ScaNN 1.4.2+ | [`scann-bf16`](results/bakeoff-752-1m-r2-20261223/scann-bf16-write.json): reorder=bfloat16 | - | 0.962 | 5.97 | 8.21 (due 24.1) | 0.81 | 0.99 (due 20.0) | 1.02 (due 24.3) | 105.9 | 483 | 6.1 | 2.3 | 2.3 | - | 2.12 | 1.73 | 5 of 21,425 | yes |
| DiskANN3 0.64.0+main | [`diskann3-sph4-r32`](results/bakeoff-752-1m-d-20261222/diskann3-sph4-r32-write.json): L_build=200, R=32, alpha=1.2, bits=4, repr=spherical, rerank=f16 | 32 | 0.963 | 0.75 (due 13,374) | 0.98 (due 29,759) | 8.02 (due 13,881) | 10.4 (due 29,716) | 10.9 (due 29,714) | 30,001 | 3,718 | 3.0 | 2.8 | 2.8 | - | - | 6.03 | 0 of 1,144 | stopped: more than 30 s behind the stream after 32,258 of 600,000 operations |


### 4-bit codes, 8-bit recheck


**2 cores**

| Library | Run and settings | Links | Lowest recall@10 | Search p50 ms | Search p99 ms | Add p50 ms | Add p99 ms | Update p99 ms | Slowest op ms | Load s | Peak own GiB, load | Peak own GiB, stream | Own GiB, end | Mapped files GiB | Disk GiB | CPU s per 1,000 ops | New rows not found | Meets the limits |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| ScaNN 1.4.2+ | [`scann-int8`](results/bakeoff-752-1m-r2-20261223/scann-int8-write.json): reorder=int8 | - | 0.949 | 23.7 (due 30.7) | 33.6 (due 154.0) | 0.71 (due 7.53) | 0.99 (due 127.5) | 1.03 (due 128.7) | 361.4 | 445 | 6.1 | 1.5 | 1.5 | - | 1.29 | 4.35 | 0 of 21,425 | no: lowest recall 0.949, search p99 154 ms |


### 4-bit PQ codes, 32-bit recheck


**2 cores**

| Library | Run and settings | Links | Lowest recall@10 | Search p50 ms | Search p99 ms | Add p50 ms | Add p99 ms | Update p99 ms | Slowest op ms | Load s | Peak own GiB, load | Peak own GiB, stream | Own GiB, end | Mapped files GiB | Disk GiB | CPU s per 1,000 ops | New rows not found | Meets the limits |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| FAISS 1.16.1 | [`faiss-ivfpqfs`](results/bakeoff-752-1m-20261222/faiss-ivfpqfs-write.json): ivfpqfs, rerank_k=400 | - | 0.814 | 1.77 | 2.32 | 0.61 | 0.80 | 3.42 | 138.7 | 117 | 3.5 | 3.7 | 3.7 | - | 3.46 | 1.84 | 7,968 of 21,425 | no: lowest recall 0.814 |


### 1-bit codes, 32-bit recheck


**4 cores**

| Library | Run and settings | Links | Lowest recall@10 | Search p50 ms | Search p99 ms | Add p50 ms | Add p99 ms | Update p99 ms | Slowest op ms | Load s | Peak own GiB, load | Peak own GiB, stream | Own GiB, end | Mapped files GiB | Disk GiB | CPU s per 1,000 ops | New rows not found | Meets the limits |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| FAISS 1.16.1 | [`faiss-ivfrabitqfs`](results/bakeoff-752-1m-20261222/faiss-ivfrabitqfs-write.json): ivfrabitqfs, rerank_k=400 | - | 0.899 | 2.82 | 3.39 | 0.70 | 0.83 | 3.49 | 43.9 | 83 | 3.5 | 3.8 | 3.8 | - | 3.47 | 2.08 | 2,754 of 21,425 | no: lowest recall 0.899 |


**2 cores**

| Library | Run and settings | Links | Lowest recall@10 | Search p50 ms | Search p99 ms | Add p50 ms | Add p99 ms | Update p99 ms | Slowest op ms | Load s | Peak own GiB, load | Peak own GiB, stream | Own GiB, end | Mapped files GiB | Disk GiB | CPU s per 1,000 ops | New rows not found | Meets the limits |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| Lucene 10.6.1 | [`lucene-bin1`](results/bakeoff-752-1m-20261222/lucene-bin1-write.json): encoding=SINGLE_BIT_QUERY_NIBBLE, format=sq | 32 | 0.927 | 2.29 | 5.44 | 0.88 | 1.48 | 2.02 | 184.7 | 267 | 10.2 | 10.3 | 10.3 | 4.1 | 4.07 | 2.49 | 0 of 21,425 | no: lowest recall 0.927 |


### PQ codes, 32-bit recheck


**2 cores**

| Library | Run and settings | Links | Lowest recall@10 | Search p50 ms | Search p99 ms | Add p50 ms | Add p99 ms | Update p99 ms | Slowest op ms | Load s | Peak own GiB, load | Peak own GiB, stream | Own GiB, end | Mapped files GiB | Disk GiB | CPU s per 1,000 ops | New rows not found | Meets the limits |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| JVector 4.1.0-rc.2 | [`jvector-pq96`](results/bakeoff-752-1m-b-20261222/jvector-pq96-write.json): repr=pq, pq_m=96 | 32 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | stopped: JVector ran out of its 10 GB Java heap in the final cleanup and then hung. A repeat with earlier cleanups is queued |


### 2-bit ASH codes, 32-bit recheck


**2 cores**

| Library | Run and settings | Links | Lowest recall@10 | Search p50 ms | Search p99 ms | Add p50 ms | Add p99 ms | Update p99 ms | Slowest op ms | Load s | Peak own GiB, load | Peak own GiB, stream | Own GiB, end | Mapped files GiB | Disk GiB | CPU s per 1,000 ops | New rows not found | Meets the limits |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| JVector 4.1.0-rc.2 | [`jvector-ash2`](results/bakeoff-752-1m-b-20261222/jvector-ash2-write.json): repr=ash, ash_dims=384, ash_bits=2 | 32 | - | - | - | - | - | - | - | - | - | - | - | - | - | - | - | stopped: JVector ran out of its 10 GB Java heap in the final cleanup |


## Aging at 100,000 vectors

The lowest recall is over 500 queries at each checkpoint. **Aged minus fresh** compares the recall at the end with a fresh index of the same rows (negative: the old index is worse).


### 8-bit codes only


**4 cores**

| Library | Run and settings | Links | Lowest recall@10 | Search p50 ms | Search p99 ms | Add p50 ms | Add p99 ms | Update p99 ms | Slowest op ms | Load s | Peak own GiB, load | Peak own GiB, stream | Own GiB, end | Mapped files GiB | Disk GiB | CPU s per 1,000 ops | New rows not found | Recall start | Recall end | Aged minus fresh | Renewals | Meets the limits |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| FAISS 1.16.1 | [`faiss-hnswsq8`](results/aging-752-100k-20261222/faiss-hnswsq8-aging.json): hnswsq, rerank_k=0 | 64 | 0.963 | 0.80 | 1.16 | 0.68 | 1.22 | 1.50 | 38.9 | 17 | 0.42 | 0.38 | 0.30 | - | 0.11 | 1.87 | 1 of 17,034 | 0.965 | 0.967 | -0.009 | 3.07 | yes |


**2 cores**

| Library | Run and settings | Links | Lowest recall@10 | Search p50 ms | Search p99 ms | Add p50 ms | Add p99 ms | Update p99 ms | Slowest op ms | Load s | Peak own GiB, load | Peak own GiB, stream | Own GiB, end | Mapped files GiB | Disk GiB | CPU s per 1,000 ops | New rows not found | Recall start | Recall end | Aged minus fresh | Renewals | Meets the limits |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| RaBitQ-Library 0.10.1 | [`rabitq8-m16`](results/aging-752-100k-r2-20261223/rabitq8-m16-aging.json): nbits=8 | 32 | 0.966 | 0.53 | 0.74 | 1.83 | 3.69 | 4.72 (due 8.30) | 67.2 | 41 | 0.55 | 1.02 | 0.22 | - | 0.10 | 3.77 | 17 of 17,034 | 0.969 | 0.972 | -0.009 | 3.07 | yes |
| tiervec `93b98205` | [`tv-sq8only-centered`](results/aging-752-100k-20261222/tv-sq8only-centered-aging.json): sq8=true, sq8Centered=true, sq8Only=true, mergeMode=INSERT | 32 | 0.966 | 1.54 | 3.08 (due 5.06) | 0.02 | 0.03 (due 1.93) | 0.04 (due 2.14) | 90.0 | 38 | 0.78 | 1.18 | 0.18 | - | 0.09 | 1.08 | 0 of 17,034 | 0.968 | 0.971 | -0.010 | 3.07 | yes |


### 8-bit codes, 16-bit recheck


**4 cores**

| Library | Run and settings | Links | Lowest recall@10 | Search p50 ms | Search p99 ms | Add p50 ms | Add p99 ms | Update p99 ms | Slowest op ms | Load s | Peak own GiB, load | Peak own GiB, stream | Own GiB, end | Mapped files GiB | Disk GiB | CPU s per 1,000 ops | New rows not found | Recall start | Recall end | Aged minus fresh | Renewals | Meets the limits |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| DiskANN3 0.64.0+main | [`diskann3-sq8-r32`](results/aging-752-100k-20261222/diskann3-sq8-r32-aging.json): L_build=200, R=32, alpha=1.2, bits=8, repr=scalar, rerank=f16 | 32 | 0.970 | 1.34 | 1.82 | 1.30 | 1.97 | 3.83 (due 11.0) | 118.6 | 33 | 0.64 | 0.43 | 0.43 | - | - | 1.21 | 0 of 17,034 | 0.979 | 0.977 | -0.009 | 3.07 | yes |
| tiervec `93b98205` | [`tv-sq8`](results/aging-752-100k-20261222/tv-sq8-aging.json): fp16=true, sq8=true, mergeMode=INSERT | 32 | 0.970 | 1.36 | 2.30 | 0.01 | 0.03 | 0.03 | 15.7 | 11 | 0.50 | 0.87 | 0.36 | - | 0.23 | 0.73 | 0 of 17,034 | 0.970 | 0.973 | -0.006 | 3.07 | yes |


### 32-bit floats only


**2 cores**

| Library | Run and settings | Links | Lowest recall@10 | Search p50 ms | Search p99 ms | Add p50 ms | Add p99 ms | Update p99 ms | Slowest op ms | Load s | Peak own GiB, load | Peak own GiB, stream | Own GiB, end | Mapped files GiB | Disk GiB | CPU s per 1,000 ops | New rows not found | Recall start | Recall end | Aged minus fresh | Renewals | Meets the limits |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| hnswlib 0.8.0+ | [`hnswlib-f32`](results/aging-752-100k-20261222/hnswlib-f32-aging.json) | 32 | 0.969 | 1.27 | 1.62 | 1.06 | 3.93 | 3.95 | 34.2 | 28 | 0.34 | 0.38 | 0.38 | - | 0.30 | 0.88 | 28 of 17,034 | 0.976 | 0.974 | -0.011 | 3.07 | yes |


### 16-bit floats only


**2 cores**

| Library | Run and settings | Links | Lowest recall@10 | Search p50 ms | Search p99 ms | Add p50 ms | Add p99 ms | Update p99 ms | Slowest op ms | Load s | Peak own GiB, load | Peak own GiB, stream | Own GiB, end | Mapped files GiB | Disk GiB | CPU s per 1,000 ops | New rows not found | Recall start | Recall end | Aged minus fresh | Renewals | Meets the limits |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| NGT 2.9.3 | [`ngt-f16`](results/aging-752-100k-v-20261223/ngt-f16-aging.json): object=f16 | about 32 | 0.954 | 1.05 | 3.22 | 0.43 | 2.26 | 4.11 | 224.4 | 30 | 0.23 | 0.27 | 0.27 | - | 0.18 | 0.76 | 3 of 17,034 | 0.979 | 0.959 | -0.022 | 3.07 | yes |


### 4-bit codes, 16-bit recheck


**2 cores**

| Library | Run and settings | Links | Lowest recall@10 | Search p50 ms | Search p99 ms | Add p50 ms | Add p99 ms | Update p99 ms | Slowest op ms | Load s | Peak own GiB, load | Peak own GiB, stream | Own GiB, end | Mapped files GiB | Disk GiB | CPU s per 1,000 ops | New rows not found | Recall start | Recall end | Aged minus fresh | Renewals | Meets the limits |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| tiervec `93b98205` | [`tv-rabitq4`](results/aging-752-100k-20261222/tv-rabitq4-aging.json): codes=rabitq4, fp16=true, mergeMode=INSERT | 32 | 0.970 | 1.40 | 2.32 | 0.02 | 0.05 | 0.05 | 18.3 | 32 | 0.44 | 0.80 | 0.37 | - | 0.21 | 1.46 | 0 of 17,034 | 0.970 | 0.976 | -0.003 | 3.07 | yes |
| ScaNN 1.4.2+ | [`scann-bf16`](results/aging-752-100k-r2-20261223/scann-bf16-aging.json): reorder=bfloat16 | - | 0.965 | 3.33 | 4.10 (due 75.6) | 0.24 | 0.34 (due 81.2) | 0.35 (due 83.5) | 555.6 | 11 | 0.80 | 1.17 | 1.16 | - | 0.18 | 1.08 | 0 of 17,034 | 0.967 | 0.968 | -0.007 | 3.07 | yes |
