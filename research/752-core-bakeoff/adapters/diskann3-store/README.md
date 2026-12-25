# DiskANN3 with save and reopen (`diskann3-store`, humemai/tiervec#752)

Question: how hard is it to give DiskANN3 what a database needs (save, fast reopen, crash safety)? Pinned source: DiskANN `b503045` (MIT).

## Decision (written before any code)

**Way (a): our own provider on the `diskann` core crate. No fork.** `diskann-inmem` is left as it is.

The core crate holds the algorithms (search, insert with prune, in-place delete, consolidate) and asks only for accessor traits. `diskann-inmem` is one implementation of them. It does not use `DataProvider` or the higher `DiskANNIndex` type, so we do not have to either.

| | (a) own provider on `diskann` | (b) changed copy of `diskann-inmem` |
| --- | --- | --- |
| What we write or touch | `SearchAccessor` (4 methods), `PruneAccessor`, `NeighborAccessor` and `NeighborAccessorMut`, `workingset::View`, `insert::Access`, `inplace_delete::Access`, `SearchPostProcess`; plus our own slot store, id map and reclaim | private fields with no way in: `Index::{representation, mapping}`, `Quantized::store`, the type-erased `Box<dyn ErasedQuantizer>` (the trait needs a new `save` method), slot tags, epoch, free list, neighbor buffer |
| Expected lines | 700 to 900 of Rust, of which about 250 are save and load | about 14,000 copied (non-test), 300 to 500 changed |
| When upstream changes | the accessor traits and three function signatures; compile errors in one file | every update is a merge into a copy of code that is still being moved around (its own docs say the refactor is in flux) |
| Speed | the same algorithm functions and the same distance kernels (`diskann-quantization`), so expected equal. Risk: our prefetching and reclaim are simpler | equal by construction |
| Memory | same codes and links; a smaller id map; expected equal or a little lower | equal |
| Features | scalar 8 bit only in the prototype; product, spherical, float rerank and filtered search would each be our code | all of them stay |
| License | no code copied except a few short patterns, credited in the file | the whole crate, MIT notices kept |

Way (a) can reach the speed as far as reading the code shows: the hot path is `expand_beam`, which copies one adjacency list, prefetches, checks a slot state byte and calls the upstream distance. Nothing there needs a private part of `diskann-inmem`.

What `diskann-bftree` and `diskann-record` give: `diskann-bftree` is a provider with save and load, but it keeps data in a B-tree library of its own, needs `tokio` and `diskann-providers`, and saves snapshots, not a crash-safe log. `diskann-record` is a manifest-and-side-files framework with no atomic commit or checksum in its contract. Neither gives a database crash safety, so the prototype writes one file of its own.

## Design of the prototype

- Slots `0..capacity`, plus slot 0 as the frozen start point (the medoid of the training rows, as the other adapter does it).
- One state byte per slot (free, writing, live, retired, frozen). Codes in one 64-byte aligned block, written only while a slot is not visible.
- Links: fixed-width lists of atomic `u32`, one read and write lock per 16 slots.
- Reclaim: two reader counters and an epoch number. A deleted slot is reused only when no search that could have seen it still runs.
- One writer at a time (builds may insert in parallel); searches never take the writer's lock.
- Save: one file (header, quantizer, start point, slots with state, id, code and links, free list), CRC-32 of everything, temporary name, `fsync`, rename. Load checks every length, id and link; any mismatch is an error.
- Not in the prototype: growth past the capacity given at open, the consolidation sweep.

## Opening fast (added after reading the #723 layer)

The DiskANN3 layer of #723 ([`../../../723-reuse/diskann3-memory`](../../../723-reuse/diskann3-memory), branch `research/diskann3-layer-723`) saved, loaded, and followed SQLite's transactions, met every limit at 1,000,000 vectors, and took 61 s to open: it inserted about 100,000 changed rows again after its last saved copy, one graph search and prune each.

| Taken from it | Kept as it is | Changed here |
| --- | --- | --- |
| Triggers add a row to a change log in the user's own transaction, so commit and rollback are SQLite's; rows the graph lacks are compared exactly | yes, for the database layer (not built here) | |
| A saved copy as a file (not blobs), temporary name, `fsync`, rename, CRC, and a log position in it | yes | every load checks bounds too |
| Exact rerank from the host's table (its recall of 0.973 comes from it) | yes, for the database layer | the bake-off setting here has no rerank |
| Consolidation, one owner that saves and trims | yes, needed | not built here |
| Open = load the copy, then insert the later changes again | | **redo log**: each operation records the code and the lists it changed; open copies them into memory, with no search and no prune |

