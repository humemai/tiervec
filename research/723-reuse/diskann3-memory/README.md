# DiskANN3 with 8-bit codes in RAM, a change log in SQLite, and a snapshot file (tiervec#723)

A research prototype for one question: can DiskANN3's in-memory graph be the engine under my own transaction and durability layer in SQLite, for an agent memory where rows are added, changed, and deleted all the time? The earlier prototype in [`../diskann3`](../diskann3) kept the graph in SQLite and was too slow. Here the graph is a cache in memory.

Status: the correctness tests pass with cosine and with L2, with the graph update in the background thread ([cosine](results/test-cos-background.txt), [L2](results/test-l2-background.txt)) and at the commit ([cosine](results/test-cos-commit.txt), [L2](results/test-l2-commit.txt)). **Speed, memory, and disk use are not measured**: the kit in [`kit/`](kit) has not run on a benchmark host.

## How it works

| part | what it does |
|---|---|
| `base(id INTEGER PRIMARY KEY, v BLOB)` | the user's table, the only place with the exact vectors |
| `dk_log(seq, id, tag)` | one row per changed id, added by triggers on `base`, so in the user's own transaction |
| graph in RAM | DiskANN3 v0.64.0 (MIT): 32 links after a prune (up to 41 with slack), build beam 200, alpha 1.2, one byte per dimension |
| search | the log rows that the graph does not have yet are compared exactly and hidden in the graph; the 40 nearest graph candidates are reranked with the vectors of `base` |
| graph update | reads committed log rows, then inserts or deletes in the graph with no database lock held; removes edges to deleted rows with DiskANN3's consolidation; when it runs is a parameter (below) |
| `<database>.dkindex` | snapshot of codes, links, and quantizer, written when more than 10% of the rows changed, then the log before it is trimmed |
| open | loads the snapshot and applies the log after it; otherwise builds from `base` |

Writes are plain SQL, so commit, rollback, and savepoints are SQLite's own.

## When the graph is updated

| `apply` | what happens | the list that a search scans exactly |
|---|---|---|
| `background` (default) | a thread applies committed rows | rows of open transactions, and committed rows that the thread has not reached |
| `commit` | the caller calls `committed()` after `COMMIT`; it applies the rows before it returns, and there is no thread | rows of open transactions only |
| a number N | as `commit` for up to N pending rows, the thread above that | between the two |

A search reads the list in all three, so a transaction always sees its own writes. A crash between the commit and the graph update is repaired by the replay of `dk_log` at the next open. In `commit` mode the writer pays for the insert, and also for consolidation and a due snapshot. `committed()` never fails the caller: the commit stands, and an error is counted in `stats`.

The number form passed the cosine tests with N = 100 ([`results/test-cos-upto100.txt`](results/test-cos-upto100.txt)). Its speed is not measured, and the kit has no label for it.

## Choices that differ from the first design, and why

- **No ready-made DiskANN3 in-memory index; a provider of my own over the `diskann` core crate.** The graph algorithms are DiskANN3's, the storage is [`src/graph.rs`](src/graph.rs). The two ready-made ones do not fit. In `diskann-providers` 0.64.0, in-place delete exists only for providers that also hold the full vectors (`model/graph/provider/async_/inmem/full_precision.rs` line 613 and `product.rs` line 510), and a loaded delete table starts empty (`provider.rs` line 506). `diskann-inmem` at the commit of the bake-off has no save and load ([`adapter`](../../752-core-bakeoff/adapters/diskann3/src/lib.rs), `bk_save`) and no public access to its codes and links.
- **`dk_log` has a random `tag` and no `op`.** The state of an id is read from `base`, so the operation is not needed. SQLite hands out the `seq` of a rolled-back row again, and a restored backup can reach the same `seq` with other rows. The tag tells them apart, and a snapshot is used only if the log still has its `seq` with its tag.
- **The set of hidden ids is not kept in memory.** Each search reads the pending log rows through the caller's connection. That gives a transaction its own writes, and rollback needs no code.
- **A snapshot is a file, not blobs.** Blobs would pass through the WAL under the write lock.
- **Alpha 1.2 with `saturate_after_prune`.** With alpha 1.2 alone the graph is too sparse, the same finding as in the earlier prototype. [`alpha_check.sh`](alpha_check.sh) compares four settings ([`results/alpha-check.txt`](results/alpha-check.txt)).

## Limits of the prototype

- One process and one `Index` per database. The base table has the fixed names above.
- The quantizer is trained once, at the build. Vectors that drift away from that sample are not handled.
- A transaction that keeps an old read snapshot while others commit may miss rows that changed after it, because the graph is newer than its view.
- In `commit` mode, a caller that forgets `committed()` leaves rows in the list until the next call or the next open.
- A blob of the wrong size makes a build fail. Applied later, it is left out and counted.
- No filters, no many small collections.

## tiervec's own adapter on the same stream

The arms `tv-segments` and `tv-onegraph-t5000` ([`src/tv.rs`](src/tv.rs)) run tiervec's `SqliteIndex` over the same `base` table: 8-bit codes, centred, `mergeMode` INSERT, 32 links, `buildThreads` 3, with the default segments or with one graph (`maxSegments` 1, `tailLimit` 5000). Each has two forms: codes only (`graph.sq8Only`), and `-recheck`, where a search rescores from `base`. Only the `-recheck` arms score sealed rows as `dkm` does. The kit is [`kit-sqlmem/`](kit-sqlmem); it has not run on a benchmark host. The stream, the truth files, the effort rule and the SQLite settings are those of the arm `dkm`. What cannot be made equal:

| | `dkm` (DiskANN3) | `tv-*` (tiervec) |
|---|---|---|
| exact vectors in a search | at most 40 candidates are reranked with the fp32 rows of `base` | codes only: none for a sealed row. `-recheck`: as many candidates as the effort are rescored from `base` |
| maintenance | one thread, applies each committed row | two threads: one seals at `tailLimit` rows, one merges; a merge builds on up to 3 threads |
| index on disk | a snapshot file beside the database | segment images inside the database |
| close and open | the open loads the file and replays the log | the open reads the manifest, the first search reads the segments; both are in `open_ms` |
| graph | alpha 1.2, up to 41 links with slack | alpha 1.0, 32 links in layer 0, upper layers |

## Run

```bash
cargo build --release --locked
B=target/release/diskann3-memory-proto
$B test --metric cos --apply background --pool <wikipedia_base_prefix1M.bin> --work <empty folder> --n 1500 --kills 12   # or --apply commit
bash kit/make_kit.sh <pushed commit> <new folder> <kit name>   # then OUT=build, smoke, truth-*, <size>-<mix>-<apply>, summary
```

The stream, the pacing, and the scorer are the `run.rs` and `data.rs` of [`../diskann3`](../diskann3), included by path. Only the arm (`src/arms.rs`) is new.
