# Third-party code and ideas

Sources of jvector, Lucene HNSW and hnswlib (Apache-2.0 or MIT) may be read, and small pieces adapted with an attribution comment at the top of the file plus a line here. GPL or unlicensed code is never copied.

| Library or paper | Version | License | Used in | What |
|---|---|---|---|---|
| Malkov and Yashunin, HNSW (paper) | arXiv 1603.09320 | n/a (paper) | graph tier | multi-layer graph, level draw with mL = 1/ln(M), neighbor-selection heuristic, beam search per layer |
| Subramanya et al., DiskANN / Vamana (paper) | NeurIPS 2019 | n/a (paper) | graph tier | alpha robust prune; delete consolidation (repair of in-neighbors using the deleted node's out-neighbors) |
| jvector, Lucene HNSW, hnswlib | not read for the graph tier | Apache-2.0 / MIT | none | no code or structure copied so far; the graph tier was written from the papers. If a piece is adapted later, add a row here and an attribution comment in that file. |
| jvector (`io.github.jbellis:jvector`) | 4.1.0-rc.2 | Apache-2.0 | the removed Java benchmark harness only (branch `java-final`) | the comparison arm of [docs/BENCHMARKS.md](docs/BENCHMARKS.md) and of [the agent-memory benchmark](docs/AGENT-MEMORY-BENCHMARK.md#the-jvector-arm): the harness builds, searches, and updates a JVector graph through its public API. It is a dependency of the harness, not of the library, and no JVector code is copied. |
| Apache Lucene (`org.apache.lucene:lucene-core`) | 10.6.1 | Apache-2.0 | the removed Java benchmark only (branch `java-final`); its sources were read to write that arm | the comparison arm of [the agent-memory benchmark](docs/AGENT-MEMORY-BENCHMARK.md#the-lucene-arm): it drives an `IndexWriter` through the public API, with a codec built from Lucene's public vector format classes. It is a dependency of the benchmark, not of the library. No Lucene code is copied; one method of the arm restates the rule by which Lucene gives a segment a graph, to count those segments. |
| SQLite `vec1` (`ext/vec1/vec1.c`, SQLite 3.55.0, `VEC1_VERSION` 0.8) | 3.55.0 | public domain (the SQLite blessing in the file header) | the comparison harness only (`bench/vec1`), compiled into its binary, byte for byte as released (`bench/vec1/vec1/PIN` holds the SHA-256) | the comparison arm of [#502](https://github.com/humemai/tiervec/issues/502): the file is vendored so that `vec1` and tiervec run on one SQLite build. It is a dependency of the harness, not of the library. |
| Sivic and Zisserman, inverted file (paper) | ICCV 2003 | n/a (paper) | IVF index | inverted file over k-means centroids |
| Jegou, Douze and Schmid, product quantization, IVFADC (paper) | TPAMI 2011 | n/a (paper) | IVF index | the IVF part only; no product quantization or residual codes |
| Arthur and Vassilvitskii, k-means++ (paper) | SODA 2007 | n/a (paper) | IVF index | seeding of the Lloyd k-means iterations; no third-party source was read or adapted |
| RaBitQ (Gao and Long, SIGMOD 2024, arXiv 2405.12497) and extended RaBitQ (Gao et al., SIGMOD 2025, arXiv 2409.09913), with `VectorDB-NTU/RaBitQ-Library` | library commit `68724b362c34fa9e27bab00708735a5195024845` | Apache-2.0 (the reference code `gaoj0017/RaBitQ` is Apache-2.0 too and was not read) | `rust/src/rabitq.rs` | codes of 1, 2 and 4 bits: the centred code of a rotated unit residual, the distance estimator with its factors and its error bound (epsilon 1.9), the 4-bit query of the 1-bit estimator, the event sweep for the magnitude scale of the extra bits. The library was read (`src/core/rabitq_impl.cpp`, `core/estimator.hpp`, `core/query.cpp`) and the code written again for tiervec, not copied: the rotation is a seeded sign, Walsh-Hadamard and permutation transform, a row has one B-bit code (not the base and extra split), and there is no FastScan layout yet. VectorChord (AGPL/ELv2) was not read or used. |
| DiskANN3 (`microsoft/DiskANN`, `diskann-inmem`) | commit `b5030451cabbba0bd66cc3f7155a0d99051317ce` | MIT | the bake-off adapter `research/752-core-bakeoff/adapters/diskann3-store` only | the shape of its accessors (the element wrapper of the prune view, the truncating append, the delete and prefetch settings) follows `diskann-inmem`; the crates it calls are dependencies fetched by cargo. Notice below |

## MIT notice of DiskANN

```
Copyright (c) Microsoft Corporation.

MIT License

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED *AS IS*, WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```
