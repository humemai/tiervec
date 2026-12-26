# Related work

Others have measured vector indexes under change, and this page says what they did and what is different here. It was written from web searches on 2026-12-25 and 2026-12-26. "Read" means that the relevant parts of the paper, the README, or the code were read; "abstract" means only the abstract.

## In short

- Most well-known benchmarks build an index once and then only search it.
- The work that does change the vectors mostly compares research algorithms, often at 10 million vectors or more, and rarely reports peak memory.
- None of the benchmarks below documents updates of a stored row (same id, new vector). They add and delete.
- I found no study that runs many published libraries through the same stream of adds, updates, and deletes at 768 dimensions with 100,000 and 1,000,000 vectors, and reports memory next to speed and recall. That is a statement about my search, not a proof that none exists.

## Benchmarks

| Work | What changes | Size and dimensions | What it compares | Different here | Source |
|---|---|---|---|---|---|
| [Big-ANN, NeurIPS 2023, streaming track](https://arxiv.org/abs/2409.17424) | Adds, deletes | 10M or more, 100 | A DiskANN baseline and four entries | Published libraries, 768 dimensions, updates, memory as a result and not only as a limit | Read |
| [ann-benchmarks](https://github.com/erikbern/ann-benchmarks) | Nothing | Many sets | Many libraries | The vectors change | Read |
| [VectorDBBench, streaming case](https://github.com/zilliztech/VectorDBBench) | Adds | Many sets | Mostly databases and services | Deletes and updates, libraries only | Read |
| [CANDY](https://arxiv.org/abs/2406.19651) | Adds | 60K to 5M, 100 to 4,208 | Algorithms in one framework. It splits the search time into the wait behind writes and the search itself, as this benchmark also does | Deletes and updates, published libraries, memory | Read |
| [CANDOR-Bench](https://github.com/CGCL-codes/CANDOR-Bench) (SIGMOD 2026, [doi](https://doi.org/10.1145/3786630)) | Adds, deletes | 79K to 100M, 100 to 768 | 19 algorithms, most of them research code, at 10,000 adds a second on one thread | Published libraries with their default build, updates of a stored row, peak memory, one recall target for all | The repository's documents, not the paper |
| [sweet-ANN comparison](https://arxiv.org/abs/2612.14076) | Nothing | Up to 1M, 768 | Several of the same libraries at equal recall | The vectors change | Abstract and some passages |
| [quiver](https://github.com/meryambn/quiver) | Adds, deletes | 100K, 25 and 128 | Four ways to delete, in its own HNSW | Many libraries, 768 dimensions, 1M | README |
| [VectorProof](https://github.com/gaurangp22/VectorProof) | Adds, deletes | 200K, 128 | USearch and FAISS | More libraries, 768 dimensions, 1M, memory | README |

## Research on indexes that change

| Work | Main point | Source |
|---|---|---|
| [FreshDiskANN](https://arxiv.org/abs/2105.09613) (2021) | Simple deletes make HNSW and NSG graphs lose recall round after round; its own rules keep recall stable | Read |
| [IP-DiskANN](https://arxiv.org/abs/2502.13826) (2025) | Repairs the graph at each delete, with no batch clean-up later. Its tests include Wikipedia vectors of 768 dimensions at 1M, the closest to the 1M test here | Read |
| [Streaming with compressed vectors](https://arxiv.org/abs/2402.02044) (2024) | Compressed vectors keep working while the data changes, in Intel SVS | Read in part |
| [Unreachable points in HNSW](https://arxiv.org/abs/2407.07871) (2024) | Replacing deleted rows in hnswlib many times leaves some rows that no search can find | Read |
| [How to evaluate deletes](https://arxiv.org/abs/2512.06200) (2025) | Compares marking, removing, and building again, all in HNSW | Read in part |
| [CleANN](https://arxiv.org/abs/2507.19802) (2025) | A sliding window with updates and searches at the same time | Read in part |
| [SPFresh](https://arxiv.org/abs/2410.14452) (2023) | Keeps a disk index of 100M to 1B vectors fresh by small local changes | Read |
| [Ada-IVF](https://arxiv.org/abs/2411.00970) (2024) | Keeps a cluster index (IVF) in shape while the data changes | Read in part |

## What this benchmark took from them

- **Equal recall.** Libraries are compared at the same recall target, not at the same search effort. The same effort means different things in different libraries.
- **Recall over time.** Recall is checked many times during the stream, because it can fall slowly.
- **The wait counts.** CANDY showed that a search can spend most of its time waiting for writes. The search time here has the wait in it, and the call alone stands beside it.
- **Clean-up counts.** The time and memory of a library's own clean-up or rebuild are part of the result.
- **An exact scan as the reference.** It shows where an index is worth having at all.

## What they do better

- They go to much larger sizes: 10 million to 1 billion vectors.
- Several use more than one data set. Here there is one: Wikipedia text with 768 dimensions.
- Several test clustered changes or many threads. Here each library has 2 threads.
