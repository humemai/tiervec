# Reuse survey: can an existing project replace the tiervec core?

Research note of 2026-12-18 for [#723](https://github.com/humemai/tiervec/issues/723). **A recommendation, not a decision.** It reads documents and code only: nothing was built or run, and no third-party code was executed. The hands-on test of DiskANN on SQLite is a separate step of #723 and is not covered here.

It builds on the [host-integrated index survey](https://github.com/humemai/tiervec/blob/main/research/host-integrated-index-survey-20261217.md) of 2026-12-17, the [Rust ecosystem page](https://github.com/humemai/tiervec/blob/main/research/71-rust-pilot/ECOSYSTEM.md), and [#607](https://github.com/humemai/tiervec/issues/607). It does not repeat their tables. It adds what they lacked: the 2025 and 2026 projects, the seven needs of #723 for each serious candidate, and evidence on long streams of updates and deletes, which is what agent memory does all day.

## Answer

- **No project meets needs 2 to 4 and also shows stable recall under churn.** Since the edit of #723 on 2026-12-18, need 1 (store the full vector once) is a preference and a second copy on disk is acceptable, so I judged every candidate on needs 2 to 4 first and priced the second copy separately. By the rule written in #723, tiervec keeps its own core and takes parts from others.
- **Several projects use the same staging idea tiervec has: search the newest rows exactly, index them later.** LadybugDB, Lance, SurrealDB, and Marmot do this (Marmot and Lance with IVF-style indexes, the others with a graph); LadybugDB and Marmot also read the vector from the host's own row. tiervec's exact tail plus sealed graph segments is the same shape, and none of them is portable to SQLite, ArcadeDB, and HumemDB at once.
- **SQLite's own `vec1` is a serious option under the new rule.** It keeps the full vector in its base table on disk (3,072 bytes per row at 768 dimensions, 307 MB per 100,000 rows) and only small codes in its index, with no second full copy in memory. Needs 3 and 4 hold by construction. What it lacks for agent memory is training, drift handling, and measured recall after many writes. See [vec1 without its second copy](#option-keep-vec1-and-drop-its-second-copy).
- **The one real chance to replace part of the core is DiskANN (Rust, MIT).** Two independent teams already build on it through its provider interface (vectorlite over SQLite, SurrealDB over a key-value store). Whether it should carry the graph is what the hands-on test decides.
- **The strongest case against tiervec is not another library. It is no index at all.** The authors of a libSQL DiskANN port gave up and recommend exact scan below 100,000 vectors. Agent memory is assumed to be mostly small collections ([#263](https://github.com/humemai/tiervec/issues/263): no size from a real deployment is known). See [the case against](#the-strongest-case-against-tiervec).
- **Techniques worth copying** are listed [below](#techniques-worth-copying-even-if-the-core-stays). The most useful: keep the newest rows searchable by exact scan until a background step folds them in (four projects do it), keep deleted nodes as graph bridges until an atomic rebuild (vectorlite), and guard against record-id reuse (a SQLite agent-memory project hit exactly that).

## The seven needs

From #723, used as column heads below.

| # | Need |
|---|---|
| 1 | Preferred, not required: full vectors stored once, in the database's own table. Otherwise: disk and memory the second copy takes, and whether the index can keep only small codes |
| 2 | Adds, updates, and deletes are visible at once, and recall stays high after many of them |
| 3 | Follows the database's transactions: rollback or crash leaves rows and index in agreement |
| 4 | Runs inside the process, small, little memory (a second full copy in memory is not acceptable) |
| 5 | Search speed close to FAISS HNSW at equal recall |
| 6 | Filters, and thousands of small collections on one machine |
| 7 | Reusable license, active project, interface that does not change often |

Need 1 is a preference, so its cell says whether the vector is stored once and the [cost table](#what-a-second-copy-costs) prices the copy. Verdicts: **yes**, **no**, **partly**, **nf** (not found: I looked and the sources do not say). Every verdict links to the line, page, or issue it rests on. A verdict from a project's own text (a vendor claim) is marked `(claim)` in the notes below the table, and nothing here is a measurement of mine.

## Candidates against the needs

| Candidate | 1 | 2 | 3 | 4 | 5 | 6 | 7 |
|---|---|---|---|---|---|---|---|
| vectorlite DiskANN backend (SQLite extension) | [partly][vl-own] | [no][vl-defer] | [yes][vl-pr] | [partly][vl-build] | [partly][vl-lat] | [partly][vl-filter] | [partly][vl-never] |
| libSQL DiskANN (SQLite fork) | [no][ls-node] | [partly][ls-del] | [partly][ls-2289] | [partly][ls-fork] | [no][sd-readme] | [partly][ls-2212] | [partly][ls-rel] |
| LadybugDB HNSW (embedded graph DB) | [yes][lb-scan] | [partly][lb-tail] | [partly][lb-323] | [yes][lb-embedded] | [nf][lb-nf] | [partly][lb-1677] | [partly][lb-1010] |
| SurrealDB DiskANN | [no][sr-elem] | [partly][sr-pending] | [yes][sr-pending] | [no][sr-7337] | [nf][sr-nf] | [no][sr-7372] | [no][sr-license] |
| hannoy and arroy (LMDB) | [no][hn-readme] | [partly][hn-build] | [partly][hn-lmdb] | [yes][hn-readme] | [nf][hn-nf] | [yes][hn-filter] | [partly][hn-young] |
| Lance as a library | [partly][la-orig] | [partly][la-unindexed] | [no][la-txn] | [yes][la-embedded] | [nf][la-nf] | [partly][la-filter] | [yes][la-active] |
| DiskANN Rust (documents only) | [partly][dk-provider] | [partly][dk-delete] | [nf][dk-nf] | [partly][dk-async] | [nf][dk-nf] | [partly][dk-filter] | [partly][dk-churn] |
| Qdrant Edge | [no][qe-doc] | [nf][qe-doc] | [nf][qe-doc] | [yes][qe-doc] | [nf][qe-doc] | [nf][qe-doc] | [partly][qe-doc] |
| zvec | [no][zv-readme] | [nf][zv-nf] | [no][zv-789] | [yes][zv-readme] | [nf][zv-nf] | [partly][zv-readme] | [partly][zv-readme] |
| turbovec | [partly][tv-readme] | [partly][tv-readme] | [no][tv-readme] | [yes][tv-readme] | [nf][tv-readme] | [partly][tv-readme] | [yes][tv-readme] |
| Intel SVS | [no][svs-dyn] | [partly][svs-dyn] | [no][svs-dyn] | [yes][svs-dyn] | [partly][svs-bench] | [nf][svs-dyn] | [partly][svs-lic] |
| SQLite `vec1` as it is | [partly][v1-copy] | [partly][v1-drift] | [yes][v1-xsync] | [yes][v1-copy] | [nf][v1-nf] | [partly][v1-filter] | [partly][v1-prov] |
| USearch | [partly][us-copy] | [partly][us-copy] | [no][us-copy] | [yes][us-copy] | [nf][us-copy] | [nf][us-copy] | [partly][us-copy] |
| Marmot vector index (Go, SQLite) | [yes][mm-page] | [partly][mm-page] | [partly][mm-page] | [partly][mm-page] | [nf][mm-page] | [no][mm-page] | [partly][mm-page] |
| MariaDB vector index | [no][ma-how] | [nf][ma-how2] | [yes][ma-how] | [no][ma-how] | [nf][ma-how] | [no][ma-how] | [no][ma-how] |

Notes that change the meaning of a cell:

- **vectorlite** (feature PR [#59](https://github.com/1yefuwang1/vectorlite/pull/59), merged 2026-11-25, `main` only, never released). Need 1 is "partly": the virtual table is the only store of the vector (its `entries` shadow table), so it is stored once only if nothing else in the database holds it. Need 2 is "no": ingest writes vectors but builds no graph, and a new row does not appear in `knn_search` until a maintenance job publishes a new graph generation. Need 3 is "yes (claim)": the PR lists rollback, savepoint, and reopen tests, and a private journal trick so one statement rolls back as a unit; I did not run them. Need 4 is "partly": the PR reports 32.14 MiB peak memory for a 288.90 MiB database, but that is a fresh query process in a controlled fixture. A build copies the frozen snapshot into owned RAM ([doc][vl-build]), which is a second full copy in memory while it runs.
- **libSQL.** The extracted DiskANN code was benchmarked by others: recall fell from 97% at 10,000 vectors to near zero at 100,000 with the default 4 KB block, and 40 KB blocks fixed recall but made a 7.5 GB index and builds over an hour ([sqlite-diskann README][sd-readme]). That project is archived and is a port, so it is evidence about the algorithm in SQLite blobs, not about libSQL's current code. tiervec's own churn study recorded 877 s to load 100,000 rows into libSQL in one run ([#632][churn-632]).
- **LadybugDB.** Need 1 is "yes" because the index re-reads each embedding from the node table and keeps graph edges in two relation tables. Optional quantized copies are a separate table. The source is MIT but it is C++ written against LadybugDB's table, WAL, and transaction classes.
- **SurrealDB** is licensed under BSL 1.1 (Change Date 2030-01-01), so its code cannot be copied into Apache-2.0 tiervec. Its design can.
- **Lance.** The index stores quantized codes and the original vectors stay in the data files, so the vector is in the index only as a code. But the table is Lance's, not the host's.
- **DiskANN** row is from documents and the code layout only, as agreed. Need 3 is "nf" because the library leaves storage and transactions to the provider.
- **Qdrant Edge.** Every cell points to the one documentation page I could read, which says little: it is in beta, in process, and owns its vector storage. Updates, durability, and license are not stated there.
- **turbovec.** An exact scan over 2-bit or 4-bit codes, so "visible at once" holds and there is no graph to degrade, but recall against the original vectors is limited by the codes (its README reports a recall@1 of 0.572 on GloVe at 2 bits), and I found no figure for churn. It writes its own file (atomic rename, incremental sync). The README does not say whether originals are kept; I read it as codes only.
- **Intel SVS.** The open source part leaves out the LVQ and LeanVec compression, which is proprietary and Intel-only.
- **vec1** row: the cells rest on [VEC1-INTERNALS.md](VEC1-INTERNALS.md), which I read from `vec1.c` of SQLite 3.54.1. Need 2 is "partly": rows are in the base table at once and in the index at commit, but there is no drift handling and no recall figure after many writes. Need 3 is "yes": index rows are ordinary shadow-table rows written in `xSync`, savepoint, and release.
- **USearch** (v2.26.6, read on 2026-12-17): the index holds a copy of every vector; `save`, `load`, and read-only `view` are whole-file, so need 3 fails whatever the element type.
- **Marmot** keeps derived state in side files beside the SQLite database, updated after commit. If that step fails the index is marked dirty and not served.

## What a second copy costs

Sizes use 768 dimensions: a float32 vector is 3,072 bytes (3.07 MB per 1,000 rows, 307 MB per 100,000), an int8 code 768 bytes (76.8 MB per 100,000), a 1-bit code 96 bytes (9.6 MB per 100,000). The question for each is the one #723 now asks: how much disk and memory the copy takes, and can the index keep only small codes.

| Candidate | Copy on disk | Copy in memory | Only small codes? |
|---|---|---|---|
| SQLite `vec1`, PQ, OPQ, or BQ | Full float32 vector in `t_base`, plus codes in `t_idx` ([VEC1-INTERNALS][v1-copy]) | None: rows are read through SQLite's page cache; the model and centroids are in memory | Yes for the index; the base copy stays for rerank, delete, and rebuild |
| SQLite `vec1`, no quantizer | One copy, in `t_idx`; the base row holds a bucket number | None | Not applicable |
| USearch | One copy in the saved file | The whole index including vectors is in memory; `view` maps a file read-only | Element types f16, i8, and b1 shrink the copy 2x, 4x, and 32x; no rerank from the host is built in ([survey of 2026-12-17][us-copy]) |
| hannoy and arroy | Full vectors in LMDB | Memory-mapped pages, not a private copy | README lists quantized counterparts of the metrics; I did not read whether the graph can run on codes with rerank from the host ([README][hn-readme]) |
| zvec | Own forward store plus index files | Not read | README lists PQ4, PQ8, OPQ, and RaBitQ ([README][zv-readme]); whether originals can be dropped is not stated |
| Qdrant Edge | Own vector storage | Not stated | Not stated on the page I could read ([docs][qe-doc]) |
| libSQL | Vector in each node block, and compressed neighbour vectors in every edge slot ([`nodeEdgesMetadataOffset`][ls-edge]) | Per search | No; the base column holds the vector as well |
| vectorlite DiskANN | One vector in `entries`, plus 4-bit, 8-bit, or PQ navigation codes ([doc][vl-own]) | The query keeps a small workspace; a build holds a full snapshot in RAM ([doc][vl-build]) | Navigation codes yes, stored vector stays float32 |
| SurrealDB DiskANN | Element payloads, plus the record's own vector ([`mod.rs`][sr-elem]) | Full graph and vector copies in process RAM, no cap ([#7337][sr-7337]) | I8 type exists; not read further |
| Lance | Original vectors in data files, codes in the index ([guide][la-orig]) | Not read | Yes: the index holds codes, originals are read to refine |
| MariaDB | Vector and neighbours in a hidden table ([article][ma-how]) | The graph is a cache | Scale factor per vector is stored beside it ([part II][ma-how2]); format of the vector not stated |

Reading: under the new rule, `vec1`, hannoy, Lance, and libSQL are not excluded for their disk copy. The ones that fail the memory rule are SurrealDB (whole copies in RAM), USearch (the whole index in RAM, and no incremental persistence), and vectorlite during a build.

### Looked at and set aside

| Project | Why it is not a candidate |
|---|---|
| sqlite-vec | Owns the vector in a virtual table (exact scan in the stable release); a baseline of [#502](https://github.com/humemai/tiervec/issues/502) and [#632][churn-632] |
| sqlite-vector (sqliteai) | Exact scan of quantized codes over plain tables; no graph. Same class as turbovec |
| Turso (Rust rewrite) | Only a toy sparse IVF index in the tree I read ([`toy_vector_sparse_ivf.rs`][turso-toy]); the shipping ANN index is libSQL's |
| hnswlib, FAISS HNSW | Whole-index save and a copy of every vector, as the [2026-12-17 survey](https://github.com/humemai/tiervec/blob/main/research/host-integrated-index-survey-20261217.md) shows |
| Knowhere (Milvus) | Immutable build, serialize, load; deletes are a bitset passed at search time ([`index_node.h`][kh-node]) |
| duckdb-vss | Whole index rewritten at each checkpoint (read on 2026-12-17) |
| pgvector, pgvectorscale, VectorChord | PostgreSQL page and log API; VectorChord is AGPL-3.0 or Elastic License 2.0 |
| Redis vector sets, RediSearch | A server with its own in-memory copy; not embeddable in a host database. I did not read the 97 KB page in full |

## Evidence under long streams of updates and deletes

This is what #723 asks to weigh most. Almost none of it is a recall-over-time measurement; most is bug reports, which are the honest evidence here: nobody publishes a recall-over-time curve for an embedded index inside a transactional store.

| Project | What the sources show |
|---|---|
| Cosmos DB (DiskANN, VLDB 2025) | In-place delete plus a background process that removes leftover edges kept recall higher than just dropping deleted points: 1 to 3 points on the expiry runbooks, up to 20 points on the clustered one. Graph updates run outside the user transaction. The index holds quantized codes and adjacency lists as index terms, and full-precision vectors are read about 50 times less often; the paper leaves unclear to me whether a full vector is also a second copy outside the document ([paper, sections 1, 3.4 and 4.5][cosmos]). Closed source |
| vectorlite | The authors found that approximate in-place delete "can miss a directed incoming edge and isolate live nodes", so it keeps deleted vectors and their edges until an atomic rebuild of the live graph. Rebuild needs temporary disk space and "can cost a full rebuild"; no background maintenance ([PR #59][vl-pr]). No recall-over-time curve; the smoke test is 200 vectors |
| libSQL | Delete unlinks the node from its own neighbours only ([`diskAnnDelete`][ls-del]). Open: [#2197](https://github.com/tursodatabase/libsql/issues/2197) deleting one of two identical vectors can make both unfindable, [#2289](https://github.com/tursodatabase/libsql/issues/2289) unqualified DELETE leaves shadow rows and breaks the next insert, [#2360](https://github.com/tursodatabase/libsql/issues/2360) a prepared statement can drop the index |
| LadybugDB | Deleted rows are skipped at search; an update re-inserts the node ([`update`][lb-update]). Closed after fixes: [#323](https://github.com/LadybugDB/ladybug/issues/323) WAL crash on restart after a failed HNSW ingest, [#896](https://github.com/LadybugDB/ladybug/issues/896) setting a vector on a NULL row leaves the WAL unreplayable, [#940](https://github.com/LadybugDB/ladybug/issues/940) heap corruption on insert plus checkpoint. Open: [#1023](https://github.com/LadybugDB/ladybug/issues/1023) inserts after create use cosine whatever the index metric |
| SurrealDB | Pending queue merged with the graph at search, compaction in the background. Issues from that design: [#7693](https://github.com/surrealdb/surrealdb/issues/7693) reads scan all pending ranges so a write backlog slows queries (open), [#7683](https://github.com/surrealdb/surrealdb/issues/7683) compaction blocked searches (closed), [#7732](https://github.com/surrealdb/surrealdb/issues/7732) write conflict in an explicit transaction (open) |
| hannoy | Deletes patch gaps from the deleted node's neighbours inside `build`, as in DiskANN ([`writer.rs`][hn-build]). Delete handling was an open item ([#38](https://github.com/nnethercott/hannoy/issues/38)) now closed; no churn recall figure |
| SQLite `vec1` | New rows are quantized against the frozen model (nearest old centroid) and appended to a bucket; nothing measures drift or triggers retraining; `rebuild` rewrites the whole index under the write lock ([VEC1-INTERNALS][v1-drift]). No recall-over-time figure was found; the churn study [#632][churn-632] is where it will be measured |
| Lance | Appended rows are searched exactly "while unindexed search cost grows" until `optimize_indices`; stale index entries are excluded ([guide][la-unindexed]) |
| DiskANN Rust | In-place delete methods exist ([`inplace_delete.rs`][dk-delete]); open issues [#1553](https://github.com/microsoft/DiskANN/issues/1553) deletes in the main algorithm and [#1153](https://github.com/microsoft/DiskANN/issues/1153) delete must not read the deleted vector |
| Intel SVS | Soft delete, then `consolidate` and `compact` renumber ids; "stable recall" is Intel's claim from plots ([docs][svs-dyn]) |
| An agent-memory store on SQLite (hippo-memory, PR 961) | In-memory HNSW built from the SQLite vector table, rebuilt after more than 10% stale. Review comments on the PR say a deleted rowid that SQLite hands out again can leave the graph holding the old vector ([PR #961][hippo]) |
| Research | IP-DiskANN ([arXiv 2502.13826](https://arxiv.org/abs/2502.13826)) claims stable recall over long update streams without batch consolidation. A December 2025 paper ([arXiv 2512.06200](https://arxiv.org/abs/2512.06200)) says the field lacks a standard way to evaluate deletion in graph indexes and splits methods into logical, physical, and reconstruct. SPFresh ([arXiv 2410.14452](https://arxiv.org/abs/2410.14452)) updates a partition index in place; its partition metadata stays in memory. I read the abstracts and, for Cosmos, the paper text; not the IP-DiskANN or SPFresh code |

## Shortlist

At most three. None replaces the core outright.

### 1. DiskANN Rust (microsoft/DiskANN, MIT)

- **Why.** The only maintained library whose interface was designed for storage it does not own, with in-place delete, quantizers, and a label-filter crate. Two unrelated adopters pin it through that interface ([vectorlite][vl-pr], [SurrealDB][sr-dep]).
- **Use.** As a dependency for the graph tier, possibly the whole graph, with tiervec keeping the exact tail, the host contract, and the adapters.
- **Cost to adapt.** A provider over each host (SQLite blobs in process is a few weeks by vectorlite's example). The interface is async and calls into the host, which does not fit the ArcadeDB downcall-only design without a state-machine front end ([2026-12-17 survey](https://github.com/humemai/tiervec/blob/main/research/host-integrated-index-survey-20261217.md)). The version moves fast: vectorlite pins 0.60.0, SurrealDB runs a fork at 0.61.0, the release today is 0.64.0.
- **Gain.** Graph and delete algorithms maintained by Microsoft, RaBitQ-style quantizers, less of our own kernel work (the bit-exact two-build rule goes away with Java).
- **Lose.** Control of the segment format and of Java and Rust bit parity; a large dependency set; today's merge, tombstone, and id-epoch design would sit around a graph that has its own idea of deletion. Delete quality is the open point: vectorlite found the one-hop method isolates live nodes.
- **Decided by** the hands-on test of #723, not by this note.

### 2. SQLite `vec1`, as it is (public domain)

- **Why.** It is already inside SQLite's transactions, small, and in HumemDB today. Under the new rule its disk copy is acceptable and it holds no second full copy in memory.
- **Use.** As a dependency, or as the SQLite arm that tiervec's adapter has to beat. The [churn study #632][churn-632] decides it.
- **Cost to adapt.** None for use. A patch to drop the second copy is the next section.
- **Lose.** Training and drift handling: the user must train and rebuild, nothing detects drift, a rebuild holds the write lock, and recall after many writes has not been measured. It is IVF-style, so a selective filter loses recall silently ([VEC1-INTERNALS][v1-filter]).
- **Gain.** No code to maintain for the SQLite host.

vectorlite's DiskANN backend is left off the shortlist: new rows are invisible until a rebuild publishes them (need 2), and a build copies a full snapshot into RAM. Its techniques stay in the table below.

### 3. LadybugDB's HNSW (MIT, C++): copy the design

- **Why.** It is the existing code that matches tiervec's own pattern: vector read from the host's table (need 1), graph edges in the host's tables inside its WAL (need 3), newest rows scanned exactly until checkpoint (need 2). tiervec's [SQLite adapter design](SQLITE-ADAPTER-DESIGN.md) has the same shape.
- **Use.** Copy techniques only. The code is tied to LadybugDB's table, WAL, and transaction classes.
- **Cost.** Reading time, plus a test list built from its closed bugs (#323, #896, #940), which are the crash cases a store-once index must survive.
- **Gain.** A second implementation to check tiervec's design against. **Lose** nothing, since nothing is adopted.

## What each shortlisted route would change against tiervec today

| | Keep tiervec core | DiskANN graph inside tiervec | Use `vec1` as it is |
|---|---|---|---|
| Store once in the host row | yes (SQLite adapter, `create_over`) | yes if the provider reads the row | no: disk copy of 3,072 bytes per row at 768 d, nothing extra in memory |
| New rows visible at once | yes (exact tail) | yes, because the tail stays ours | in the base table at once, in the index at commit |
| Rollback and crash | ours, tested (see [STATUS](STATUS.md)) | ours around theirs | SQLite's |
| ArcadeDB and HumemDB too | yes | needs a front end for downcall-only | HumemDB only |
| Maintenance load | all ours | graph and quantizers theirs | SQLite project's; training and drift are the caller's |

## Option: keep vec1 and drop its second copy

The question: could `vec1` read the full vector from the user's existing table, as FTS5 does with an external content table? Read from `ext/vec1/vec1.c` of SQLite 3.54.1 (13,110 lines, SHA-256 starting `a38c6227`), the file [VEC1-INTERNALS.md](VEC1-INTERNALS.md) describes. Nothing was patched or run. The line counts below are my estimate from reading, not from a draft patch.

**Where the base table is touched.** `t_base` is created at line 5508 with `id`, `vector`, and the metadata columns. It is read at 5903 (scan), 5916 and 9251 (lookup by id, used to rerank), 9136 (exact distance query), 9221 and 9226 (cursor scan and rowid lookup), 11175 (rebuild), and 12311 (integrity check). It is written at 5902 (insert), 5925 (`DELETE ... RETURNING vector`, which supplies the vector needed to find the index entry on delete), 5938, 5941, and 5947 (updates), through `vec1UpdateBase` (11058), `vec1UpdateBaseRows` (11107), `vec1FlatToNone` (11288), the insert at 11837, and `vec1DeleteByRowid` (11626). It is renamed at 11909 and dropped at 5556.

**Could a view stand in?** For reads, partly. Every read is `SELECT * FROM t_base` with `WHERE id=?` or a distance expression over `vector`, so a view with the columns `id`, `vector`, and the metadata would answer them, except the lookup `WHERE rowid=?` at 9226, which a view cannot serve (views have no rowid). For writes, no: the index is maintained inside `xUpdate` (11747), which runs only when the user writes to the virtual table `t`. Rows written straight to the user's table never reach it, so a content option needs a way to tell the index about changes, which is what FTS5's triggers and `'delete'` command do.

**What a patch would have to do** (all estimates):

| Part | Change | Lines |
|---|---|---|
| Option on create (`content=` style), connect, rename, drop | Parse, store in the config table, never create, rename, or drop the user's table | 40 to 80 |
| Read statements | Point the 6 read sites at the source (a table or view name) | 30 to 60 |
| Write path | In `xUpdate`, skip the base-table writes; add commands to add or remove one id, the delete command taking the old vector, as FTS5 does | 100 to 200 |
| No-quantizer (flat) mode | Refuse: it overwrites `vector` with a bucket number (11080 to 11095, 11837) | 10 to 20 |
| Integrity check, rebuild | Compare against the source, read the source on rebuild | 40 to 80 |
| Tests and docs | | 150 or more |

About 300 to 500 lines of C in `vec1.c`, plus tests. Updates and deletes: an update is a delete of the old row followed by an insert, so the old vector must be given to the index before the user's row changes (a `BEFORE` trigger or an explicit old value). Transactions would stay SQLite's, because index rows are staged per connection and flushed in `xSync`; the new risk is a missed trigger leaving the index and the table apart, which an integrity check would have to catch.

**License and the SQLite project.** The file's header dedicates it to the public domain, as SQLite does ([copyright page][v1-copyright]). SQLite is "open-source but not open-contribution": it takes outside patches only from people who have signed a public domain affidavit, and the maintainers may rewrite a proof-of-concept patch from scratch. A patch would therefore live as our fork, or go upstream as a proposal. I found nothing from the SQLite developers about external content or a second copy: the [Vec1 update thread][v1-forum] (Dan Kennedy, 2026-03-30) covers SIMD, tests, and performance, and the [roadmap][v1-road] lists a graph index, other element types, partition keys, dot product, byte order, and threads. It lists nothing like this. My forum search was incomplete (the site search page returned no usable results), so "nothing found" is not "nothing said".

**Is it worth it?** Under the new rule the saving is disk only: 3,072 bytes per row at 768 dimensions, 307 MB per 100,000 rows, none in memory. For the agent-memory sizes this survey assumes that is small, and it costs a fork of a young component (version 0.8, header format version 4) to maintain. My reading is no: use `vec1` as it is and spend the effort on what it lacks.

**What `vec1` lacks for agent memory** ([VEC1-INTERNALS.md](VEC1-INTERNALS.md)):

- **Training.** The index does nothing until the caller trains on a sample and runs `rebuild`. Before that, search is an exact scan, which is correct and slow.
- **Drift.** Centroids and codebooks are fixed by the model. New rows join the nearest old centroid, so buckets grow unevenly and quantization error grows if the data moves. Nothing measures it or triggers retraining; `rebuild(NULL)` re-encodes with the same model.
- **Rebuild cost.** A rebuild is one transaction that rewrites the whole index under the write lock. No incremental model update.
- **Recall after many writes.** Not measured by anyone I found; tiervec's own study ([#632][churn-632]) is the first.
- **Filters.** Metadata is filtered inside the probed buckets without widening the probe, so a selective filter loses recall silently.

## The strongest case against tiervec

1. **Exact scan may be enough.** The team that ported libSQL's DiskANN to a standalone extension archived it after a week and recommends: "For datasets under 100k, brute-force search builds nearly instantly with perfect recall" ([README][sd-readme]). turbovec shows the exact-scan route can be compact (2 to 4 bits per dimension). Agent memory is, by the use case in #723, many small collections (the size is an assumption, [#263](https://github.com/humemai/tiervec/issues/263)); if most hold under 100,000 vectors, the part of tiervec that needs a graph, merges, and tombstones serves a minority of collections, and has the most bugs to maintain. A scan of codes has no churn problem: no graph to degrade, a deleted row is just gone.
2. **Others converged on the design and share the cost.** Four projects stage new rows in an exact-scan tail or pending queue before indexing them (LadybugDB, Lance, SurrealDB, and Marmot, the last two with non-graph indexes in part), and two build on DiskANN. A small team maintaining its own graph, kernels, formats, and two builds (until Java was removed) carries what Microsoft carries for the library.
3. **tiervec has the larger memory and the unfinished gates.** [ECOSYSTEM.md](https://github.com/humemai/tiervec/blob/main/research/71-rust-pilot/ECOSYSTEM.md) records memory above JVector, prefetching is missing, and the next release waits on the 10,000,000-row gate ([STATUS](STATUS.md)).

My reading: point 1 is the one to test. It does not argue for replacing the core with a library; it argues for measuring, on real agent-memory collection sizes, where exact scan stops being enough and what share of collections is above that line.

## Techniques worth copying even if the core stays

| Technique | From | What it fixes for us |
|---|---|---|
| Newest rows searched by exact scan, folded into the graph in the background | LadybugDB, Lance, SurrealDB, Marmot | Need 2 without graph writes in the user's transaction; tiervec's tail already does this, so the check is the fold-in cost under churn |
| Keep deleted nodes and their edges as bridges, rebuild atomically with fresh ids | vectorlite | Isolated live nodes after one-hop delete; rollback of a failed rebuild |
| In-place delete plus a light background pass for leftover edges | Cosmos DB, IP-DiskANN | Recall after long delete streams (up to 20 points on a clustered stream) |
| Quantized codes in the index, full vectors read only to rerank | Cosmos DB, vectorlite, Lance | Store once with bounded memory (tiervec's SQ8 plus fp16 layout) |
| A private journal write so a multi-write statement rolls back as one unit | vectorlite | Statement-level rollback inside SQLite virtual tables |
| Fail closed on any format or header mismatch; a dirty flag when the index may be stale | vectorlite, Marmot | Crash cases; no stale results served |
| Breadth-first relabel of nodes after a build so neighbour ids are small and local | vectorlite | Fewer pages read per hop |
| Guard against record-id reuse: a deleted id handed out again must not keep the old vector | hippo-memory PR 961 | tiervec already hides old copies by version ([STATUS](STATUS.md)); add this as a named test |
| Test list from other projects' closed bugs | LadybugDB #323, #896, #940; libSQL #2197, #2289 | Duplicate vectors on delete, WAL replay after a failed ingest, unqualified DELETE |

## What I could not verify

- **No speed or recall number of mine.** Need 5 is "nf" for most rows because nobody publishes a comparison against FAISS HNSW at equal recall for these embedded forms. vectorlite's [latency tables](https://github.com/1yefuwang1/vectorlite/blob/cda46a7666b819539d05ff8c607c2d65be83466f/doc/diskann.md) are one author on one laptop.
- **No churn curve** for any embedded candidate. The Cosmos figures are from plots in the paper text and a closed system.
- **Qdrant Edge:** only one documentation page was readable. Its update path, durability, and license are unread. Its size claim (about 11 MB) is from search results, not read in code.
- **MariaDB:** deletes and updates in its vector index are not in the two articles I read; I did not read the server source.
- **Redis vector sets and RediSearch:** not read beyond confirming they are a server.
- **IP-DiskANN and SPFresh:** abstracts and secondary text only; I did not read their code. The IP-DiskANN stable-recall claim is the authors'.
- **hannoy deletion, SVS consolidation, turbovec's license file:** read from README or docs, not from running them. turbovec's README does not name its license; GitHub shows MIT.
- **vec1 patch size** is an estimate from reading, with no draft written. I did not run `vec1` or read its fossil history; the forum search page returned nothing usable, so I read three threads found through the web search.
- **Second-copy sizes** for zvec, Qdrant Edge, and Lance in memory were not read.
- **Whether DiskANN deletes hold recall under agent-memory churn**, and whether its provider can sit over our SQLite adapter: that is the hands-on step of #723.
- Star counts, licenses, and dates below came from `gh api` on 2026-12-18 by a short script in the session, not typed. GitHub shows "other" where it could not classify a license; I read the text only for SurrealDB (BSL 1.1).

## Project facts

| Project | Stars | License | Created | Last push | Latest release |
|---|---:|---|---|---|---|
| [microsoft/DiskANN](https://github.com/microsoft/DiskANN) | 1,985 | MIT | 2020-06 | 2026-12-18 | v0.64.0 (2026-12-11) |
| [1yefuwang1/vectorlite](https://github.com/1yefuwang1/vectorlite) | 360 | Apache-2.0 | 2023-10 | 2026-12-16 | v0.2.0 (2024-08-19) |
| [tursodatabase/libsql](https://github.com/tursodatabase/libsql) | 17,485 | MIT | 2022-09 | 2026-12-16 | libsql-server-v0.24.32 (2025-02-14) |
| [LadybugDB/extensions](https://github.com/LadybugDB/extensions) | 7 | MIT | 2026-03 | 2026-12-13 | none |
| [LadybugDB/ladybug](https://github.com/LadybugDB/ladybug) | 2,027 | MIT | 2025-10 | 2026-12-18 | v0.23.1 (2026-11-29) |
| [surrealdb/surrealdb](https://github.com/surrealdb/surrealdb) | 33,447 | other (see text) | 2021-12 | 2026-12-06 | v4.0.2 (2026-12-04) |
| [nnethercott/hannoy](https://github.com/nnethercott/hannoy) | 89 | MIT | 2025-06 | 2026-11-12 | v0.3.0 (2026-10-22) |
| [meilisearch/arroy](https://github.com/meilisearch/arroy) | 315 | MIT | 2023-11 | 2026-11-10 | v0.8.0 (2026-08-12) |
| [lance-format/lance](https://github.com/lance-format/lance) | 7,465 | Apache-2.0 | 2022-07 | 2026-12-18 | v15.0.0 (2026-11-30) |
| [qdrant/qdrant](https://github.com/qdrant/qdrant) | 36,086 | Apache-2.0 | 2020-05 | 2026-12-18 | v1.20.4 (2026-12-15) |
| [alibaba/zvec](https://github.com/alibaba/zvec) | 16,358 | Apache-2.0 | 2025-12 | 2026-12-18 | v0.9.0 (2026-12-07) |
| [RyanCodrai/turbovec](https://github.com/RyanCodrai/turbovec) | 17,600 | MIT | 2026-03 | 2026-10-07 | none |
| [intel/ScalableVectorSearch](https://github.com/intel/ScalableVectorSearch) | 246 | Apache-2.0 | 2023-05 | 2026-12-18 | none |
| [maxpert/marmot](https://github.com/maxpert/marmot) | 2,839 | MIT | 2022-08 | 2026-09-30 | v2.8.0 (2026-01-26) |
| [MariaDB/server](https://github.com/MariaDB/server) | 8,788 | GPL-2.0 | 2014-05 | 2026-12-18 | mariadb-13.1.2 (2026-11-21) |
| [zilliztech/knowhere](https://github.com/zilliztech/knowhere) | 397 | Apache-2.0 | 2023-08 | 2026-12-18 | v2.6.16 (2026-06-17) |
| [asg017/sqlite-vec](https://github.com/asg017/sqlite-vec) | 8,309 | Apache-2.0 | 2024-04 | 2026-05-18 | v0.1.9 (2026-03-31) |
| [unum-cloud/USearch](https://github.com/unum-cloud/USearch) | 4,435 | Apache-2.0 | 2023-02 | 2026-12-18 | v2.26.6 (2026-10-25) |
| [facebookresearch/faiss](https://github.com/facebookresearch/faiss) | 42,142 | MIT | 2017-02 | 2026-12-18 | v1.16.1 (2026-12-04) |
| [duckdb/duckdb-vss](https://github.com/duckdb/duckdb-vss) | 270 | MIT | 2024-01 | 2026-11-25 | none |
| [pgvector/pgvector](https://github.com/pgvector/pgvector) | 24,059 | other (see text) | 2021-04 | 2026-12-18 | none |
| [timescale/pgvectorscale](https://github.com/timescale/pgvectorscale) | 3,182 | PostgreSQL | 2023-07 | 2026-12-14 | 0.9.1 (2026-09-04) |
| [supervc-stack/VectorChord](https://github.com/supervc-stack/VectorChord) | 1,849 | other (see text) | 2024-09 | 2026-08-06 | 1.1.1 (2026-02-28) |
| [redis/redis](https://github.com/redis/redis) | 78,053 | other (see text) | 2009-03 | 2026-12-18 | 8.12.2 (2026-12-08) |
| [sqliteai/sqlite-vector](https://github.com/sqliteai/sqlite-vector) | 1,246 | Apache-2.0 | 2025-04 | 2026-11-30 | 1.2.0 (2026-11-01) |
| [tursodatabase/turso](https://github.com/tursodatabase/turso) | 25,610 | MIT | 2023-08 | 2026-12-18 | v0.8.4 (2026-11-20) |

## Sources read

Shallow clones read on 2026-12-18 at: vectorlite `cda46a7`, libSQL `ebdb7b6`, SurrealDB `1b73f91`, hannoy `933b357`, arroy `f1b7327`, zvec `bb83592`, DiskANN `993aa9a`, ladybug `8379efa` and extensions `fa77c5a`, Lance `1768179`, Marmot `2a8acbe`, Knowhere `99319e0`, SVS `ec12608`, Turso `81cef35`. Pages: the [Cosmos DB paper](https://arxiv.org/abs/2505.05885) and its [engineering post](https://devblogs.microsoft.com/cosmosdb/azure-cosmos-db-with-diskann-part-4-stable-vector-search-recall-with-streaming-data/), [MariaDB Vector part I](https://mariadb.org/mariadb-vector-how-it-works/) and [part II](https://mariadb.org/mariadb-vector-how-it-works-part-ii/), [Qdrant Edge](https://qdrant.tech/documentation/edge/), [Marmot vector search](https://maxpert.github.io/marmot/vector-search), [turbovec README](https://raw.githubusercontent.com/RyanCodrai/turbovec/main/README.md), [SVS dynamic index](https://intel.github.io/ScalableVectorSearch/python/dynamic.html).

[vl-own]: https://github.com/1yefuwang1/vectorlite/blob/cda46a7666b819539d05ff8c607c2d65be83466f/doc/diskann.md?plain=1#L184-L188
[vl-defer]: https://github.com/1yefuwang1/vectorlite/blob/cda46a7666b819539d05ff8c607c2d65be83466f/doc/diskann.md?plain=1#L10-L17
[vl-pr]: https://github.com/1yefuwang1/vectorlite/pull/59
[vl-lat]: https://github.com/1yefuwang1/vectorlite/blob/cda46a7666b819539d05ff8c607c2d65be83466f/doc/diskann.md?plain=1#L1626-L1640
[vl-filter]: https://github.com/1yefuwang1/vectorlite/blob/cda46a7666b819539d05ff8c607c2d65be83466f/doc/diskann.md?plain=1#L660-L673
[vl-never]: https://github.com/1yefuwang1/vectorlite/blob/cda46a7666b819539d05ff8c607c2d65be83466f/doc/diskann.md?plain=1#L28-L36
[ls-node]: https://github.com/tursodatabase/libsql/blob/ebdb7b6ddaf29d2d4d4a1dbcb8ac9a690a7c115e/libsql-sqlite3/src/vectordiskann.c#L335-L343
[ls-del]: https://github.com/tursodatabase/libsql/blob/ebdb7b6ddaf29d2d4d4a1dbcb8ac9a690a7c115e/libsql-sqlite3/src/vectordiskann.c#L1658-L1723
[ls-2289]: https://github.com/tursodatabase/libsql/issues/2289
[ls-fork]: https://github.com/tursodatabase/libsql
[ls-2212]: https://github.com/tursodatabase/libsql/issues/2212
[ls-rel]: https://github.com/tursodatabase/libsql/releases
[sd-readme]: https://github.com/photostructure/sqlite-diskann/blob/519a4c9/README.md
[churn-632]: https://github.com/humemai/tiervec/issues/632#issuecomment-7844718028
[lb-scan]: https://github.com/LadybugDB/ladybug/blob/8379efa9e107477a08885ee1f4e055d02f0ebe0e/src/storage/table/node_table.cpp#L44-L55
[lb-tail]: https://github.com/LadybugDB/extensions/blob/fa77c5ad47830f7bdde684c816b4a3d3f252f215/vector/src/index/hnsw_index.cpp#L662-L690
[lb-update]: https://github.com/LadybugDB/extensions/blob/fa77c5ad47830f7bdde684c816b4a3d3f252f215/vector/src/index/hnsw_index.cpp#L810-L816
[lb-323]: https://github.com/LadybugDB/ladybug/issues/323
[lb-embedded]: https://github.com/LadybugDB/ladybug
[lb-nf]: https://github.com/LadybugDB/extensions/tree/fa77c5ad47830f7bdde684c816b4a3d3f252f215/vector
[lb-1677]: https://github.com/LadybugDB/ladybug/issues/1677
[lb-1010]: https://github.com/LadybugDB/ladybug/issues/1010
[sr-elem]: https://github.com/surrealdb/surrealdb/blob/1b73f91bc12f462ba6eb9cd792d3e8f3336fb619/surrealdb/idx/src/trees/diskann/mod.rs#L3-L11
[sr-pending]: https://github.com/surrealdb/surrealdb/blob/1b73f91bc12f462ba6eb9cd792d3e8f3336fb619/surrealdb/idx/src/trees/diskann/mod.rs#L1-L11
[sr-7337]: https://github.com/surrealdb/surrealdb/issues/7337
[sr-nf]: https://github.com/surrealdb/surrealdb/tree/1b73f91bc12f462ba6eb9cd792d3e8f3336fb619/language-tests/tests/bench/vector
[sr-7372]: https://github.com/surrealdb/surrealdb/issues/7372
[sr-license]: https://github.com/surrealdb/surrealdb/blob/1b73f91bc12f462ba6eb9cd792d3e8f3336fb619/LICENSE
[sr-dep]: https://github.com/surrealdb/surrealdb/blob/1b73f91bc12f462ba6eb9cd792d3e8f3336fb619/Cargo.toml#L179-L183
[hn-readme]: https://github.com/nnethercott/hannoy/blob/933b3575474c1f653fd60240b4a14e04d3129b1e/README.md?plain=1#L17-L21
[hn-build]: https://github.com/nnethercott/hannoy/blob/933b3575474c1f653fd60240b4a14e04d3129b1e/src/writer.rs#L541-L583
[hn-lmdb]: https://github.com/nnethercott/hannoy/blob/933b3575474c1f653fd60240b4a14e04d3129b1e/README.md?plain=1#L15
[hn-nf]: https://github.com/nnethercott/hannoy/issues/102
[hn-filter]: https://github.com/nnethercott/hannoy/issues/122
[hn-young]: https://github.com/nnethercott/hannoy/releases
[la-orig]: https://github.com/lance-format/lance/blob/1768179a9efa04e3289ebd03cb312a9aadef102d/docs/src/guide/vector_search.md?plain=1#L380-L384
[la-unindexed]: https://github.com/lance-format/lance/blob/1768179a9efa04e3289ebd03cb312a9aadef102d/docs/src/guide/vector_search.md?plain=1#L557
[la-txn]: https://github.com/lance-format/lance/blob/1768179a9efa04e3289ebd03cb312a9aadef102d/docs/src/format/table/transaction.md
[la-embedded]: https://github.com/lance-format/lance
[la-nf]: https://github.com/lance-format/lance/tree/1768179a9efa04e3289ebd03cb312a9aadef102d/docs/src/guide
[la-filter]: https://github.com/lance-format/lance/blob/1768179a9efa04e3289ebd03cb312a9aadef102d/docs/src/guide/vector_search.md?plain=1#L380-L384
[la-active]: https://github.com/lance-format/lance/releases
[dk-provider]: https://github.com/microsoft/DiskANN/blob/993aa9a399a17ebec1b2b84c2fceb4dd52fe1d0c/diskann-garnet/README.md
[dk-delete]: https://github.com/microsoft/DiskANN/blob/993aa9a399a17ebec1b2b84c2fceb4dd52fe1d0c/diskann/src/graph/algorithms/inplace_delete.rs
[dk-nf]: https://github.com/microsoft/DiskANN/tree/993aa9a399a17ebec1b2b84c2fceb4dd52fe1d0c/rfcs
[dk-async]: https://github.com/microsoft/DiskANN/issues/969
[dk-filter]: https://github.com/microsoft/DiskANN/tree/993aa9a399a17ebec1b2b84c2fceb4dd52fe1d0c/diskann-label-filter
[dk-churn]: https://github.com/microsoft/DiskANN/issues/1553
[qe-doc]: https://qdrant.tech/documentation/edge/
[zv-readme]: https://github.com/alibaba/zvec/blob/bb835928c3948de9931c5b25486f8d8e002f7261/README.md?plain=1#L50-L58
[zv-nf]: https://github.com/alibaba/zvec/blob/bb835928c3948de9931c5b25486f8d8e002f7261/README.md
[zv-789]: https://github.com/alibaba/zvec/issues/789
[tv-readme]: https://github.com/RyanCodrai/turbovec/blob/main/README.md
[svs-dyn]: https://intel.github.io/ScalableVectorSearch/python/dynamic.html
[svs-bench]: https://intel.github.io/ScalableVectorSearch/benchs/dynamic.html
[svs-lic]: https://github.com/intel/ScalableVectorSearch/blob/ec126080d8c66fd3869bc13f5cc2e30c59e0516b/README.md?plain=1#L36
[mm-page]: https://maxpert.github.io/marmot/vector-search
[ma-how]: https://mariadb.org/mariadb-vector-how-it-works/
[ma-how2]: https://mariadb.org/mariadb-vector-how-it-works-part-ii/
[cosmos]: https://arxiv.org/abs/2505.05885
[hippo]: https://github.com/kitfunso/hippo-memory/pull/961
[turso-toy]: https://github.com/tursodatabase/turso/blob/81cef35/core/index_method/toy_vector_sparse_ivf.rs
[kh-node]: https://github.com/zilliztech/knowhere/blob/99319e0a55a696990e9075048b55c08c3fce9ea9/include/knowhere/index/index_node.h
[v1-copy]: VEC1-INTERNALS.md
[v1-drift]: VEC1-INTERNALS.md
[v1-xsync]: VEC1-INTERNALS.md
[v1-nf]: VEC1-INTERNALS.md
[v1-filter]: VEC1-INTERNALS.md
[v1-prov]: VEC1-INTERNALS.md
[v1-copyright]: https://sqlite.org/copyright.html
[v1-forum]: https://sqlite.org/forum/forumpost/9fea7e0fbb6ddd2f
[v1-road]: https://sqlite.org/vec1.html
[us-copy]: https://github.com/humemai/tiervec/blob/main/research/host-integrated-index-survey-20261217.md
[vl-build]: https://github.com/1yefuwang1/vectorlite/blob/cda46a7666b819539d05ff8c607c2d65be83466f/doc/diskann.md?plain=1#L141-L145
[ls-edge]: https://github.com/tursodatabase/libsql/blob/ebdb7b6ddaf29d2d4d4a1dbcb8ac9a690a7c115e/libsql-sqlite3/src/vectordiskann.c#L325-L333
