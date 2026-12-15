# Third-party code and ideas

Sources of jvector, Lucene HNSW and hnswlib (Apache-2.0 or MIT) may be read, and small pieces adapted with an attribution comment at the top of the file plus a line here. GPL or unlicensed code is never copied.

| Library or paper | Version | License | Used in | What |
|---|---|---|---|---|
| Malkov and Yashunin, HNSW (paper) | arXiv 1603.09320 | n/a (paper) | graph tier | multi-layer graph, level draw with mL = 1/ln(M), neighbor-selection heuristic, beam search per layer |
| Subramanya et al., DiskANN / Vamana (paper) | NeurIPS 2019 | n/a (paper) | graph tier | alpha robust prune; delete consolidation (repair of in-neighbors using the deleted node's out-neighbors) |
| jvector, Lucene HNSW, hnswlib | not read for the graph tier | Apache-2.0 / MIT | none | no code or structure copied so far; the graph tier was written from the papers. If a piece is adapted later, add a row here and an attribution comment in that file. |
| jvector (`io.github.jbellis:jvector`) | 4.1.0-rc.2 | Apache-2.0 | the benchmark harness only (`java/src/bench/jvector`, profile `bench` of `java/pom.xml`) | the comparison arm of [docs/BENCHMARKS.md](docs/BENCHMARKS.md) and of [the agent-memory benchmark](docs/AGENT-MEMORY-BENCHMARK.md#the-jvector-arm): the harness builds, searches, and updates a JVector graph through its public API. It is a dependency of the harness, not of the library, and no JVector code is copied. |
| Apache Lucene (`org.apache.lucene:lucene-core`) | 10.6.1 | Apache-2.0 | the benchmark only (`java/src/bench/lucene`, profile `bench` of `java/pom.xml`); its sources were read to write that arm | the comparison arm of [the agent-memory benchmark](docs/AGENT-MEMORY-BENCHMARK.md#the-lucene-arm): it drives an `IndexWriter` through the public API, with a codec built from Lucene's public vector format classes. It is a dependency of the benchmark, not of the library. No Lucene code is copied; one method of the arm restates the rule by which Lucene gives a segment a graph, to count those segments. |
| SQLite `vec1` (`ext/vec1/vec1.c`, SQLite 3.55.0, `VEC1_VERSION` 0.8) | 3.55.0 | public domain (the SQLite blessing in the file header) | the comparison harness only (`bench/vec1`), compiled into its binary, byte for byte as released (`bench/vec1/vec1/PIN` holds the SHA-256) | the comparison arm of [#502](https://github.com/humemai/tiervec/issues/502): the file is vendored so that `vec1` and tiervec run on one SQLite build. It is a dependency of the harness, not of the library. |
| Sivic and Zisserman, inverted file (paper) | ICCV 2003 | n/a (paper) | IVF index | inverted file over k-means centroids |
| Jegou, Douze and Schmid, product quantization, IVFADC (paper) | TPAMI 2011 | n/a (paper) | IVF index | the IVF part only; no product quantization or residual codes |
| Arthur and Vassilvitskii, k-means++ (paper) | SODA 2007 | n/a (paper) | IVF index | seeding of the Lloyd k-means iterations; no third-party source was read or adapted |
