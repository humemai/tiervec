# What a host database needs from a vector engine inside SQLite

A host database that keeps everything in one SQLite file is often used by short command-line programs. This folder asks four questions about two engines for [#723](https://github.com/humemai/tiervec/issues/723), tiervec's own adapter ([`rust/src/sqlite.rs`](../../../rust/src/sqlite.rs)) and the DiskANN3 prototype ([`../diskann3-memory`](../diskann3-memory)), beside the flat scan of SQLite's `vec1`:

1. How long does a new process take from opening the database to the first result, warm and with the files out of the page cache, on a fresh index and with 1% of the rows changed?
2. How long does each write transaction of an engine's own hold the write lock, under 200 operations per second?
3. When nobody seals or merges, how do open and search grow with the unmerged rows, and do the answers stay correct?
4. Can a first search, a seal's build, and a merge's build be stopped, and what can a child of `fork()` do?

## Arms

| arm | settings |
|---|---|
| `dkm` | DiskANN3, applied on a background thread, 3 build threads, exact recheck from `base` |
| `tv-segments` | tiervec, 8-bit codes only, centred, `mergeMode` INSERT, 3 build threads, default segments |
| `tv-onegraph-t5000` | the same with `maxSegments` 1 and `tailLimit` 5,000 |
| `vec1` | `vec1` 0.8 of SQLite 3.55.0 (the file pinned in [`../../../bench/vec1`](../../../bench/vec1)), flat index, cosine |

These are the settings of [`../diskann3-memory/kit-sqlmem`](../diskann3-memory/kit-sqlmem). All connections of the host use WAL, `synchronous` NORMAL, `wal_autocheckpoint` 4,000, and a 256 MiB page cache. Each engine arm uses the least effort of one grid whose recall@10 on 100 tuning queries is at least 0.97, chosen on the freshly loaded index.

The arms are not equal in every way. `dkm` reads exact vectors from `base` for its final ranking and the tiervec arms here do not, so their recall and their reads of the host table differ. `vec1` keeps its own copy of the vectors in the virtual table; the others read `base`.

## How it measures

- One state is a folder with the database, built by `load`, and changed by `backlog` with plain SQL while no engine is open.
- `probe` is one process: open, open the index, (write 4 rows,) search, search again, close. For the cold case the parent syncs the files, drops their pages with `posix_fadvise(DONTNEED)`, and checks with `mincore` that none is left. In question 3 the process leaves with `exit`, without waiting for any thread; a later process checks the rows that they wrote.
- The write lock is timed by a VFS in front of the default one ([`src/lock.rs`](src/lock.rs)): from the `xShmLock` that grants the lock to the one that releases it. No engine is changed.
- `check` compares 100 queries with exact search and probes changed and deleted rows.

## Run

```bash
cargo build --release --locked
bash kit/make_kit.sh <pushed commit> <new folder> <kit name>   # then OUT=build, smoke, 100k, 1m, summary
```

## Who holds the write lock while a host write waits

`writes` also records every hold of the write lock with the file reads, writes, and syncs that its thread made in it, every maintenance transaction over 20 ms, and for every host write that waited over 50 ms who held the lock meanwhile. `kit/make_stall_kit.sh` writes a kit for one run of it at 1,000,000 rows with `tv-segments-recheck`, and `kit/summarize_stall.py` prints its tables.
