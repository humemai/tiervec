# How far the sources of the 2026-11-30 research can be trusted

Research note, 2026-11-30, for [#255](https://github.com/humemai/tiervec/issues/255). **Recommendations only. The decisions are open.** It covers the [research of 2026-11-30](RESEARCH-2026-11-30.md), the [Rust ecosystem page](https://github.com/humemai/tiervec/blob/main/research/71-rust-pilot/ECOSYSTEM.md), and every source that [Related work](RELATED-WORK.md) cites. Facts were collected by script from GitHub, the package registries, and paper indexes. No third-party code was run, and the requests carried no name and no email address. The [flag rules](#flag-rules) were written and committed (`739fc71` on the pull request branch) before any figure was collected. The tables between markers are written by [`render.py`](https://github.com/humemai/tiervec/blob/main/research/255-credibility/render.py) from [`results/`](https://github.com/humemai/tiervec/blob/main/research/255-credibility/results) and [`judgements.json`](https://github.com/humemai/tiervec/blob/main/research/255-credibility/judgements.json); change those and not the tables.

<!-- table:fetched -->
Fetched 2026-11-30 02:23 UTC.
<!-- /table:fetched -->

## Answer

<!-- table:counts -->
| sources | weak or unusable | caution | no flag or solid | total |
|---|---|---|---|---|
| projects | 7 | 22 | 39 | 68 |
| papers | 20 | 21 | 12 | 53 |
<!-- /table:counts -->

- **The ranking of experiments survives; what the pages claim about the sources does not always.** Each ranked experiment is cheap to run here and settles its question on tiervec's own data, so it does not depend on a paper being right. What changes is how the pages describe the sources: several of the papers behind ranks 3, 4, 5, 6, and 8 are 2025 or 2026 preprints without a reproduction, and some have no code. The weakest are in the table below.
- **The biggest single weakness is the size of an agent's memory.** The conclusion that a memory per user is hundreds to a few thousand vectors rests on three benchmark datasets that their authors built or edited (Mem0's evaluation, LoCoMo, LongMemEval). No source read here measures a deployed memory. This drives the case for the exact path, one tier per collection, and the flat part as the first Rust port, so it is the assumption to confirm first.
- **Two sources have problems beyond the flags.** The TurboQuant paper (ICLR 2026) is disputed by the authors of RaBitQ and, separately, by the authors of EDEN, and no neutral settlement was found. The code link in the HNSW unreachable-points preprint returns 404.
- **The Rust ecosystem is thinner than "maintained" suggests.** USearch, DiskANN3, LanceDB, and Faiss have no flag. hnsw_rs, hannoy, and arroy rest on one or two main authors, turbovec and the Qdrant Edge crate are under a year old, and `sqlite-vec`, which the SQLite route depends on, has one main author and no commit since 2026-05-18.
- **The lost-row reports are three single voices** (Chroma, JVector, Qdrant), and one maintainer could not reproduce one of them. They justify counting lost rows, which is cheap, and nothing more.
- **Eight places in the pages were changed**, each marked "(changed 2026-11-30, credibility check)". They are listed under [Corrections](#corrections-made-to-the-pages).

<!-- table:weakest -->
| weak source | kind | flags | conclusions that rest on it |
|---|---|---|---|
| [Unreachable points in HNSW](https://arxiv.org/abs/2407.07871) | paper | `preprint`, `no-code` | T2, V4 |
| [Per-query recall](https://arxiv.org/abs/2611.07579) | paper | `preprint`, `too-new` | T2, T5 |
| [MERIT](https://arxiv.org/abs/2607.29173) | paper | `preprint`, `too-new` | T3 |
| [Repair schedules](https://arxiv.org/abs/2607.00728) | paper | `preprint`, `too-new` | T3 |
| [TANGO](https://arxiv.org/abs/2609.00548) | paper | `preprint`, `too-new` | T4 |
| [Chronos (TANGO code)](https://github.com/WeiJiuQi/Chronos) | project | `one-person`, `young`, `old-release` | T4 |
| [Temporal validity in retrieval memory](https://arxiv.org/abs/2606.26511) | paper | `preprint`, `no-code`, `too-new` | T4 |
| [CANDOR-Bench](https://github.com/DataSysResearch/CANDOR-Bench) | project | `no-licence`, `old-release` | T5 |
| [Low-bit codes and search decisions](https://arxiv.org/abs/2609.09854) | paper | `preprint`, `no-code`, `too-new` | T6 |
| [Merging HNSW graphs](https://arxiv.org/abs/2505.16064) | paper | `preprint`, `too-new` | T8 |
| [Recall-bounded staleness](https://arxiv.org/abs/2610.15130) | paper | `preprint`, `no-code`, `too-new` | T8 |
| [PrairieFire](https://arxiv.org/abs/2610.23232) | paper | `preprint`, `no-code`, `too-new` | T9 |
| [PostgreSQL-V 2.0](https://arxiv.org/abs/2608.15994) | paper | `preprint`, `too-new` | T10 |
| [RACORN](https://arxiv.org/abs/2607.00768) | paper | `preprint`, `too-new` | V9 |
| [Filtered ANN in databases](https://arxiv.org/abs/2602.11443) | paper | `preprint`, `too-new` | V9 |
| [sqlite-vec](https://github.com/asg017/sqlite-vec) | project | `one-person`, `quiet`, `backlog` | R1 |
| [vectorlite](https://github.com/1yefuwang1/vectorlite) | project | `one-person`, `old-release`, `little-use` | R6 |
<!-- /table:weakest -->

## Flag rules

These rules were written on 2026-11-30 and committed before any figure about any source was collected. The same rules apply to the matching check in `humemai/humemdb`. All ages are counted from 2026-11-30.

### Projects

| Flag | Raised when | Kind |
| --- | --- | --- |
| `archived` | the host marks the repository archived or read-only | hard |
| `dormant` | the last commit on the default branch is more than 365 days old | hard |
| `no-licence` | neither the host nor the registry names a licence, and no licence file is found | hard |
| `quiet` | the last commit is 181 to 365 days old | soft |
| `young` | the repository or its first registry release is less than 365 days old | soft |
| `old-release` | the last release is more than 365 days old, or there is no release at all | soft |
| `one-person` | fewer than 3 people have 5 or more commits, or the top person has 80% or more of the commits by people | soft |
| `little-use` | every readable registry count is under 1,000 downloads a month (crates.io: under 3,000 in 90 days) and no registry shows 10 or more dependent packages | soft |
| `backlog` | 50 or more issues are open, and more are open than closed | soft |
| `closed-source` | there is no public source to read | soft |
| `licence-terms` | the licence is not a permissive open source one (copyleft, source-available, custom) | note, matters only when a plan would depend on the project |

The grade is `weak` with any hard flag or three or more soft flags, `caution` with one or two soft flags, and `no flag` otherwise.

Stars are recorded and never raise or clear a flag. A value that cannot be read is `not measured`, which is neither a flag nor a pass. Download counts include CI and mirrors, so a high count clears nothing else. Bots and AI assistant accounts are not counted as people. Contributor counts are the host's contributor list, which counts only commits linked to an account.

### Papers

| Flag | Raised when |
| --- | --- |
| `retracted` | OpenAlex or the venue marks the paper retracted |
| `preprint` | no peer-reviewed venue is found in DBLP, OpenAlex, Semantic Scholar, the arXiv record, or the venue's own page |
| `light-review` | the venue is a workshop, demonstration, poster, or short paper track |
| `no-code` | no public code link is found in the paper's record or page, or by one search for the title |
| `few-citations` | published before 2025, with fewer than 5 citations for each full year since publication |
| `too-new` | published in 2025 or 2026, so a citation count says little |
| `not-reproduced` | the search finds no independent reproduction or re-measurement |

An independent reproduction is a work with no author in common that re-implements or re-measures the method and reports its own figures. A citation that repeats the original figure does not count.

| Grade | Rule |
| --- | --- |
| `unusable` | retracted |
| `weak` | preprint and not reproduced |
| `caution` | preprint that was reproduced, or reviewed and not reproduced with any of `light-review`, `no-code`, `few-citations`, `too-new` |
| `solid` | reviewed, and either reproduced or carrying none of those four flags |

`not-reproduced` is recorded on every paper. It does not lower the grade of a reviewed, cited paper with code, but every figure taken from such a paper is still the authors' own figure.

### Other web sources

| Source | Flag | What it can support |
| --- | --- | --- |
| official documentation or specification | none | what the thing does, not how well it does it |
| a figure in a vendor's or project's own README, blog, or documentation | `own-claim` | that the figure was claimed |
| a third-party blog, personal page, or forum answer | `single-voice` | that one person met or said a thing, not how common it is |
| issues or threads quoted as user demand | `single-voice` unless several unrelated people say it | that the need exists, not its size |

### When a flag touches a conclusion

A conclusion rests on a source when taking the source away would change or remove the conclusion. Four kinds of use are told apart.

| Use | What the plan takes from the source | Listed when the source is |
| --- | --- | --- |
| `depend` | code that would be linked, shipped, or run | anything but `no flag` or `solid` |
| `figure` | a number | `weak` or `unusable`, or the number is an `own-claim` |
| `design` | an idea that the project will test itself | `weak` or `unusable` |
| `absence` | "nothing does this" | always, because it rests on the search and not on one source |

A research note is corrected only where a flag changes what a reader should conclude, or where the collected data contradicts the note. Every such change is marked "(changed 2026-11-30, credibility check)".

## Results

### Projects

Every project that the three documents link to a repository, plus two Rust packages named without one (Qdrant Edge and the DiskANN3 crate, whose age is judged from the registry because their repositories are older than the packages).

<!-- table:weak-projects -->
| project | flags |
|---|---|
| [vectorlite](https://github.com/1yefuwang1/vectorlite) | `one-person`, `old-release`, `little-use` |
| [sqlite-vec](https://github.com/asg017/sqlite-vec) | `one-person`, `quiet`, `backlog` |
| [CANDOR-Bench](https://github.com/DataSysResearch/CANDOR-Bench) | `no-licence`, `old-release` |
| [instant-distance](https://github.com/djc/instant-distance) | `archived`, `one-person`, `old-release` |
| [faiss-rs](https://github.com/Enet4/faiss-rs) | `dormant`, `old-release` |
| [PostgreSQL-V](https://github.com/purduedb/PostgreSQL-V) | `no-licence`, `one-person`, `old-release` |
| [Chronos (TANGO code)](https://github.com/WeiJiuQi/Chronos) | `one-person`, `young`, `old-release` |
<!-- /table:weak-projects -->

How often each flag was raised:

<!-- table:flag-counts -->
| sources | flag | count |
|---|---|---|
| projects | `archived` | 1 |
| projects | `dormant` | 1 |
| projects | `no-licence` | 2 |
| projects | `quiet` | 1 |
| projects | `young` | 8 |
| projects | `old-release` | 8 |
| projects | `one-person` | 18 |
| projects | `little-use` | 3 |
| projects | `backlog` | 4 |
| projects | `closed-source` | 0 |
| papers | `retracted` | 0 |
| papers | `preprint` | 22 |
| papers | `light-review` | 1 |
| papers | `no-code` | 21 |
| papers | `few-citations` | 0 |
| papers | `too-new` | 34 |
| papers | `not-reproduced` | 51 |
<!-- /table:flag-counts -->

<details>
<summary>Every project, with grade and flags</summary>

<!-- table:projects-all -->
| project | grade | flags |
|---|---|---|
| [vectorlite](https://github.com/1yefuwang1/vectorlite) | weak | `one-person`, `old-release`, `little-use` |
| [sqlite-vec](https://github.com/asg017/sqlite-vec) | weak | `one-person`, `quiet`, `backlog` |
| [CANDOR-Bench](https://github.com/DataSysResearch/CANDOR-Bench) | weak | `no-licence`, `old-release` |
| [instant-distance](https://github.com/djc/instant-distance) | weak | `archived`, `one-person`, `old-release` |
| [faiss-rs](https://github.com/Enet4/faiss-rs) | weak | `dormant`, `old-release` |
| [PostgreSQL-V](https://github.com/purduedb/PostgreSQL-V) | weak | `no-licence`, `one-person`, `old-release` |
| [Chronos (TANGO code)](https://github.com/WeiJiuQi/Chronos) | weak | `one-person`, `young`, `old-release` |
| [zvec](https://github.com/alibaba/zvec) | caution | `young` |
| [NumKong](https://github.com/ashvardanian/NumKong) | caution | `one-person`, `young` |
| [fray](https://github.com/cmu-pasta/fray) | caution | `one-person` |
| [`qdrant-edge` (package)](https://crates.io/crates/qdrant-edge) | caution | `young` |
| [lethe (ForgetEval code)](https://github.com/deeplethe/lethe) | caution | `one-person`, `young` |
| [duckdb-vss](https://github.com/duckdb/duckdb-vss) | caution | `old-release` |
| [ScalableVectorSearch](https://github.com/intel/ScalableVectorSearch) | caution | `little-use` |
| [hnsw_rs](https://github.com/jean-pierreBoth/hnswlib-rs) | caution | `one-person` |
| [arroy](https://github.com/meilisearch/arroy) | caution | `one-person` |
| [napi-rs](https://github.com/napi-rs/napi-rs) | caution | `one-person` |
| [hnswlib](https://github.com/nmslib/hnswlib) | caution | `backlog` |
| [hannoy](https://github.com/nnethercott/hannoy) | caution | `one-person` |
| [cuvs](https://github.com/NVIDIA/cuvs) | caution | `backlog`, `little-use` |
| [openclaw](https://github.com/openclaw/openclaw) | caution | `young` |
| [pgvector](https://github.com/pgvector/pgvector) | caution | `one-person` |
| [rkyv](https://github.com/rkyv/rkyv) | caution | `one-person` |
| [miri](https://github.com/rust-lang/miri) | caution | `old-release` |
| [turbovec](https://github.com/RyanCodrai/turbovec) | caution | `one-person`, `young` |
| [pulp](https://github.com/sarah-quinones/pulp) | caution | `one-person` |
| [loom](https://github.com/tokio-rs/loom) | caution | `backlog` |
| [RaBitQ-Library](https://github.com/VectorDB-NTU/RaBitQ-Library) | caution | `one-person` |
| [zvec-java](https://github.com/zvec-ai/zvec-java) | caution | `one-person`, `young` |
| [lucene](https://github.com/apache/lucene) | no flag | - |
| [arcadedb](https://github.com/ArcadeData/arcadedb) | no flag | - |
| [shuttle](https://github.com/awslabs/shuttle) | no flag | - |
| [chroma](https://github.com/chroma-core/chroma) | no flag | - |
| [ClickHouse](https://github.com/ClickHouse/ClickHouse) | no flag | - |
| [`diskann` (package)](https://crates.io/crates/diskann) | no flag | - |
| [JVector](https://github.com/datastax/jvector) | no flag | - |
| [duckdb](https://github.com/duckdb/duckdb) | no flag | - |
| [faiss](https://github.com/facebookresearch/faiss) | no flag | - |
| [big-ann-benchmarks](https://github.com/harsha-simhadri/big-ann-benchmarks) | no flag | - |
| [ladybug](https://github.com/LadybugDB/ladybug) | no flag | - |
| [lance](https://github.com/lance-format/lance) | no flag | - |
| [lancedb](https://github.com/lancedb/lancedb) | no flag | - |
| [langgraph](https://github.com/langchain-ai/langgraph) | no flag | - |
| [fearless_simd](https://github.com/linebender/fearless_simd) | no flag | - |
| [wide](https://github.com/Lokathor/wide) | no flag | - |
| [meilisearch](https://github.com/meilisearch/meilisearch) | no flag | - |
| [mem0](https://github.com/mem0ai/mem0) | no flag | - |
| [DiskANN (DiskANN3)](https://github.com/microsoft/DiskANN) | no flag | - |
| [milvus](https://github.com/milvus-io/milvus) | no flag | - |
| [cbindgen](https://github.com/mozilla/cbindgen) | no flag | - |
| [uniffi-rs](https://github.com/mozilla/uniffi-rs) | no flag | - |
| [jdk](https://github.com/openjdk/jdk) | no flag | - |
| [maturin](https://github.com/PyO3/maturin) | no flag | - |
| [pyo3](https://github.com/PyO3/pyo3) | no flag | - |
| [qdrant](https://github.com/qdrant/qdrant) | no flag | - |
| [memmap2-rs](https://github.com/RazrFalcon/memmap2-rs) | no flag | - |
| [rust](https://github.com/rust-lang/rust) | no flag | - |
| [vector-store](https://github.com/scylladb/vector-store) | no flag | - |
| [voyager](https://github.com/spotify/voyager) | no flag | - |
| [sqlite-vector](https://github.com/sqliteai/sqlite-vector) | no flag | - |
| [surrealdb](https://github.com/surrealdb/surrealdb) | no flag | - |
| [pgvectorscale](https://github.com/timescale/pgvectorscale) | no flag | - |
| [turmoil](https://github.com/tokio-rs/turmoil) | no flag | - |
| [cognee](https://github.com/topoteretes/cognee) | no flag | - |
| [turso](https://github.com/tursodatabase/turso) | no flag | - |
| [USearch](https://github.com/unum-cloud/USearch) | no flag | - |
| [wasm-bindgen](https://github.com/wasm-bindgen/wasm-bindgen) | no flag | - |
| [weaviate](https://github.com/weaviate/weaviate) | no flag | - |
<!-- /table:projects-all -->

</details>

<details>
<summary>The facts behind the flags, for every project</summary>

The columns follow the rules: last commit on the default branch, last release (a GitHub release, a version tag, or a registry upload, whichever is newest), people with 5 or more commits, the top person's share of commits by people, open and closed issues, licence, downloads, and dependent packages. Stars are shown and used nowhere.

<!-- table:project-facts -->
| project | grade | created | last commit | last release | people with 5+ commits / top share | issues open / closed | licence | downloads: PyPI month / npm month / crates 90 days | dependents: npm / crates | stars |
|---|---|---|---|---|---|---|---|---|---|---|
| [vectorlite](https://github.com/1yefuwang1/vectorlite) | weak | 2023-10-07 | 2026-11-25 | 2024-08-19 | 1 / 99% | 17 / 3 | Apache-2.0 | 992 / - / - | - / - | 360 |
| [sqlite-vec](https://github.com/asg017/sqlite-vec) | weak | 2024-04-20 | 2026-05-18 | 2026-05-18 | 2 / 95% | 168 / 63 | Apache-2.0 | 7.4M / 7.6M / 1.8M | 1.1k / 152 | 8.3k |
| [CANDOR-Bench](https://github.com/DataSysResearch/CANDOR-Bench) | weak | 2025-07-18 | 2026-09-03 | 2025-11-25 | 5 / 40% | 7 / 7 | none | - / - / - | - / - | 7 |
| [instant-distance](https://github.com/djc/instant-distance) | weak | 2020-12-14 | 2026-07-21 | 2024-07-24 | 2 / 95% | 2 / 5 | Apache-2.0 | - / - / 308k | - / 42 | 343 |
| [faiss-rs](https://github.com/Enet4/faiss-rs) | weak | 2018-01-27 | 2025-11-15 | 2025-11-15 | 6 / 67% | 16 / 29 | Apache-2.0 | - / - / 67k | - / 5 | 251 |
| [PostgreSQL-V](https://github.com/purduedb/PostgreSQL-V) | weak | 2025-07-18 | 2026-10-17 | none | 1 / 94% | 0 / 1 | none | - / - / - | - / - | 27 |
| [Chronos (TANGO code)](https://github.com/WeiJiuQi/Chronos) | weak | 2026-08-06 | 2026-11-23 | none | 0 / 100% | 0 / 0 | Apache-2.0 | - / - / - | - / - | 2 |
| [zvec](https://github.com/alibaba/zvec) | caution | 2025-12-05 | 2026-11-27 | 2026-11-13 | 11 / 17% | 45 / 158 | Apache-2.0 | 34k / 39k / 18k | 22 / 0 | 16k |
| [NumKong](https://github.com/ashvardanian/NumKong) | caution | 2023-03-14 | 2026-11-10 | 2026-11-01 | 6 / 97% | 28 / 160 | Apache-2.0 | 749k / - / 356k | - / 3 | 1.9k |
| [fray](https://github.com/cmu-pasta/fray) | caution | 2024-02-23 | 2026-11-29 | 2026-11-29 | 2 / 96% | 16 / 62 | Apache-2.0 | - / - / - | - / - | 500 |
| [`qdrant-edge` (package)](https://crates.io/crates/qdrant-edge) | caution | 2025-12-16 | ? | 2026-10-22 | ? / ? | ? / ? | Apache-2.0 | 32k / - / 22k | - / 3 | ? |
| [lethe (ForgetEval code)](https://github.com/deeplethe/lethe) | caution | 2026-05-12 | 2026-06-16 | 2026-05-13 | 1 / 100% | 1 / 0 | MIT | - / - / - | - / - | 21 |
| [duckdb-vss](https://github.com/duckdb/duckdb-vss) | caution | 2024-01-12 | 2026-11-25 | none | 8 / 61% | 15 / 15 | MIT | - / - / - | - / - | 272 |
| [ScalableVectorSearch](https://github.com/intel/ScalableVectorSearch) | caution | 2023-05-19 | 2026-11-25 | 2026-11-03 | 10 / 18% | 38 / 28 | Apache-2.0 | 496 / - / - | - / - | 242 |
| [hnsw_rs](https://github.com/jean-pierreBoth/hnswlib-rs) | caution | 2020-04-18 | 2026-11-06 | 2026-10-09 | 3 / 88% | 6 / 16 | Apache-2.0 OR MIT | - / - / 643k | - / 94 | 258 |
| [arroy](https://github.com/meilisearch/arroy) | caution | 2023-11-09 | 2026-11-10 | 2026-10-22 | 2 / 60% | 29 / 40 | MIT | - / - / 77k | - / 8 | 315 |
| [napi-rs](https://github.com/napi-rs/napi-rs) | caution | 2018-04-28 | 2026-11-29 | 2026-11-24 | 20 / 82% | 242 / 653 | MIT | - / - / 18.3M | - / 276 | 8.1k |
| [hnswlib](https://github.com/nmslib/hnswlib) | caution | 2017-07-06 | 2026-09-14 | 2026-09-14 | 15 / 50% | 243 / 168 | Apache-2.0 | 666k / - / - | - / - | 5.4k |
| [hannoy](https://github.com/nnethercott/hannoy) | caution | 2025-06-15 | 2026-11-12 | 2026-10-22 | 2 / 48% | 2 / 27 | MIT | 160 / - / 647k | - / 1 | 89 |
| [cuvs](https://github.com/NVIDIA/cuvs) | caution | 2023-11-20 | 2026-11-24 | 2026-11-10 | 48 / 15% | 615 / 370 | Apache-2.0 | - / - / 1.2k | - / 1 | 909 |
| [openclaw](https://github.com/openclaw/openclaw) | caution | 2025-11-24 | 2026-11-30 | 2026-11-29 | 377 / 58% | 5449 / 61116 | MIT | - / 12.7M / - | 133 / - | 395k |
| [pgvector](https://github.com/pgvector/pgvector) | caution | 2021-04-20 | 2026-11-29 | 2026-10-09 | 3 / 98% | 12 / 862 | PostgreSQL | 42.2M / - / - | - / - | 24k |
| [rkyv](https://github.com/rkyv/rkyv) | caution | 2020-11-05 | 2026-09-25 | 2026-08-05 | 5 / 85% | 70 / 431 | MIT | - / - / 42.4M | - / 844 | 4.4k |
| [miri](https://github.com/rust-lang/miri) | caution | 2015-11-12 | 2026-11-29 | none | 135 / 36% | 168 / 1156 | Apache-2.0 | - / - / - | - / - | 6.8k |
| [turbovec](https://github.com/RyanCodrai/turbovec) | caution | 2026-03-26 | 2026-10-06 | 2026-10-06 | 1 / 98% | 24 / 260 | MIT | 39k / - / 62k | - / 11 | 18k |
| [pulp](https://github.com/sarah-quinones/pulp) | caution | 2022-10-07 | 2026-09-08 | 2026-06-20 | 2 / 81% | 5 / 7 | MIT | - / - / 20.3M | - / 96 | 377 |
| [loom](https://github.com/tokio-rs/loom) | caution | 2018-12-15 | 2026-11-08 | 2026-11-08 | 6 / 39% | 98 / 62 | MIT | - / - / 22.3M | - / 750 | 2.9k |
| [RaBitQ-Library](https://github.com/VectorDB-NTU/RaBitQ-Library) | caution | 2025-06-04 | 2026-11-27 | 2026-11-23 | 6 / 85% | 3 / 38 | Apache-2.0 | - / - / - | - / - | 297 |
| [zvec-java](https://github.com/zvec-ai/zvec-java) | caution | 2026-05-19 | 2026-11-16 | 2026-10-21 | 1 / 100% | 0 / 0 | Apache-2.0 | - / - / - | - / - | 9 |
| [lucene](https://github.com/apache/lucene) | no flag | 2021-02-23 | 2026-11-27 | 2026-10-30 | 141 / 12% | 2316 / 9670 | Apache-2.0 | - / - / - | - / - | 3.6k |
| [arcadedb](https://github.com/ArcadeData/arcadedb) | no flag | 2021-08-16 | 2026-11-29 | 2026-11-04 | 15 / 74% | 304 / 6328 | Apache-2.0 | - / - / - | - / - | 1.3k |
| [shuttle](https://github.com/awslabs/shuttle) | no flag | 2021-03-01 | 2026-11-28 | 2026-11-05 | 6 / 43% | 44 / 20 | Apache-2.0 | - / - / 2.9M | - / 127 | 1.1k |
| [chroma](https://github.com/chroma-core/chroma) | no flag | 2022-10-05 | 2026-11-28 | 2026-10-22 | 34 / 15% | 386 / 1352 | Apache-2.0 | 7.8M / 1.2M / - | 212 / - | 30k |
| [ClickHouse](https://github.com/ClickHouse/ClickHouse) | no flag | 2016-06-02 | 2026-11-30 | 2026-11-29 | 307 / 27% | 6389 / 28392 | Apache-2.0 | - / - / - | - / - | 51k |
| [`diskann` (package)](https://crates.io/crates/diskann) | no flag | 2025-08-03 | ? | 2026-11-12 | ? / ? | ? / ? | MIT | - / - / 466k | - / 8 | ? |
| [JVector](https://github.com/datastax/jvector) | no flag | 2023-08-25 | 2026-11-29 | 2026-11-23 | 14 / 43% | 31 / 197 | Apache-2.0 | - / - / - | - / - | 1.8k |
| [duckdb](https://github.com/duckdb/duckdb) | no flag | 2018-06-26 | 2026-11-29 | 2026-11-24 | 304 / 32% | 735 / 7613 | MIT | 89.9M / 16.0M / - | 348 / - | 44k |
| [faiss](https://github.com/facebookresearch/faiss) | no flag | 2017-02-07 | 2026-11-25 | 2026-11-10 | 46 / 19% | 251 / 2595 | MIT | 12.6M / - / - | - / - | 42k |
| [big-ann-benchmarks](https://github.com/harsha-simhadri/big-ann-benchmarks) | no flag | 2021-06-18 | 2026-10-30 | 2026-03-31 | 12 / 25% | 30 / 53 | MIT | - / - / - | - / - | 453 |
| [ladybug](https://github.com/LadybugDB/ladybug) | no flag | 2025-10-07 | 2026-11-29 | 2026-11-29 | 51 / 18% | 155 / 502 | MIT | 479k / 282k / 811k | 30 / 19 | 2.0k |
| [lance](https://github.com/lance-format/lance) | no flag | 2022-07-07 | 2026-11-29 | 2026-11-27 | 92 / 12% | 811 / 2512 | Apache-2.0 | 3.6M / - / 3.0M | - / 28 | 7.4k |
| [lancedb](https://github.com/lancedb/lancedb) | no flag | 2023-02-28 | 2026-11-28 | 2026-11-27 | 47 / 12% | 487 / 1154 | Apache-2.0 | 6.0M / 2.2M / 1.6M | 464 / 107 | 12k |
| [langgraph](https://github.com/langchain-ai/langgraph) | no flag | 2023-08-09 | 2026-11-25 | 2026-11-25 | 53 / 16% | 378 / 1442 | MIT | 59.2M / - / - | - / - | 46k |
| [fearless_simd](https://github.com/linebender/fearless_simd) | no flag | 2018-10-14 | 2026-11-24 | 2026-11-24 | 10 / 34% | 27 / 70 | Apache-2.0 | - / - / 17.5M | - / 119 | 726 |
| [wide](https://github.com/Lokathor/wide) | no flag | 2019-09-21 | 2026-11-02 | 2026-09-14 | 7 / 59% | 15 / 114 | Apache-2.0 | - / - / 35.6M | - / 418 | 562 |
| [meilisearch](https://github.com/meilisearch/meilisearch) | no flag | 2018-04-23 | 2026-11-26 | 2026-11-26 | 77 / 33% | 259 / 2252 | MIT and BUSL-1.1 | - / - / - | - / - | 60k |
| [mem0](https://github.com/mem0ai/mem0) | no flag | 2023-06-20 | 2026-11-27 | 2026-09-25 | 47 / 17% | 551 / 1894 | Apache-2.0 | 2.2M / 1.0M / - | 69 / - | 70k |
| [DiskANN (DiskANN3)](https://github.com/microsoft/DiskANN) | no flag | 2020-06-18 | 2026-11-27 | 2026-11-12 | 14 / 42% | 95 / 388 | MIT | - / - / 466k | - / 8 | 2.0k |
| [milvus](https://github.com/milvus-io/milvus) | no flag | 2019-09-16 | 2026-11-30 | 2026-11-27 | 116 / 7% | 1055 / 16640 | Apache-2.0 | 3.3M / - / - | - / - | 47k |
| [cbindgen](https://github.com/mozilla/cbindgen) | no flag | 2017-04-12 | 2026-08-22 | 2026-06-10 | 31 / 29% | 232 / 417 | MPL-2.0 | - / - / 21.3M | - / 485 | 3.0k |
| [uniffi-rs](https://github.com/mozilla/uniffi-rs) | no flag | 2020-06-10 | 2026-11-25 | 2026-11-25 | 35 / 30% | 283 / 1288 | MPL-2.0 | - / - / 7.6M | - / 278 | 5.2k |
| [jdk](https://github.com/openjdk/jdk) | no flag | 2018-09-17 | 2026-11-28 | 2026-11-26 | 195 / 3% | 0 / 0 | GPL-2.0 | - / - / - | - / - | 24k |
| [maturin](https://github.com/PyO3/maturin) | no flag | 2018-07-21 | 2026-11-26 | 2026-10-29 | 24 / 64% | 36 / 867 | Apache-2.0 | 20.7M / - / 116k | - / 1 | 5.9k |
| [pyo3](https://github.com/PyO3/pyo3) | no flag | 2017-05-13 | 2026-11-29 | 2026-10-14 | 68 / 34% | 298 / 1500 | Apache-2.0 | - / - / 78.0M | - / 2.4k | 16k |
| [qdrant](https://github.com/qdrant/qdrant) | no flag | 2020-05-30 | 2026-11-16 | 2026-11-16 | 25 / 25% | 522 / 1673 | Apache-2.0 | 16.4M / - / - | - / - | 36k |
| [memmap2-rs](https://github.com/RazrFalcon/memmap2-rs) | no flag | 2019-08-10 | 2026-11-26 | 2026-10-21 | 7 / 29% | 14 / 64 | Apache-2.0 | - / - / 129.3M | - / 2.8k | 668 |
| [rust](https://github.com/rust-lang/rust) | no flag | 2010-06-16 | 2026-11-29 | 2026-11-27 | 437 / 5% | 11167 / 53697 | Apache-2.0 | - / - / - | - / - | 123k |
| [vector-store](https://github.com/scylladb/vector-store) | no flag | 2025-01-14 | 2026-11-27 | 2026-11-19 | 11 / 51% | 0 / 73 | ScyllaDB source-available licence | - / - / - | - / - | 35 |
| [voyager](https://github.com/spotify/voyager) | no flag | 2023-04-13 | 2026-11-16 | 2026-11-17 | 4 / 52% | 12 / 35 | Apache-2.0 | 107k / - / - | - / - | 1.6k |
| [sqlite-vector](https://github.com/sqliteai/sqlite-vector) | no flag | 2025-04-07 | 2026-11-01 | 2026-11-01 | 4 / 47% | 3 / 32 | Apache-2.0 | 14k / 10k / - | 5 / - | 1.2k |
| [surrealdb](https://github.com/surrealdb/surrealdb) | no flag | 2021-12-09 | 2026-11-17 | 2026-11-09 | 27 / 46% | 355 / 2416 | BSL-1.1 | 155k / 274k / 621k | 93 / 184 | 33k |
| [pgvectorscale](https://github.com/timescale/pgvectorscale) | no flag | 2023-07-01 | 2026-10-14 | 2026-09-04 | 5 / 67% | 10 / 99 | PostgreSQL | - / - / - | - / - | 3.2k |
| [turmoil](https://github.com/tokio-rs/turmoil) | no flag | 2022-08-03 | 2026-11-27 | 2026-10-19 | 10 / 41% | 5 / 58 | MIT | - / - / 879k | - / 32 | 1.3k |
| [cognee](https://github.com/topoteretes/cognee) | no flag | 2023-08-16 | 2026-11-28 | 2026-11-28 | 67 / 28% | 757 / 1030 | Apache-2.0 | 210k / - / - | - / - | 34k |
| [turso](https://github.com/tursodatabase/turso) | no flag | 2023-08-26 | 2026-11-29 | 2026-11-20 | 134 / 23% | 1553 / 2797 | MIT | 37k / 497k / 1.0M | 48 / 113 | 25k |
| [USearch](https://github.com/unum-cloud/USearch) | no flag | 2023-02-22 | 2026-11-10 | 2026-10-25 | 19 / 79% | 24 / 266 | Apache-2.0 | 859k / 280k / 847k | 23 / 74 | 4.4k |
| [wasm-bindgen](https://github.com/wasm-bindgen/wasm-bindgen) | no flag | 2017-12-18 | 2026-11-27 | 2026-11-20 | 69 / 37% | 470 / 1840 | Apache-2.0 | - / - / 195.0M | - / 6.4k | 9.2k |
| [weaviate](https://github.com/weaviate/weaviate) | no flag | 2016-03-30 | 2026-11-27 | 2026-11-26 | 62 / 21% | 517 / 2437 | BSD-3-Clause and Weaviate License | 5.2M / - / - | - / - | 17k |
<!-- /table:project-facts -->

</details>

<details>
<summary>Registry packages that were left out or missing</summary>

A package counts for a project only if its registry entry links back to the repository, or the repository's README has an install line for it. A package with status 404 is not published.

<!-- table:packages -->
| package | project | treatment |
|---|---|---|
| crates:instant-distance | djc/instant-distance | counted: the project's README names it in an install line |
| crates:zvec-rust | alibaba/zvec | counted: the project's README names it in an install line |
| npm:@zvec/zvec | alibaba/zvec | counted: the project's README names it in an install line |
| npm:chromadb | chroma-core/chroma | counted: the project's README names it in an install line |
| pypi:diskannpy | microsoft/diskann | left out: its registry entry does not link back and the README has no install line for it |
| pypi:hnswlib | nmslib/hnswlib | counted: the project's README names it in an install line |
| pypi:instant-distance | djc/instant-distance | left out: its registry entry does not link back and the README has no install line for it |
| pypi:lethe-memory | deeplethe/lethe | left out: its registry entry does not link back and the README has no install line for it |
| pypi:mem0ai | mem0ai/mem0 | counted: the project's README names it in an install line |
| pypi:pylance | lance-format/lance | counted: the project's README names it in an install line |
| pypi:pymilvus | milvus-io/milvus | counted: the project's README names it in an install line |
| pypi:sqlite-vec | asg017/sqlite-vec | counted: the project's README names it in an install line |
<!-- /table:packages -->

</details>

### Papers

Weak papers (preprints that nobody has been found to reproduce). The grade of every paper is in the next table.

<!-- table:papers-weak -->
| paper | flags besides `not-reproduced` |
|---|---|
| [MemGPT](https://arxiv.org/abs/2310.08560) | `preprint` |
| [Curator](https://arxiv.org/abs/2401.07119) | `preprint` |
| [Unreachable points in HNSW](https://arxiv.org/abs/2407.07871) | `preprint`, `no-code` |
| [Zep](https://arxiv.org/abs/2501.13956) | `preprint`, `too-new` |
| [Merging HNSW graphs](https://arxiv.org/abs/2505.16064) | `preprint`, `too-new` |
| [LSM-Vec](https://arxiv.org/abs/2505.17152) | `preprint`, `no-code`, `too-new` |
| [Bugs in vector databases](https://arxiv.org/abs/2506.02617) | `preprint`, `no-code`, `too-new` |
| [Quantization under streaming updates](https://arxiv.org/abs/2512.18335) | `preprint`, `no-code`, `too-new` |
| [Filtered ANN in databases](https://arxiv.org/abs/2602.11443) | `preprint`, `too-new` |
| [ForgetEval](https://arxiv.org/abs/2606.15903) | `preprint`, `too-new` |
| [Temporal validity in retrieval memory](https://arxiv.org/abs/2606.26511) | `preprint`, `no-code`, `too-new` |
| [Repair schedules](https://arxiv.org/abs/2607.00728) | `preprint`, `too-new` |
| [RACORN](https://arxiv.org/abs/2607.00768) | `preprint`, `too-new` |
| [MERIT](https://arxiv.org/abs/2607.29173) | `preprint`, `too-new` |
| [PostgreSQL-V 2.0](https://arxiv.org/abs/2608.15994) | `preprint`, `too-new` |
| [TANGO](https://arxiv.org/abs/2609.00548) | `preprint`, `too-new` |
| [Low-bit codes and search decisions](https://arxiv.org/abs/2609.09854) | `preprint`, `no-code`, `too-new` |
| [Recall-bounded staleness](https://arxiv.org/abs/2610.15130) | `preprint`, `no-code`, `too-new` |
| [PrairieFire](https://arxiv.org/abs/2610.23232) | `preprint`, `no-code`, `too-new` |
| [Per-query recall](https://arxiv.org/abs/2611.07579) | `preprint`, `too-new` |
<!-- /table:papers-weak -->

<details>
<summary>Every paper, with grade, venue, and flags</summary>

<!-- table:papers -->
| paper | grade | venue | flags besides `not-reproduced` |
|---|---|---|---|
| [MemGPT](https://arxiv.org/abs/2310.08560) | weak | preprint | `preprint` |
| [Curator](https://arxiv.org/abs/2401.07119) | weak | preprint | `preprint` |
| [Unreachable points in HNSW](https://arxiv.org/abs/2407.07871) | weak | preprint | `preprint`, `no-code` |
| [Zep](https://arxiv.org/abs/2501.13956) | weak | preprint | `preprint`, `too-new` |
| [Merging HNSW graphs](https://arxiv.org/abs/2505.16064) | weak | preprint | `preprint`, `too-new` |
| [LSM-Vec](https://arxiv.org/abs/2505.17152) | weak | preprint | `preprint`, `no-code`, `too-new` |
| [Bugs in vector databases](https://arxiv.org/abs/2506.02617) | weak | preprint | `preprint`, `no-code`, `too-new` |
| [Quantization under streaming updates](https://arxiv.org/abs/2512.18335) | weak | preprint | `preprint`, `no-code`, `too-new` |
| [Filtered ANN in databases](https://arxiv.org/abs/2602.11443) | weak | preprint | `preprint`, `too-new` |
| [ForgetEval](https://arxiv.org/abs/2606.15903) | weak | preprint | `preprint`, `too-new` |
| [Temporal validity in retrieval memory](https://arxiv.org/abs/2606.26511) | weak | preprint | `preprint`, `no-code`, `too-new` |
| [Repair schedules](https://arxiv.org/abs/2607.00728) | weak | preprint | `preprint`, `too-new` |
| [RACORN](https://arxiv.org/abs/2607.00768) | weak | preprint | `preprint`, `too-new` |
| [MERIT](https://arxiv.org/abs/2607.29173) | weak | preprint | `preprint`, `too-new` |
| [PostgreSQL-V 2.0](https://arxiv.org/abs/2608.15994) | weak | preprint | `preprint`, `too-new` |
| [TANGO](https://arxiv.org/abs/2609.00548) | weak | preprint | `preprint`, `too-new` |
| [Low-bit codes and search decisions](https://arxiv.org/abs/2609.09854) | weak | preprint | `preprint`, `no-code`, `too-new` |
| [Recall-bounded staleness](https://arxiv.org/abs/2610.15130) | weak | preprint | `preprint`, `no-code`, `too-new` |
| [PrairieFire](https://arxiv.org/abs/2610.23232) | weak | preprint | `preprint`, `no-code`, `too-new` |
| [Per-query recall](https://arxiv.org/abs/2611.07579) | weak | preprint | `preprint`, `too-new` |
| [FreshDiskANN](https://arxiv.org/abs/2105.09613) | caution | preprint | `preprint`, `no-code` |
| [DeDrift](https://arxiv.org/abs/2308.02752) | caution | IEEE/CVF International Conference on Computer Vision (ICCV) | `no-code` |
| [TigerVector](https://arxiv.org/abs/2501.11216) | caution | SIGMOD 2025 industrial track | `no-code`, `too-new` |
| [Fray](https://arxiv.org/abs/2501.12618) | caution | Proc. ACM Program. Lang. | `too-new` |
| [A-MEM](https://arxiv.org/abs/2502.12110) | caution | neural information processing systems | `too-new` |
| [IP-DiskANN](https://arxiv.org/abs/2502.13826) | caution | preprint | `preprint`, `no-code`, `too-new` |
| [MicroNN](https://arxiv.org/abs/2504.05573) | caution | SIGMOD 2025 companion (industrial) | `no-code`, `too-new` |
| [Mem0 paper](https://arxiv.org/abs/2504.19413) | caution | Frontiers in artificial intelligence and applications | `too-new` |
| [TurboQuant](https://arxiv.org/abs/2504.19874) | caution | International Conference on Learning Representations | `no-code`, `too-new` |
| [Cosmos DB vector search](https://arxiv.org/abs/2505.05885) | caution | Proceedings of the VLDB Endowment | `no-code`, `too-new` |
| [Quake](https://arxiv.org/abs/2506.03437) | caution | USENIX Symposium on Operating Systems Design and Implementation | `too-new` |
| [NaviX](https://arxiv.org/abs/2506.23397) | caution | Proceedings of the VLDB Endowment | `too-new` |
| [Filtered ANN benchmark on text embeddings](https://arxiv.org/abs/2507.21989) | caution | International ACM SIGIR Conference on Research and Development in Information Retrieval (SIGIR) | `no-code`, `too-new` |
| [WoW](https://arxiv.org/abs/2508.18617) | caution | Proceedings of the ACM on Management of Data | `too-new` |
| [Deletion evaluation in graph ANN](https://arxiv.org/abs/2512.06200) | caution | NeurIPS 2025 workshop (ML for Systems) | `light-review`, `no-code`, `too-new` |
| [UBIS](https://arxiv.org/abs/2602.00563) | caution | IEEE International Conference on Big Data (BigData) | `too-new` |
| [FGIM](https://arxiv.org/abs/2603.21710) | caution | Proceedings of the ACM on Management of Data | `no-code`, `too-new` |
| [Filter-agnostic search in PostgreSQL](https://arxiv.org/abs/2603.23710) | caution | Proc. ACM Manag. Data | `no-code`, `too-new` |
| [Agent memory characterization](https://arxiv.org/abs/2606.06448) | caution | IEEE International Symposium on Workload Characterization | `too-new` |
| [AnalyticDB-V](https://www.vldb.org/pvldb/vol13/p3152-wei.pdf) | caution | PVLDB 2020 | `no-code` |
| [SingleStore-V](https://www.vldb.org/pvldb/vol17/p3772-chen.pdf) | caution | Proceedings of the VLDB Endowment | `no-code` |
| [SPANN](https://arxiv.org/abs/2111.08566) | solid | neural information processing systems | - |
| [Generative Agents](https://arxiv.org/abs/2304.03442) | solid | ACM Symposium on User Interface Software and Technology (UIST) | - |
| [LVQ](https://arxiv.org/abs/2304.04759) | solid | Proceedings of the VLDB Endowment | - |
| [LoCoMo](https://arxiv.org/abs/2402.17753) | solid | Proceedings of the conference - Association for Computational Linguistics. Meeting | - |
| [ACORN](https://arxiv.org/abs/2403.04871) | solid | Proceedings of the ACM on Management of Data | - |
| [RaBitQ](https://arxiv.org/abs/2405.12497) | solid | Proceedings of the ACM on Management of Data | - |
| [Extended RaBitQ](https://arxiv.org/abs/2409.09913) | solid | Proceedings of the ACM on Management of Data | - |
| [NeurIPS'23 Big ANN results](https://arxiv.org/abs/2409.17424) | solid | neural information processing systems | - |
| [LongMemEval](https://arxiv.org/abs/2410.10813) | solid | International Conference on Learning Representations | - |
| [SPFresh](https://arxiv.org/abs/2410.14452) | solid | ACM SIGOPS Symposium on Operating Systems Principles (SOSP) | - |
| [DiskANN](https://proceedings.neurips.cc/paper_files/paper/2019/file/09853c7fb1d3f8ee67a61b6bf4a7f8e6-Paper.pdf) | solid | NeurIPS 2019 | - |
| [Filtered-DiskANN](https://harsha-simhadri.org/pubs/Filtered-DiskANN23.pdf) | solid | International World Wide Web Conference (WWW) | - |
<!-- /table:papers -->

</details>

<details>
<summary>The facts behind the paper flags</summary>

<!-- table:paper-facts -->
| paper | year | citations: Semantic Scholar / OpenAlex | venue evidence | code | reproduced or re-measured by |
|---|---|---|---|---|---|
| [MemGPT](https://arxiv.org/abs/2310.08560) | 2023 | 2.0k / 2.9k | record: Code and data available at https://research.memgpt.ai; Semantic Scholar: arXiv.org | [code](https://github.com/letta-ai/letta) | not found |
| [Curator](https://arxiv.org/abs/2401.07119) | 2024 | 11 / 19 | Semantic Scholar: arXiv.org | [code](https://github.com/hatsu3/curator) | not found |
| [Unreachable points in HNSW](https://arxiv.org/abs/2407.07871) | 2024 | 14 / 25 | Semantic Scholar: arXiv.org | not found | not found |
| [Zep](https://arxiv.org/abs/2501.13956) | 2025 | 525 / 684 | record: 12 pages, 3 tables; Semantic Scholar: arXiv.org | [code](https://github.com/getzep/graphiti) | not found |
| [Merging HNSW graphs](https://arxiv.org/abs/2505.16064) | 2025 | 1 / 1 | Semantic Scholar: arXiv.org | [code](https://github.com/aponom84/merging-navigable-graphs) | not found |
| [LSM-Vec](https://arxiv.org/abs/2505.17152) | 2025 | 14 / ? | record: 12 pages, 14 figures | not found | not found |
| [Bugs in vector databases](https://arxiv.org/abs/2506.02617) | 2025 | 3 / ? | Semantic Scholar: arXiv.org | not found | not found |
| [Quantization under streaming updates](https://arxiv.org/abs/2512.18335) | 2025 | 4 / 4 | Semantic Scholar: arXiv.org | not found | not found |
| [Filtered ANN in databases](https://arxiv.org/abs/2602.11443) | 2026 | 1 / 3 | record: The artifacts are available at: https://github.com/aabylay/A; Semantic Scholar: arXiv.org | [code](https://github.com/aabylay/ANN-benchmark-HQ) | not found |
| [ForgetEval](https://arxiv.org/abs/2606.15903) | 2026 | 3 / 3 | record: 25 pages including appendices. Code, benchmark, and adapters; Semantic Scholar: arXiv.org | [code](https://github.com/deeplethe/lethe) | not found |
| [Temporal validity in retrieval memory](https://arxiv.org/abs/2606.26511) | 2026 | 15 / 19 | record: 21 pages, 5 tables. Code, prompts, and evaluation datasets i; Semantic Scholar: arXiv.org | not found | not found |
| [Repair schedules](https://arxiv.org/abs/2607.00728) | 2026 | 0 / 0 | record: 10 pages, 2 figures. v2 is a substantial correction: v1's ma; Semantic Scholar: arXiv.org | [code](https://github.com/samyama-ai/updatable-graph-index) | not found |
| [RACORN](https://arxiv.org/abs/2607.00768) | 2026 | 1 / 0 | record: 13 pages, 8 figures, 4 tables. Code: https://github.com/nave | [code](https://github.com/naver/racorn) | not found |
| [MERIT](https://arxiv.org/abs/2607.29173) | 2026 | 0 / 0 | record: 14 pages; Semantic Scholar: arXiv.org | [code](https://github.com/Mingle-2012/vsag-merit) | not found |
| [PostgreSQL-V 2.0](https://arxiv.org/abs/2608.15994) | 2026 | 0 / 1 | Semantic Scholar: arXiv.org | [code](https://github.com/purduedb/PostgreSQL-V) | not found |
| [TANGO](https://arxiv.org/abs/2609.00548) | 2026 | 0 / 0 | Semantic Scholar: arXiv.org | [code](https://github.com/WeiJiuQi/Chronos) | not found |
| [Low-bit codes and search decisions](https://arxiv.org/abs/2609.09854) | 2026 | 3 / 2 | record: 51 pages, 5 figures; substantially revised with expanded the; Semantic Scholar: arXiv.org | not found | not found |
| [Recall-bounded staleness](https://arxiv.org/abs/2610.15130) | 2026 | 0 / 0 | record: 14 pages, 4 figures, 3 Pages supplemental Proof | not found | not found |
| [PrairieFire](https://arxiv.org/abs/2610.23232) | 2026 | 0 / 0 | none | not found | not found |
| [Per-query recall](https://arxiv.org/abs/2611.07579) | 2026 | 0 / 0 | record: 66 pages, 15 figures, 19 tables. Extended version of a paper | [code](https://github.com/suanlab/pqr-search) | not found |
| [FreshDiskANN](https://arxiv.org/abs/2105.09613) | 2021 | 184 / 205 | record: 19 pages, 22 figures; Semantic Scholar: arXiv.org | not found | [SPFresh (SOSP 2023), which measures FreshDiskANN as its baseline](https://arxiv.org/abs/2410.14452) |
| [DeDrift](https://arxiv.org/abs/2308.02752) | 2023 | 28 / 34 | record: ICCV2023; OpenAlex: IEEE/CVF International Conference on Com; Semantic Scholar: IEEE International Conference on Compute | not found | not found |
| [TigerVector](https://arxiv.org/abs/2501.11216) | 2025 | 24 / 31 | record: Proceedings of the 2025 ACM SIGMOD International Conference ; OpenAlex: ACM SIGMOD International Conference on M; Semantic Scholar: SIGMOD Conference Companion | not found | not found |
| [Fray](https://arxiv.org/abs/2501.12618) | 2025 | 6 / ? | Semantic Scholar: Proc. ACM Program. Lang. | [code](https://github.com/cmu-pasta/fray) | not found |
| [A-MEM](https://arxiv.org/abs/2502.12110) | 2025 | 1.5k / 1.8k | record: Advances in Neural Information Processing Systems (NeurIPS 2; OpenAlex: neural information processing systems; Semantic Scholar: Neural Information Processing Systems | [code](https://github.com/WujiangXu/A-mem) | not found |
| [IP-DiskANN](https://arxiv.org/abs/2502.13826) | 2025 | 19 / 49 | Semantic Scholar: arXiv.org | not found | [MERIT (preprint, no shared authors), which measures in-memory IP-DiskANN](https://arxiv.org/abs/2607.29173) |
| [MicroNN](https://arxiv.org/abs/2504.05573) | 2025 | 20 / 20 | OpenAlex: ACM SIGMOD International Conference on M; Semantic Scholar: SIGMOD Conference Companion | not found | not found |
| [Mem0 paper](https://arxiv.org/abs/2504.19413) | 2025 | 972 / 1.4k | OpenAlex: Frontiers in artificial intelligence and; Semantic Scholar: European Conference on Artificial Intell | [code](https://github.com/mem0ai/mem0) | not found |
| [TurboQuant](https://arxiv.org/abs/2504.19874) | 2025 | 184 / 184 | record: 25 pages; OpenAlex: International Conference on Learning Rep; Semantic Scholar: International Conference on Learning Rep | not found | not found |
| [Cosmos DB vector search](https://arxiv.org/abs/2505.05885) | 2025 | 11 / 14 | OpenAlex: Proceedings of the VLDB Endowment; Semantic Scholar: Proceedings of the VLDB Endowment | not found | not found |
| [Quake](https://arxiv.org/abs/2506.03437) | 2025 | 41 / 47 | Semantic Scholar: USENIX Symposium on Operating Systems De | [code](https://github.com/marius-team/quake) | not found |
| [NaviX](https://arxiv.org/abs/2506.23397) | 2025 | 29 / 30 | OpenAlex: Proceedings of the VLDB Endowment; Semantic Scholar: Proceedings of the VLDB Endowment | [code](https://github.com/gaurav8297/kuzu) | not found |
| [Filtered ANN benchmark on text embeddings](https://arxiv.org/abs/2507.21989) | 2025 | 13 / 2 | OpenAlex: International ACM SIGIR Conference on Re; Semantic Scholar: Annual International ACM SIGIR Conferenc | not found | not found |
| [WoW](https://arxiv.org/abs/2508.18617) | 2025 | 11 / 20 | record: Accepted in the ACM SIGMOD/PODS International Conference on ; OpenAlex: Proceedings of the ACM on Management of ; Semantic Scholar: Proc. ACM Manag. Data | [code](https://github.com/nju-websoft/WoW) | not found |
| [Deletion evaluation in graph ANN](https://arxiv.org/abs/2512.06200) | 2025 | 7 / 7 | record: 4 pages, 4 figures. Accepted at NeurIPS 2025 Workshop on Mac; Semantic Scholar: arXiv.org | not found | not found |
| [UBIS](https://arxiv.org/abs/2602.00563) | 2025 | 1 / 2 | record: Accepted for publication in the 13th IEEE International Conf; OpenAlex: IEEE International Conference on Big Dat; Semantic Scholar: BigData Congress [Services Society] | [code](https://github.com/whu-totemdb/UBIS) | not found |
| [FGIM](https://arxiv.org/abs/2603.21710) | 2026 | 1 / 3 | record: 27 pages, accepted by SIGMOD 2026; OpenAlex: Proceedings of the ACM on Management of ; Semantic Scholar: Proc. ACM Manag. Data | not found | not found |
| [Filter-agnostic search in PostgreSQL](https://arxiv.org/abs/2603.23710) | 2026 | 10 / ? | record: 26 pages, 13 figures, to be published at SIGMOD 2026; Semantic Scholar: Proc. ACM Manag. Data | not found | not found |
| [Agent memory characterization](https://arxiv.org/abs/2606.06448) | 2026 | 13 / 15 | OpenAlex: IEEE International Symposium on Workload; Semantic Scholar: IEEE International Symposium on Workload | [code](https://github.com/Tambe-Lab/agent-memory-profiling) | not found |
| [AnalyticDB-V](https://www.vldb.org/pvldb/vol13/p3152-wei.pdf) | 2020 | ? / 256 | OpenAlex: Proceedings of the VLDB Endowment | not found | not found |
| [SingleStore-V](https://www.vldb.org/pvldb/vol17/p3772-chen.pdf) | 2024 | 72 / 76 | OpenAlex: Proceedings of the VLDB Endowment; Semantic Scholar: Proceedings of the VLDB Endowment | not found | not found |
| [SPANN](https://arxiv.org/abs/2111.08566) | 2021 | 127 / 202 | record: Accepted to NeurIPS 2021; OpenAlex: neural information processing systems; Semantic Scholar: arXiv.org | [code](https://github.com/microsoft/SPTAG) | not found |
| [Generative Agents](https://arxiv.org/abs/2304.03442) | 2023 | 6.7k / 8.7k | OpenAlex: ACM Symposium on User Interface Software; Semantic Scholar: ACM Symposium on User Interface Software | [code](https://github.com/joonspk-research/generative_agents) | not found |
| [LVQ](https://arxiv.org/abs/2304.04759) | 2023 | 88 / 99 | record: VLDB 2023; OpenAlex: Proceedings of the VLDB Endowment; Semantic Scholar: Proceedings of the VLDB Endowment | [code](https://github.com/intel/ScalableVectorSearch) | not found |
| [LoCoMo](https://arxiv.org/abs/2402.17753) | 2024 | 1.2k / 1.4k | record: 19 pages; Project page: https://snap-research.github.io/loco; OpenAlex: Proceedings of the conference - Associat; Semantic Scholar: Annual Meeting of the Association for Co | [code](https://github.com/snap-research/locomo) | not found |
| [ACORN](https://arxiv.org/abs/2403.04871) | 2024 | 157 / 177 | OpenAlex: Proceedings of the ACM on Management of ; Semantic Scholar: Proc. ACM Manag. Data | [code](https://github.com/guestrin-lab/ACORN) | not found |
| [RaBitQ](https://arxiv.org/abs/2405.12497) | 2024 | 183 / 256 | record: The paper has been accepted by SIGMOD 2024; OpenAlex: Proceedings of the ACM on Management of ; Semantic Scholar: Proc. ACM Manag. Data | [code](https://github.com/gaoj0017/RaBitQ) | not found |
| [Extended RaBitQ](https://arxiv.org/abs/2409.09913) | 2024 | 74 / 105 | record: Preprint; OpenAlex: Proceedings of the ACM on Management of ; Semantic Scholar: Proc. ACM Manag. Data | [code](https://github.com/VectorDB-NTU/Extended-RaBitQ) | not found |
| [NeurIPS'23 Big ANN results](https://arxiv.org/abs/2409.17424) | 2024 | 67 / 82 | record: Code: https://github.com/harsha-simhadri/big-ann-benchmarks/; OpenAlex: neural information processing systems; Semantic Scholar: Neural Information Processing Systems | [code](https://github.com/harsha-simhadri/big-ann-benchmarks) | not found |
| [LongMemEval](https://arxiv.org/abs/2410.10813) | 2024 | 1.0k / 1.1k | record: ICLR 2025; OpenAlex: International Conference on Learning Rep; Semantic Scholar: International Conference on Learning Rep | [code](https://github.com/xiaowu0162/LongMemEval) | not found |
| [SPFresh](https://arxiv.org/abs/2410.14452) | 2023 | 155 / 174 | record: SOSP 23; OpenAlex: ACM SIGOPS Symposium on Operating System; Semantic Scholar: Symposium on Operating Systems Principle | [code](https://github.com/SPFresh/SPFresh) | not found |
| [DiskANN](https://proceedings.neurips.cc/paper_files/paper/2019/file/09853c7fb1d3f8ee67a61b6bf4a7f8e6-Paper.pdf) | 2019 | 541 / 766 | OpenAlex: neural information processing systems | [code](https://github.com/microsoft/DiskANN) | not found |
| [Filtered-DiskANN](https://harsha-simhadri.org/pubs/Filtered-DiskANN23.pdf) | 2023 | 174 / 231 | OpenAlex: International World Wide Web Conference ; Semantic Scholar: The Web Conference | [code](https://github.com/microsoft/DiskANN) | not found |
<!-- /table:paper-facts -->

</details>

### User quotations

<!-- table:quote-counts -->
17 of 17 quotations in the notes that cite a thread or forum post were found there, in 15 threads.
<!-- /table:quote-counts -->

A quotation that sits in a document or a README rather than the thread is marked "linked page". People in thread counts everyone who posted, bots excluded. These are single voices (see the rules): they show that a need exists, not its size.

<details>
<summary>Every quotation, the thread, and its state</summary>

<!-- table:quotes -->
| note and line | quotation | thread | text found | state, people in thread |
|---|---|---|---|---|
| RESEARCH-2026-11-30.md:35 | "there is already a branch" | [ArcadeData/arcadedb#5397](https://github.com/ArcadeData/arcadedb/issues/5397) | yes, comment | open, 3 people |
| RESEARCH-2026-11-30.md:57 | "Live records become unreachable by query() after deletes and upserts" | [chroma-core/chroma#7758](https://github.com/chroma-core/chroma/issues/7758) | yes, opening post or title | open, 3 people |
| RESEARCH-2026-11-30.md:58 | "graphs built by jvector routinely contain nodes that are unreachable" | [datastax/jvector#804](https://github.com/datastax/jvector/issues/804) | yes, opening post or title | open, 1 people |
| RESEARCH-2026-11-30.md:67 | "the new fact lives alongside the old one, and both survive" | [linked page](https://mem0.ai/blog/mem0-the-token-efficient-memory-algorithm) | yes, linked page, not the thread | - |
| RESEARCH-2026-11-30.md:67 | "can create conflicting memories" | [mem0ai/mem0#5867](https://github.com/mem0ai/mem0/issues/5867) | yes, opening post or title | open, 11 people |
| RESEARCH-2026-11-30.md:67 | "Search ranks an outdated memory above its update" | [mem0ai/mem0#7535](https://github.com/mem0ai/mem0/issues/7535) | yes, opening post or title | open, 10 people |
| RESEARCH-2026-11-30.md:120 | "acknowledged data can be lost after power loss" | [alibaba/zvec#789](https://github.com/alibaba/zvec/issues/789) | yes, opening post or title | open, 2 people |
| ECOSYSTEM.md:116 | "leaked memory, stranded neighbors and raced with concurrent inserts" | [unum-cloud/USearch#846](https://github.com/unum-cloud/USearch/issues/846) | yes, opening post or title | open, 1 people |
| ECOSYSTEM.md:122 | "Not possible, at least now" | [jean-pierreBoth/hnswlib-rs#11](https://github.com/jean-pierreBoth/hnswlib-rs/issues/11) | yes, comment | closed, 2 people |
| ECOSYSTEM.md:140 | "First load under 0.9.0: not finished after 39 minutes" | [qdrant/qdrant#11732](https://github.com/qdrant/qdrant/issues/11732) | yes, opening post or title | open, 1 people |
| ECOSYSTEM.md:148 | "The loss is silent" | [alibaba/zvec#724](https://github.com/alibaba/zvec/issues/724) | yes, opening post or title | closed, 2 people |
| ECOSYSTEM.md:176 | "this leads to severe memory bloat" | [unum-cloud/USearch#726](https://github.com/unum-cloud/USearch/issues/726) | yes, opening post or title | closed, 3 people |
| ECOSYSTEM.md:177 | "The loss is silent" | [alibaba/zvec#724](https://github.com/alibaba/zvec/issues/724) | yes, opening post or title | closed, 2 people |
| ECOSYSTEM.md:178 | "memory grows ~0.3 GiB per 1,000 vectors and is never released" | [surrealdb/surrealdb#7602](https://github.com/surrealdb/surrealdb/issues/7602) | yes, opening post or title | closed, 2 people |
| ECOSYSTEM.md:179 | "A slow compaction blocks vector search on the same DiskANN index" | [surrealdb/surrealdb#7683](https://github.com/surrealdb/surrealdb/issues/7683) | yes, opening post or title | closed, 2 people |
| ECOSYSTEM.md:180 | "The crash also leaves the WAL unreplayable" | [LadybugDB/ladybug#896](https://github.com/LadybugDB/ladybug/issues/896) | yes, opening post or title | closed, 1 people |
| ECOSYSTEM.md:181 | "First load under 0.9.0: not finished after 39 minutes" | [qdrant/qdrant#11732](https://github.com/qdrant/qdrant/issues/11732) | yes, opening post or title | open, 1 people |
<!-- /table:quotes -->

</details>

### Other web pages

<!-- table:web -->
| class | pages | answered 200 | sites |
|---|---|---|---|
| official documentation or specification | 24 | 24 | doc.rust-lang.org, docs.lancedb.com, docs.langchain.com, docs.letta.com, docs.weaviate.io, inside.java, man7.org, milvus.io, qdrant.tech, sqlite.org, turbopuffer.com, zvec.org |
| own-claim: vendor or project blog | 4 | 4 | mem0.ai, www.elastic.co |
| package registry | 9 | 9 | pypi.org, registry.npmjs.org, repo1.maven.org |
| paper (judged in the paper table) | 4 | 3 | harsha-simhadri.org, proceedings.neurips.cc, www.vldb.org |
<!-- /table:web -->

<!-- table:web-failed -->
| page that did not answer the script | status | checked by hand |
|---|---|---|
| https://proceedings.neurips.cc/paper_files/paper/2019/file/09853c7fb1d3f8ee67a61b6bf4a7f8e6-Paper.pdf | 0 | timed out from this machine twice; OpenAlex and Semantic Scholar list the paper as NeurIPS 2019 |
<!-- /table:web-failed -->

Vendor documentation (Milvus, Qdrant, Weaviate, turbopuffer, LanceDB) says what a system does. A figure about how well it works is the vendor's own claim, and so is every number in a vendor's blog post.

### Limits

- Contributor counts are GitHub's list of commits linked to an account. Commits made with an unlinked email are missing, so a project can look more concentrated than it is. Bots and AI assistant accounts are left out.
- Downloads include CI runs, mirrors, and installs as a dependency of a popular tool. PyPI counts come from pypistats.org, a third-party service and not PyPI. Only crates.io and npm show dependent packages. Maven Central shows neither, so JVector, Lucene, and Fray have no use figures. A high count clears nothing.
- A project with several repositories or packages is judged by the one repository the pages link. GitHub activity covers the default branch only.
- For papers, the venue comes from the arXiv record, OpenAlex, and Semantic Scholar. DBLP answered with an anti-bot page and was not used or worked around. Citation counts differ between the two indexes; the larger one is used. Industrial-track papers count as reviewed. Venue names are shown as the indexes give them.
- Independent reproduction was searched in two ways: the papers that cite each paper were scanned for titles with words such as reproduce, revisit, and benchmark (the candidates are in [`papers.json`](https://github.com/humemai/tiervec/blob/main/research/255-credibility/results/papers.json), and none was read), and web searches were made for the papers that carry a rank. Two papers have a re-measurement by others: FreshDiskANN by SPFresh (the text of the IP-DiskANN paper says that SPFresh used a DiskANN fork as its baseline), and IP-DiskANN by MERIT (as the research page reports it; MERIT was not read here, and it is a preprint).
- The TurboQuant dispute, the lost-row context, and the unreachable-points code link were read from web search results, one arXiv page, and one `gh api` call. They are not produced by the script.
- Everything was fetched once, at the time stated at the top. Counts change daily.

## Conclusions that rest on a flagged source

Each row is a conclusion or recommendation in the three documents whose source is flagged, or is a claim the project makes about itself. The letters are mine (T research page, W workload, V design verdicts, R Rust ecosystem). "Use" is one of the four kinds in the rules. Nothing here is decided.

<!-- table:conclusions -->
| # | conclusion or recommendation (where, use) | rests on | what would confirm it |
|---|---|---|---|
| T1 | Compare tiervec's merges with JVector's compactor first, and settle whether ArcadeDB is still a target, given the first figures of ArcadeDB's branch (research page, answer 1 and rank 1, figure) | [ArcadeDB maintainer's comment with merge figures](https://github.com/ArcadeData/arcadedb/issues/5397#issuecomment-6581365495): own-claim: one run reported by the author of the branch<br>[JVector](https://github.com/datastax/jvector): no flag (none) | The benchmark of #249 on the same sealed inputs |
| T2 | Add lost rows and worst queries to the benchmark, because users of other libraries report them (research page, rank 2, design) | [issue reports of lost rows](https://github.com/chroma-core/chroma/issues/7758): single-voice each; three projects<br>[Unreachable points in HNSW](https://arxiv.org/abs/2407.07871): weak (preprint, no-code)<br>[Per-query recall](https://arxiv.org/abs/2611.07579): weak (preprint, too-new) | The self-query count of #250 in every arm; it is cheap and does not need the reports to be right |
| T3 | Screen in-place deletion on the long churn, as IP-DiskANN does (research page, rank 3, design) | [IP-DiskANN](https://arxiv.org/abs/2502.13826): caution (preprint, no-code, too-new)<br>[MERIT](https://arxiv.org/abs/2607.29173): weak (preprint, too-new)<br>[Repair schedules](https://arxiv.org/abs/2607.00728): weak (preprint, too-new)<br>[DiskANN (DiskANN3)](https://github.com/microsoft/DiskANN): no flag (none) | The screen with its same-spend control, run here |
| T4 | Test time-window filters and decayed ranking, using the reduction to an inner product (research page, rank 4, design) | [TANGO](https://arxiv.org/abs/2609.00548): weak (preprint, too-new)<br>[Chronos (TANGO code)](https://github.com/WeiJiuQi/Chronos): weak (one-person, young, old-release)<br>[Temporal validity in retrieval memory](https://arxiv.org/abs/2606.26511): weak (preprint, no-code, too-new)<br>[Mem0 blog on its April 2026 algorithm](https://mem0.ai/blog/mem0-the-token-efficient-memory-algorithm): own-claim | Check the identity on exact top 10 (arithmetic), then the counting screen |
| T5 | Add public runbooks and out-of-distribution queries before timed rules are written (research page, rank 5, depend) | [big-ann-benchmarks](https://github.com/harsha-simhadri/big-ann-benchmarks): no flag (none)<br>[CANDOR-Bench](https://github.com/DataSysResearch/CANDOR-Bench): weak (no-licence, old-release)<br>[Per-query recall](https://arxiv.org/abs/2611.07579): weak (preprint, too-new)<br>[Filtered ANN benchmark on text embeddings](https://arxiv.org/abs/2507.21989): caution (no-code, too-new) | Pin a runbook commit and check its ground truth on a small run |
| T6 | Add 2-bit codes and a quantized query to the 1-bit study, and judge codes by recall on the graph (research page, rank 6, figure) | [lucene](https://github.com/apache/lucene): no flag (none)<br>[DiskANN (DiskANN3)](https://github.com/microsoft/DiskANN): no flag (none)<br>[RaBitQ-Library](https://github.com/VectorDB-NTU/RaBitQ-Library): caution (one-person)<br>[Low-bit codes and search decisions](https://arxiv.org/abs/2609.09854): weak (preprint, no-code, too-new) | The kernel timing and recall on the graph, run here |
| T7 | Try Fray on tests for two past races, and drop it if it finds neither (research page, rank 7, depend) | [fray](https://github.com/cmu-pasta/fray): caution (one-person)<br>[Fray](https://arxiv.org/abs/2501.12618): caution (too-new)<br>[Elastic blog posts](https://www.elastic.co/search-labs/blog/concurrency-bugs-lucene-debugging): own-claim | The experiment as written |
| T8 | A merge that reuses every input graph is worth a later screen (research page, rank 8, figure) | [FGIM](https://arxiv.org/abs/2603.21710): caution (no-code, too-new)<br>[Merging HNSW graphs](https://arxiv.org/abs/2505.16064): weak (preprint, too-new)<br>[Recall-bounded staleness](https://arxiv.org/abs/2610.15130): weak (preprint, no-code, too-new)<br>[lucene](https://github.com/apache/lucene): no flag (none) | A counting screen; the speed figures are the authors' own |
| T9 | No change for partition indexes now; MicroNN is the one that bears on tight memory (research page, partition indexes, design) | [UBIS](https://arxiv.org/abs/2602.00563): caution (too-new)<br>[PrairieFire](https://arxiv.org/abs/2610.23232): weak (preprint, no-code, too-new)<br>[MicroNN](https://arxiv.org/abs/2504.05573): caution (no-code, too-new) | The `IvfIndex` run of rank 9 |
| T10 | Nothing read shows that the segment design is wrong (research page, answer, absence) | [IP-DiskANN](https://arxiv.org/abs/2502.13826): caution (preprint, no-code, too-new)<br>[Cosmos DB vector search](https://arxiv.org/abs/2505.05885): caution (no-code, too-new)<br>[PostgreSQL-V 2.0](https://arxiv.org/abs/2608.15994): weak (preprint, too-new) | The live-graph arm of #160 |
| W1 | A conversational memory per user is likely hundreds to a few thousand vectors, so the exact path and the cost of one collection matter most (related work, workload, figure) | [Mem0 paper](https://arxiv.org/abs/2504.19413): caution (too-new)<br>[LoCoMo](https://arxiv.org/abs/2402.17753): solid (not-reproduced)<br>[LongMemEval](https://arxiv.org/abs/2410.10813): solid (not-reproduced) | Sizes from real deployments or from users: all three figures describe benchmark data |
| W2 | Model calls probably cost far more than a vector search, so an index wins by never being wrong, using little memory, and not disturbing the host (related work, workload, figure) | [Agent memory characterization](https://arxiv.org/abs/2606.06448): caution (too-new) | Time one memory write end to end with a pinned system |
| V2 | Immutable segments with a tail and a checkpointed host contract match common practice (related work, design choices 2 and 15, design) | [FreshDiskANN](https://arxiv.org/abs/2105.09613): caution (preprint, no-code)<br>[lucene](https://github.com/apache/lucene): no flag (none)<br>[milvus](https://github.com/milvus-io/milvus): no flag (none)<br>[vendor documentation (Milvus, Qdrant, Weaviate, turbopuffer, LanceDB)](https://github.com/humemai/tiervec/blob/main/docs/RELATED-WORK.md#sources): official documentation: what a system does, not how well | The baselines of #160 |
| V4 | The mutable graph is behind: `alpha` 1.0 and no degree repair across reuse (related work, design choice 4, figure) | [FreshDiskANN](https://arxiv.org/abs/2105.09613): caution (preprint, no-code)<br>[Deletion evaluation in graph ANN](https://arxiv.org/abs/2512.06200): caution (light-review, no-code, too-new)<br>[Unreachable points in HNSW](https://arxiv.org/abs/2407.07871): weak (preprint, no-code)<br>[tiervec's own screens and studies](https://github.com/humemai/tiervec/blob/main/docs/SCREEN-IDEAS.md): own measurement, generated data, not reproduced by others | The long churn on real embeddings (#161); tiervec's screen did not meet the bar with either change |
| V9 | Filtered search is behind: no walk that adapts to the filter (related work, design choice 9, design) | [ACORN](https://arxiv.org/abs/2403.04871): solid (not-reproduced)<br>[NaviX](https://arxiv.org/abs/2506.23397): caution (too-new)<br>[RACORN](https://arxiv.org/abs/2607.00768): weak (preprint, too-new)<br>[Filter-agnostic search in PostgreSQL](https://arxiv.org/abs/2603.23710): caution (no-code, too-new)<br>[Filtered ANN in databases](https://arxiv.org/abs/2602.11443): weak (preprint, too-new) | A walk that passes the screens; two walks have failed them |
| V10 | Memory per vector is behind current one-bit and low-bit methods (related work, design choice 10, design) | [RaBitQ](https://arxiv.org/abs/2405.12497): solid (not-reproduced)<br>[Extended RaBitQ](https://arxiv.org/abs/2409.09913): solid (not-reproduced)<br>[TurboQuant](https://arxiv.org/abs/2504.19874): caution (no-code, too-new)<br>[LVQ](https://arxiv.org/abs/2304.04759): solid (not-reproduced)<br>[tiervec's own screens and studies](https://github.com/humemai/tiervec/blob/main/docs/SCREEN-IDEAS.md): own measurement, generated data, not reproduced by others | Resident memory at equal recall against one pinned library (#164) |
| R1 | A general Rust vector library would add little: maintained projects already cover each part (ecosystem, answer, depend) | [USearch](https://github.com/unum-cloud/USearch): no flag (none)<br>[hnsw_rs](https://github.com/jean-pierreBoth/hnswlib-rs): caution (one-person)<br>[hannoy](https://github.com/nnethercott/hannoy): caution (one-person)<br>[DiskANN (DiskANN3)](https://github.com/microsoft/DiskANN): no flag (none)<br>[qdrant](https://github.com/qdrant/qdrant): no flag (none)<br>[lancedb](https://github.com/lancedb/lancedb): no flag (none)<br>[zvec](https://github.com/alibaba/zvec): caution (young)<br>[turbovec](https://github.com/RyanCodrai/turbovec): caution (one-person, young)<br>[sqlite-vec](https://github.com/asg017/sqlite-vec): weak (one-person, quiet, backlog)<br>[SQLite vec1](https://sqlite.org/vec1.html): caution (version 0.8, developed outside GitHub, activity and use not measured) | Before depending on one: the flags below, its tests on crash and delete, and the benchmark of #159 |
| R2 | No one has asked for a Rust build, and no project read documents all of tiervec's guarantees together (ecosystem, answer and case against, absence) | [HumemDB's vector note and issue #71](https://github.com/humemai/humemdb/blob/main/docs/research/vector-path.md): own measurement, one run per arm | Ask the likely hosts; read the libraries not covered |
| R3 | Before any port, compare with `vec1`, Qdrant Edge, DiskANN3, zvec, and a compressed scan (ecosystem, changes, depend) | [SQLite vec1](https://sqlite.org/vec1.html): caution (version 0.8, developed outside GitHub, activity and use not measured)<br>[`qdrant-edge` (package)](https://crates.io/crates/qdrant-edge): caution (young)<br>[`diskann` (package)](https://crates.io/crates/diskann): no flag (none)<br>[zvec](https://github.com/alibaba/zvec): caution (young)<br>[turbovec](https://github.com/RyanCodrai/turbovec): caution (one-person, young) | Pinned versions and the same runbook; state each project's flags beside its row |
| R4 | For one user's memories a compressed scan may be the whole answer (ecosystem, turbovec, figure) | [turbovec](https://github.com/RyanCodrai/turbovec): caution (one-person, young)<br>[TurboQuant](https://arxiv.org/abs/2504.19874): caution (no-code, too-new)<br>[HumemDB's vector note and issue #71](https://github.com/humemai/humemdb/blob/main/docs/research/vector-path.md): own measurement, one run per arm | A 2-bit or 4-bit scan measured here at 1,000 to 100,000 rows |
| R5 | A Rust write path would be tested with loom or shuttle, Miri, and a fault-injecting file system (ecosystem, storage and testing, depend) | [loom](https://github.com/tokio-rs/loom): caution (backlog)<br>[shuttle](https://github.com/awslabs/shuttle): no flag (none)<br>[miri](https://github.com/rust-lang/miri): caution (old-release)<br>[turmoil](https://github.com/tokio-rs/turmoil): no flag (none) | The write path is being ported (decided 2026-12-08), so this applies |
| R6 | Rust databases have taken up DiskANN3 (a SurrealDB fork, ScyllaDB's vector store, and a SQLite extension) (ecosystem, DiskANN3 uptake, figure) | [surrealdb](https://github.com/surrealdb/surrealdb): no flag (none)<br>[vector-store](https://github.com/scylladb/vector-store): no flag (none)<br>[vectorlite](https://github.com/1yefuwang1/vectorlite): weak (one-person, old-release, little-use) | Read each project's release notes after its next release; vectorlite is one person's project with little use |
| W3 | Memory software has moved to append-only memories, and its users report conflicting and outdated results (research page, time and recency, figure) | [Mem0 blog on its April 2026 algorithm](https://mem0.ai/blog/mem0-the-token-efficient-memory-algorithm): own-claim<br>[mem0](https://github.com/mem0ai/mem0): no flag (none)<br>[issue reports of lost rows](https://github.com/chroma-core/chroma/issues/7758): single-voice each; three projects | Read the algorithm's code in the repository and reproduce one of the two reports |
<!-- /table:conclusions -->

## Corrections made to the pages

Each is marked "(changed 2026-11-30, credibility check)" at the place it was made.

| page | what changed | why |
|---|---|---|
| Related work, workload | The size of an agent's memory is now described as resting on benchmark data, with Zep's public dispute of Mem0's scores | All three sizes describe datasets that authors built or edited, and none describes a deployed memory |
| Related work, quantization | TurboQuant's comparison with RaBitQ is now marked as disputed | The paper is peer reviewed, and the dispute is real, but the only symmetric re-comparison found was written by the RaBitQ authors |
| Related work, deletes | The unreachable-points preprint is marked as unreproduced, with a dead code link | The verdict that the mutable graph is behind should not read as if two independent studies agreed |
| Research page, answer 4 | The TANGO preprint is marked as unreproduced, with a young code repository | The rank 4 experiment is worth running, and the source is a single 2026 preprint |
| Research page, MERIT | The paper has no code link, and a title search found a repository that names it | The page said no code was found |
| Research page, IP-DiskANN | The paper is marked as a preprint that one later preprint re-measured | Rank 3 leans on it |
| Ecosystem, answer | "Maintained projects cover each part" now names which have one or two people behind them | "Maintained" hid a difference in depth |
| Ecosystem, turbovec | The one-person repository and the TurboQuant dispute are named | "A compressed scan may be the whole answer" rested on its claims |

The three documents' own tables were not compared cell by cell with the results. The licences of PostgreSQL-V and CANDOR-Bench (none stated) and the ages of turbovec and the Qdrant Edge crate were spot-checked and agree.

## Not found and not checked

- No independent reproduction found for any paper other than the two above. Public code was not found for many of the papers (see the flag counts). Where a paper's record gave no link, one title search on GitHub was made, and a repository found that way is counted only when its description names the paper.
- No library claim was checked. Nothing third-party was run, so every speed, memory, and recall figure in the pages is still the authors' or vendors' own.
- The licence terms were read from the licence file only where GitHub could not name one.
- The identity of the issue authors (a person or an AI agent) was not checked.
- `vec1` and SQLite live on sqlite.org and were not graded. The `vec1` page (updated 2026-10-01) was read for its version.
- Closed products and services (turbopuffer, Cosmos DB, SingleStore, AnalyticDB) were not graded; their papers and documentation are in the tables above.
- The LoCoMo audit (a GitHub repository and blog posts by a memory vendor claim 6.4% of its answer key is wrong) does not touch the sizes the pages use, and was not verified here.

## Run it

```bash
cd research/255-credibility
uv run --no-project python collect.py all        # needs gh and pdftotext; takes about 20 minutes
uv run --no-project python render.py             # applies the rules and rewrites the tables above
uv run --no-project python render.py --check     # fails if the note differs from the results
```

`collect.py` reads the links in the three documents, so a source cannot be left out by hand. It resumes from `results/` if stopped. Pass `--refresh` to start over.