With the redo log (`"log": true`), an open costs the load of the copy plus a memory copy per changed list. The log is not the truth: the host's change log is, and what the redo log lacks after a crash (its last records, not synced per operation) is inserted again from there, as before. That leaves only the rows committed since the graph last caught up. A new saved copy is needed only when the redo log grows large next to it, not every 10 percent of changes.

## Keeping the index inside SQLite pages

Not built. Counted on the change stream at 100,000 rows and 20,000 changed rows (`"count_changes": true`), for a layout of 4 KiB pages with 29 link rows (132 bytes each) or 5 codes (772 bytes each) per page. Modelled page writes, not measured ones.

| per operation | changed link lists | bytes of changed links and code | 4 KiB pages touched |
| --- | ---: | ---: | ---: |
| add | 13.8 | 1.8 kB of links, 0.8 kB of code | 13.1 (54 kB) |
| delete | 23.0 | 3.0 kB of links | 13.7 (56 kB) |

The changed bytes are small (3.6 kB per changed row), but they are spread over many pages, so writing each operation through to pages costs about 15 times as much. If a page is written once per 1,000 operations instead, the stream costs 17.9 kB per changed row (index pages only, without the host table, its log, or the WAL frames around them). So pages are possible only with the graph held in memory and written behind, which needs its own log to be crash safe. That is the redo log above.

## In SQLite at 100,000 rows

The database test of #752 (`research/752-db-test`, its `common` way, a copy of 2026-12-25 while it was still in work): rows in SQLite, the index in memory, changed after the commit, saved every 10,000 changed rows and at close, opened from the newest save plus the log. 30,000 operations of the write mix at 200 a second, 768-d development rows, 2 threads, the setting of `diskann3-s12`, x86-64-v3, the redo log off. **The two columns were not run one after the other** (`diskann3` about an hour before `diskann3-store`), on a heavily loaded laptop, so no times are quoted here: the kit `store-vs-plain-752-20261225` (on the branch `research/diskann3-store-752`, not in this one) measures them.

| | `diskann3-store` | `diskann3` |
| --- | ---: | ---: |
| lowest recall@10 (10 checkpoints and the load) | 0.963 | 0.974 |
| peak anonymous memory in the stream, MiB | 250 | 260 |
| peak during first build / rebuild under load, MiB | 782 / 1042 | 792 / 1044 |
| bytes written in the stream, kB per changed row | 32.8 | 26.1 |
| index files after close, MB | 94 | 0 |
| open source | save+replay | rebuild (the library has no save) |
| after kills: committed rows wrong / deleted returned | 0 / 0 | 0 / 0 |
| after kills: rows not found by their own vector | 2 of 899 | 9 of 700 |
| rolled back change leaves no trace | yes | yes |
| all limits met in this run (see below) | no | no |

**Two of three runs of `diskann3-store` missed the limits** (the table is the last one). The limit they missed is the search p99 from the paced schedule (at most 100 ms); recall and the slowest operation were inside theirs. The adapter's own locks waited for nothing: operations queued behind a stalled one. A save is such a stall: it blocks every write and search for the whole save step (the file, its sync and checksum, the rename, the log trim), once every 10,000 changed rows here, and in the second run the slowest operations sit at the first save. In the third run they sit where there is no save, and the cause was not found. The first run, at a higher tuned search effort, met every limit.

## The index alone, and what is checked

`bakeoff conformance` passes 18 of 18 (L2 and cosine). `cargo test` in this folder: searches beside one writer never see a removed id, a loaded index answers like the saved one and goes on like it, the redo log brings back the writes after a save, a full index takes a row again after a delete, a log from a larger capacity replays, a damaged file is an error.

[`roundtrip.py`](roundtrip.py) at 100,000 rows and 20,000 changed rows, on the loaded laptop: all 1,000 queries answered the same before the save and after a load in a new process, and one flipped bit in the file is an error.

| | copy only (saved after the changes) | older copy plus redo log |
| --- | ---: | ---: |
| file | 92 MB | 86 MB plus a 59 MB log (2.9 kB per changed row) |

Not measured yet: the open time at 1,000,000 vectors with the file out of the page cache (target about 2 s) and the two adapters in the bake-off driver, both in the kit above.

The redo log lies beside the saved file (`<path>.log`), so size, copy, and removal must take both. A load without `"log": true` beside a log with writes is an error.
