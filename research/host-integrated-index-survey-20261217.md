# Host-integrated vector indexes: adapt a library or keep tiervec

Research for [#649](https://github.com/humemai/tiervec/issues/649), written on 2026-12-17. It decides nothing. It answers the owner's question: tiervec is an index that lives inside a host database (HumemDB on SQLite, SQLite, ArcadeDB through the C interface), so can an existing Rust, C, or C++ library be adapted to each host instead?

Marks: **(read)** read in the code or documentation of the project, at the commit named in the source list. **(claim)** a project's statement about itself, not checked here. **(inferred)** a conclusion drawn here. Nothing was run, so nothing below measures another project's speed or correctness. Stars, licenses, and release dates were read with `gh api repos/<owner>/<repo>` and the crates.io API on 2026-12-17.

## The requirements

A candidate is judged on five points, taken from the design in #649 and #499:

| # | Requirement |
|---|---|
| R1 | The vector is stored once, in the host's row. The index keeps only derived data: codes, graph links, centroids. |
| R2 | The index's own data lives in the host's storage and is written inside the host's transaction, so the host's log gives crash recovery and rollback. |
| R3 | Insert, delete, and update work under churn, and the host reuses ids. |
| R4 | Rerank reads full vectors from the host (a batch the host passes in, or a callback). For ArcadeDB the design is downcalls only, so the core cannot call back into Java. |
| R5 | Bounded RAM through compressed codes of 1, 2, 4, 8, or 16 bits. RaBitQ is of interest. |

## Answer

- No library read here meets R1 to R4 on all three hosts without adaptation. The two that meet R1 to R4 as shipped, VectorChord and pgvectorscale, are PostgreSQL extensions written against PostgreSQL's page and log API, and VectorChord is AGPL-3.0 or Elastic License 2.0, which Apache-2.0 tiervec cannot copy from. (read)
- The pattern that satisfies the requirements is the one both of them use: the host owns pages and the log, the index writes through a small page interface, the quantized code lives in the index, the full vector stays in the host row and is read only to rerank, and the host's vacuum tells the index which ids are dead. tiervec's design in #499 and #649 is the same pattern. (inferred)
- The libraries that could be embedded as they are (USearch, hnswlib, hnsw_rs, FAISS HNSW) keep a copy of every vector and save the whole index at once. DuckDB's vss extension shows the result with USearch: no incremental persistence, experimental. (read, verified below)
- Two libraries are real candidates for part of the work: DiskANN's Rust rewrite (MIT) has a storage-provider interface and a published precedent of a host-store integration (`diskann-garnet`), and FAISS (MIT) lets the host supply the inverted lists. Both rely on calls from the library into the host, which the ArcadeDB design excludes, so each would need a state-machine front end. (read, inferred)
- For the math, RaBitQ has two permissively licensed reference code bases (Apache-2.0) and a Rust one (MIT, inside DiskANN). (read)

## Cautionary case: DuckDB vss (verified)

(read) `README.md` of duckdb/duckdb-vss at `0583923`: "This is an experimental extension". Its Limitations section says the index "is not buffer managed and must be able to fit into RAM", and that "there is no incremental updates, so every time DuckDB performs a checkpoint the entire index will be serialized to disk and overwrite its previous blocks", and that it is read back "in its entirety after a restart". Persistence is off unless `hnsw_enable_experimental_persistence` is set (`src/hnsw/hnsw_index.cpp` line 768: "experimental: enable creating HNSW indexes in persistent databases").

(read) In `src/hnsw/hnsw_index.cpp`, `PersistToDisk()` calls `index.save_to_stream(...)` into a `LinkedBlockWriter` after `writer.Reset()`, and `SerializeToDisk` and `SerializeToWAL` both call `PersistToDisk()` first. The WAL variant therefore also writes the serialized whole. Deletes only mark rows; the README tells users to run `PRAGMA hnsw_compact_index` to prune them.

(read) The cause is in the library, not in DuckDB's glue: USearch 2.26.6 (`v2.26.6`) exposes `save_to_stream` and `load_from_stream` (`index_dense.hpp`, lines 3732 and 3783), and keeps every vector in its own `vectors_lookup_`. `exclude_vectors` only leaves the vectors out of the saved file ("handy when you want to store the vectors in a separate file"); they are still held in memory while the index runs. So the claim in the question holds: whole-index serialization, experimental, and a second copy of the vectors in RAM.

## Host-integrated indexes

Where the index data lives, and what each one does for R1 to R5. "Heap" is PostgreSQL's name for the table.

| Project | Index data lives in | Vector copied into the index? | Log and transaction | Deletes | Code widths | License |
|---|---|---|---|---|---|---|
| pgvector HNSW | PostgreSQL index pages | Yes: the element tuple holds `Vector data` (`hnsw.h`, `HnswElementTupleData`) | `GenericXLog` per insert, `log_newpage_range` after a build | `deleted` flag on the element, repaired by `ambulkdelete` (`hnswvacuum.c`) | Types `vector`, `halfvec` (16-bit), `bit`, `sparsevec`; no code inside the index | PostgreSQL License (`LICENSE`) |
| pgvector IVFFlat | PostgreSQL index pages | Yes: `index_form_tuple` over the value (`ivfbuild.c` line 255, `ivfinsert.c` line 90) | Same | `ambulkdelete` | Same types | PostgreSQL License |
| pgvectorscale 0.9.1 | PostgreSQL index pages | `storage_layout = plain`: yes. `memory_optimized` (SBQ): the compressed node only, rescoring reads the heap row (`sbq/storage.rs`: `TableSlot::from_index_heap_pointer`) | `GenericXLog` (`util/page.rs`) | `ambulkdelete` (`vacuum.rs`) | `num_bits_per_dimension` 1 or 2 (README: "2 for less than 900 dimensions, 1 otherwise") | PostgreSQL License |
| VectorChord 1.1.1 (`vchordrq`, `vchordg`) | PostgreSQL index pages through a `Page` and `Relation` trait (`crates/index/src/relation.rs`) | `vchordrq` with `rerank_in_table = true`: no vector in the index, rerank reads the heap (`insert.rs`: vectors appended only `if !rerank_in_heap`). Default is `false`. `vchordg` has no such option in the code read | `GenericXLog` (`src/index/storage.rs`) | `ambulkdelete` for both | `vchordg` `bits` 1 or 2 (validated range); the `rabitq` crate has 1, 2, 4 (half byte), and 8 (byte) bit modules; README: native RaBitQ4 and RaBitQ8 types | AGPL-3.0 or Elastic License 2.0 (README, source headers) |
| sqlite-vec 0.1.9 (stable) | SQLite shadow tables of a `vec0` virtual table (`_chunks`, `_vector_chunks00`) | The `vec0` table is the only store of the vector, so a user table that also holds it holds it twice | SQLite's own, as ordinary tables | SQL | float, int8, binary; exact scan only in the stable release | Apache-2.0 or MIT |
| sqlite-vec `main` (`v0.1.10-alpha.4`, 2026-05-18, pre-release) | The same shadow tables, now with DiskANN (neighbor ids and quantized neighbor vectors in blobs), IVF, and a rescore mode (`sqlite-vec-diskann.c`, `-ivf.c`, `-rescore.c`) | Same | Same | SQL | binary and int8 quantizers | Apache-2.0 or MIT |
| SQLite `vec1` 0.8 | Its virtual table, in the same file and transaction as the rows (read from HumemDB's [vector note](https://github.com/humemai/humemdb/blob/main/docs/research/vector-path.md)) | Yes: "`vec1` keeps the float vector and, with an index, the codes as well" (same note) | SQLite journal or WAL | SQL | IVFADC with OPQ; 32-bit float elements only, other element types and a graph index are listed as future work ([vec1 page](https://sqlite.org/vec1.html)) | SQLite project (public domain, claim; not checked) |
| LanceDB and Lance | Index files beside the data files, versioned (claim) | Index files hold codes; data files hold the vectors | A new table version per commit (claim, not read here) | Deletion vectors (claim, not read) | `IVF_RQ` in `lance-index/src/vector/bq/` (RaBitQ, default 5 bits, `validate_rq_num_bits`, dimension divisible by 8), also PQ, SQ | Apache-2.0 |
| Qdrant segment | Own segment files (`lib/segment`, `vector_storage`), collection-level `wal` crate | The segment stores the vectors; the quantized copy sits beside them | Its own write-ahead log, not a host's | Marks, then the optimizer rewrites segments | Binary `OneBit`, `TwoBits`, `OneAndHalfBits`, scalar, product, and a `turboquant` module (`lib/quantization/src`) | Apache-2.0 |
| Lucene 10 HNSW (`Lucene104ScalarQuantizedVectorsFormat`) | Immutable segment files (`.veq` quantized vectors, `.vemq` metadata) | The raw vectors are kept in a second file, "only read back to rescore" (`rescoreOnly`) | Segment commit, no per-write log inside the format | Live-docs bitmap; merge drops dead rows | Single bit (query at 4 bits) up to 8 bits per dimension | Apache-2.0 |
| OpenSearch k-NN, FAISS engine | A FAISS file per segment | Not read | Not read | Not read | Whatever FAISS offers | Apache-2.0 (repository license) |
| DuckDB vss | See the section above | Yes (USearch) | Whole index serialized at checkpoint, also into the WAL | Marks, compaction pragma | f32 only ("Only vectors consisting of `FLOAT`s") | MIT |

(inferred) Only three of these keep the full vector out of the index (`vchordrq` with `rerank_in_table`, pgvectorscale SBQ, and Lance with its separate data files), and only the first two do it while writing through the host's own log. Both are PostgreSQL-only because their page and log code is PostgreSQL's `GenericXLog`.

## Embeddable libraries that could be adapted

| Library | Runs without its own copy of the vectors | Incremental state | Delete and id reuse | Code widths | License | Adoption |
|---|---|---|---|---|---|---|
| USearch 2.26.6 | No. `vectors_lookup_` holds them. `exclude_vectors` drops them from the file only. The core `index_gt` is templated on the metric, so a metric that looks vectors up by slot is possible (inferred, not tried) | No. `save_to_stream`, `load_from_stream`, or a read-only `view` | `remove` marks and a ring of `free_keys_` reuses slots | f32, f16, bf16, i8, b1 | Apache-2.0 | 4.4k stars, 2023-02, release 2026-10-25; crates.io `usearch` 2.0M downloads, 74 dependents. `main` is a 3.0.0-rc.1 rewrite whose dense headers differ; the figures above are from the 2.26.6 tag |
| FAISS 1.16.1 | `IndexRefine` asks `refine_index->compute_distance_subset`, so a custom `Index` subclass can serve distances from outside (inferred). IVF stores codes in `InvertedLists`, which the host can subclass (`get_codes`, `get_ids`, `add_entry`, `update_entry`, `resize` are virtual) | Per list through the subclass, if the host implements it. `IndexHNSW` serializes as a whole through `IOWriter` | `IndexIVF::remove_ids` exists. `IndexHNSW.h` declares no `remove_ids` | `IndexIVFRaBitQ` `nb_bits` 1 (sign) to 9 (`RaBitQuantizer.h`), PQ, SQ4/6/8, fp16, bf16; also `IndexIVFRaBitQSSD` (codes split between memory and a file) | MIT | 42k stars, 2017, release 2026-12-04. C++ with a limited C API, large build |
| hnswlib 0.9.0 | No. The vector sits in the level-0 block (`size_data_per_element_ = size_links_level0_ + data_size_ + sizeof(labeltype)`) | No. `saveIndex` writes the whole | `markDeleted`, `allow_replace_deleted` reuses slots | Float and whatever a `SpaceInterface` computes | Apache-2.0 | 5.4k stars, 2017, release 2026-03-28 |
| hnsw_rs 0.3.5 | No | No. Whole dump (existing survey, [ECOSYSTEM.md](71-rust-pilot/ECOSYSTEM.md)) | No delete (same survey) | None | MIT or Apache-2.0 | crates.io 1.7M downloads, 94 dependents; one main author; repository `hnswlib-rs`, last push 2026-11-25 |
| DiskANN (Rust rewrite) 0.64.0 | Yes in design: `DataProvider`, `SetElement`, `Delete` traits and accessor traits (`diskann/src/graph/compat.rs`, `glue.rs`) let the host own element storage and neighbor lists. `diskann-garnet` implements them over a host key-value store with read, write, and read-modify-write callbacks, and stores terms `Vector` and `Neighbors` in the host (`src/provider.rs`). With quantization on, "the full precision vectors are still stored in order to rerank" (its README) | Yes: node-level writes through the provider | Logical `delete`, with later storage release; internal ids assigned by the provider | `diskann-quantization`: `spherical` (RaBitQ-style, cites the RaBitQ paper), `scalar`, `product`, `minmax`, `binary` | MIT | 2.0k stars (microsoft/DiskANN), Rust crate since 2025-08, 805k downloads, 8 dependents, release 2026-12-11, active |
| RaBitQ-Library (VectorDB-NTU) 0.10.1 | A quantizer you can link alone ("link only the core and FastScan components into your own engine, as zvec does") | Per vector codes | Not read | 1 to 9 bits, extended RaBitQ | Apache-2.0 | 304 stars, 2025-06, pushed 2026-12-17, developed with the RaBitQ authors (claim) |
| gaoj0017/RaBitQ | Reference of the first paper, C++ | n/a | n/a | 1 bit plus extended code | Apache-2.0 | 257 stars, 2024-04, last push 2026-04 |

(inferred) The adoption of each is real, but none of the five that hold their own vectors was built for a host that owns the rows. DiskANN is the exception in its interface, and it is a graph only: there is no IVF with 1-bit scan, which matters for the small-memory targets that RaBitQ serves best.

## Verdict table

"Duplicate-free" means R1. "Host log" means R2. Cost is the work to make the candidate serve the host with R1 to R4, in rough order of size: low (days), medium (weeks), high (months), or not possible.

| Candidate | HumemDB / SQLite | ArcadeDB (downcalls only) | Duplicate-free | Host log | Adaptation cost and why |
|---|---|---|---|---|---|
| VectorChord | No (PostgreSQL pages) | No | Yes (`rerank_in_table`) | Yes, on PostgreSQL | Not possible to copy (AGPL or ELv2). Design to read only. Useful if ArcadeDB's PostgreSQL work (#15447) ever wants a PostgreSQL-side index, which is outside this survey |
| pgvectorscale | No | No | Yes (SBQ) | Yes, on PostgreSQL | Permissive license, so its page layout and SBQ can be read and borrowed. High to port: Rust through `pgrx`, tied to PostgreSQL's buffer API |
| pgvector | No | No | No | Yes | Reference for the vacuum and delete protocol only |
| `vec1` | HumemDB's default today | No | No (own float copy) | Yes (SQLite) | Not an adaptation: it is the baseline of #502 |
| sqlite-vec `main` | Possible | No | No (the `vec0` table owns vectors) | Yes (SQLite) | Pre-release, no clear support policy; fixes the vector in its own table |
| DiskANN Rust | Medium: write a provider over SQLite blobs in process | High: its provider is `async` and calls into the host; ArcadeDB needs downcalls only, so the provider would run on the Rust side with the host passing buffers | Yes, if the provider reads rows | Yes, if the provider writes inside the host transaction (not shown by `diskann-garnet`, which uses Garnet's store; not read) | Candidate for the graph. Costs: graph only, async runtime in the library, large dependency set (about 20 crates in the workspace) |
| FAISS IVF-RaBitQ and `IndexRefine` | Medium: C++ build and a subclass of `InvertedLists` that reads and writes SQLite blobs | High: virtual callbacks into the host, no downcall-only mode | Yes (codes in lists, vectors in an external `Index`) | Yes, if the subclass writes inside the host transaction | A real IVF path with 1 to 9 bit RaBitQ. C++ in a Rust and Java deployment doubles the toolchains for every platform of the seven in #649 |
| USearch | Possible but whole-file | Possible but whole-file | No | No (whole serialization) | The vss outcome. Not recommended |
| hnswlib, hnsw_rs | Possible but whole-file | Possible but whole-file | No | No | Same, and no incremental delete in hnsw_rs |
| RaBitQ-Library, gaoj0017/RaBitQ, `diskann-quantization` | Quantizer only | Quantizer only | n/a | n/a | Low: port or depend for the math. Not an index |
| Lucene, Qdrant, Lance | Not embeddable in SQLite or ArcadeDB as an index | Lucene is Java (Apache-2.0) and could serve ArcadeDB as a library, but its segments are immutable files with no host log | No for Lucene (second file of raw vectors), Lance, Qdrant | No | Reference for segment merge and quantization layouts |

## Recommendation

Keep tiervec as the integration layer, and borrow the quantization math and the delete protocol. Do not adopt a library wholesale.

(inferred) Reason: the owner's requirements are about where bytes live and who logs them, and every library read here answers that with its own storage (its own copy of the vectors, whole-index serialization) or with callbacks into the host. The one design that answers it the way tiervec must, the PostgreSQL extensions, has no portable code: VectorChord cannot be copied, and pgvectorscale is tied to PostgreSQL's buffer manager. A tiervec that is "only Rust" is therefore not a duplicate of these libraries; what it adds is the host contract (page interface, transaction boundary, id reuse, rerank batch) for SQLite and Java.

**Borrow, with license OK for Apache-2.0:**

| What | From | License | How |
|---|---|---|---|
| RaBitQ 1 to 9 bit codes, rotation, estimator, FastScan layout | RaBitQ-Library 0.10.1, gaoj0017/RaBitQ | Apache-2.0 | Port with attribution, or read as the oracle for tests |
| A Rust RaBitQ-style quantizer to compare against | `diskann-quantization` `spherical` | MIT | Use as a cross-check, or depend on it if the crate is published and stable (not checked) |
| Page interface and bulk-delete protocol (the host passes a "is this id dead" predicate, the index prunes codes and links) | pgvector `hnswvacuum.c`, pgvectorscale `vacuum.rs` | PostgreSQL License | Reimplement the protocol; the code is tied to PostgreSQL |
| Rerank from the host row, 1 or 2 bit scan codes | pgvectorscale SBQ design | PostgreSQL License | Design reference |
| Provider traits (`DataProvider`, `Delete`) and the `diskann-garnet` precedent | DiskANN | MIT | Design reference for the graph |
| Scalar and product quantization kernels | FAISS | MIT | Reference only; tiervec already has SQ8 and the #642 kernels |

**Do not copy:** VectorChord code (AGPL or ELv2). Read it as a design only, and say so in the notices.

**tiervec must own:**

1. The storage contract: a page or blob interface the host implements (SQLite blobs in process, ArcadeDB pages through buffers passed in), with every write inside the host transaction.
2. Downcall-only operation for ArcadeDB: the core as a state machine that the host feeds with pages and vectors, which none of the libraries read offers.
3. Id reuse, tombstones, and the vacuum protocol, under churn, with the host as the source of truth for liveness.
4. The rerank batch protocol, and the choice of code width per workload (1, 2, 4, 8 bit and the SQ8 plus fp16 layout of #646).
5. Merge and rebuild from codes without reading all the vectors.

One bounded experiment would test the verdict at low cost: implement DiskANN's provider traits over a SQLite blob store in process and compare recall, write cost, and bytes per vector with tiervec on the #502 setup. If it wins on the HumemDB side, tiervec adopts it for the SQLite adapter and keeps its own core for ArcadeDB. This is a measurement to run, not a recommendation to adopt.

## What was not verified

- `docs.vectorchord.ai` could not be reached from this host (TLS error), so VectorChord is read from its code and README only. The default of `rerank_in_table` is `false` in `types.rs`; whether the documentation recommends it was not read.
- OpenSearch k-NN's FAISS engine was not read at all. Its row says only that.
- Qdrant's WAL and optimizer, and Lance's deletion vectors and commit protocol, are claims from their documentation as remembered, not read in code. Lance's allowed bit range was not read (default 5).
- FAISS delete behavior for HNSW is inferred from the header (`remove_ids` is declared in `IndexIVF.h` and not in `IndexHNSW.h`), not from running it.
- USearch `main` (3.0.0-rc.1) was not studied; the figures are for 2.26.6. Whether a custom metric can stand in for stored vectors was not tried.
- hnsw_rs was not re-read; its rows come from the 2026-11-30 survey.
- DiskANN's `diskann-garnet` was read for its callbacks and terms only. Whether its writes are atomic in Garnet, and whether `diskann-quantization` is published on crates.io as a stable crate, were not checked. Bit widths of its `spherical` module were not tabulated.
- `vec1` internals were not read; its row follows HumemDB's note and the vec1 page. The vec1 license was not checked in the source.
- Star counts and download numbers are from 2026-12-17 and move; the star counts were checked against `gh api` `stargazers_count` by script on that day (rounded to the nearest hundred above 1,000).
- Nothing was run: no recall, speed, or size figure for any candidate.

## Sources

Read on 2026-12-17, at the commits of shallow clones: duckdb/duckdb-vss `0583923`, pgvector/pgvector `0deb5b5` (tag 1.0.0 is the newest tag), timescale/pgvectorscale `45cf139`, VectorChord (now `supervc-stack/VectorChord`, formerly `tensorchord/VectorChord`) `0768657`, asg017/sqlite-vec `04d28bd`, unum-cloud/USearch `v2.26.6` and `main` `6c0fe56`, nmslib/hnswlib `ca42672`, VectorDB-NTU/RaBitQ-Library `68724b3`, microsoft/DiskANN `main` (0.64.0), facebookresearch/faiss `d0d21a3`, apache/lucene (`lucene104` codec files), lance-format/lance and qdrant/qdrant (file listings and the quantization sources named above). The existing survey is [71-rust-pilot/ECOSYSTEM.md](71-rust-pilot/ECOSYSTEM.md) and the credibility check is [docs/CREDIBILITY-2026-11-30.md](../docs/CREDIBILITY-2026-11-30.md).

| Project | Stars | License (GitHub) | Created | Release or tag |
|---|---|---|---|---|
| pgvector | 24.1k | PostgreSQL | 2021-04 | 1.0.0 (tag) |
| pgvectorscale | 3.2k | PostgreSQL | 2023-07 | 0.9.1, 2026-09-04 |
| VectorChord | 1.8k | AGPL-3.0 or ELv2 (GitHub says NOASSERTION) | 2024-09 | 1.1.1, 2026-02-28 |
| sqlite-vec | 8.3k | Apache-2.0 or MIT | 2024-04 | v0.1.9, 2026-03-31; `v0.1.10-alpha.4` pre-release |
| LanceDB / Lance | 12.1k / 7.5k | Apache-2.0 | 2023-02 / 2022-07 | active, pushed 2026-12-17 |
| Qdrant | 36.1k | Apache-2.0 | 2020-05 | active |
| Lucene | 3.6k | Apache-2.0 | 2021-02 (GitHub mirror) | 10.6.1 |
| OpenSearch k-NN | 234 | Apache-2.0 | 2021-04 | active |
| duckdb-vss | 270 | MIT | 2024-01 | active |
| USearch | 4.4k | Apache-2.0 | 2023-02 | v2.26.6, 2026-10-25 |
| FAISS | 42.1k | MIT | 2017-02 | v1.16.1, 2026-12-04 |
| hnswlib | 5.4k | Apache-2.0 | 2017-07 | v0.9.0, 2026-03-28 |
| DiskANN | 2.0k | MIT | 2020-06 | v0.64.0, 2026-12-11 |
| RaBitQ-Library | 304 | Apache-2.0 | 2025-06 | 0.10.1 |
| gaoj0017/RaBitQ | 257 | Apache-2.0 | 2024-04 | none |
