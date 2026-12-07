# Earlier studies of the tier

The studies that came before this repository and led to it: the one-day experiment with a standalone Java vector index (flat, graph, tiered, IVF, a ladder of rungs against hnswlib and FAISS, a Rust smoke), the exact-scan against graph studies that decided where a small collection needs no graph, and two measurements of the code after it was imported. They were run in the benchmark harness of the [MMDBBench](https://github.com/humemai/mmdbbench) work, copied here, and are published as they stood: scripts, sources, rules written before the runs, and reports. They are records, not supported code, and the build does not compile them.

| Folder | What it is |
|---|---|
| [`own-vector-20261107/`](own-vector-20261107) | The experiment that the sources of this repository come from ([docs/STATUS.md](../../docs/STATUS.md)): `PREREGISTRATION.md` (the rules and thresholds, written before the runs), `RUNBOOK.md`, `CHANGELOG.md`, `RESULTS.md` (an index of reports), the sources under `src/` (flat, graph, tier, IVF, ladder, harness), and the scripts of the three-way, tier-merge, native-image, scan-below, and rerun studies. |
| [`exact-scan-microbench-20261106/`](exact-scan-microbench-20261106) | The microbenchmark of an exact scan in Java, with a numpy arm, on small collections. |
| [`exact-vs-graph-agent-memory-20261101/`](exact-vs-graph-agent-memory-20261101), [`exact-vs-graph-extension-20261107/`](exact-vs-graph-extension-20261107), [`exact-vs-graph-memory-profile-20261106/`](exact-vs-graph-memory-profile-20261106) | Exact scan against a graph index on agent-memory shapes (many small collections), its extension to 500 to 3,000 vectors, and the memory profile of the two. |
| [`tiervec-vkern-order-ab-20261112/`](tiervec-vkern-order-ab-20261112) | The timed A/B of the fixed lane-sum order of the graph kernels ([#104](https://github.com/humemai/tiervec/issues/104), [#105](https://github.com/humemai/tiervec/pull/105)). |
| [`tiervec-measure-20261112/`](tiervec-measure-20261112) | The recall and latency of the imported tier at 100,000 and 1,000,000 vectors on generated data, the runs behind [`results/106/synthetic`](../../results/106/synthetic). |

## Edits

I replaced the home directory in paths with `~`, and removed one unused import from `tiervec-measure-20261112/compare_h1m_h100k.py` so that pyflakes passes. A script that names a file of the private working notes (a decisions list, an open-items list, a queue) points to a file that is not published; the sentence stays as it was written.

## What is not here

- Raw run logs and outputs (about 80 MB for the experiment alone), datasets, jars, compiled classes.
- Drafts of posts to others that were never part of a result (an issue draft and two comment generators).
- The other studies of the same harness, which are about the ArcadeDB vector index and not about this library, and belong to the MMDBBench repository.
