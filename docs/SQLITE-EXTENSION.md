# The vec1 SQL on tiervec

A SQLite virtual table module that takes the SQL of SQLite's `vec1` (0.8, SQLite 3.55.0) and stores a tiervec index ([#500](https://github.com/humemai/tiervec/issues/500)). A `vec1` user switches without changing the SQL; HumemDB uses the same code in the process of its own connection ([humemai/humemdb#479](https://github.com/humemai/humemdb/issues/479)). There is one SQLite adapter: the module in `rust/src/vtab.rs` calls `SqliteIndex` and has no index logic of its own. The design of the adapter is in [SQLITE-ADAPTER-DESIGN.md](SQLITE-ADAPTER-DESIGN.md); how `vec1` works inside is in [VEC1-INTERNALS.md](VEC1-INTERNALS.md). Nothing here is published, and nothing is measured for speed.

## Use

In a process (the way HumemDB uses it), with the Cargo feature `vtab`. The feature needs `rusqlite` 0.44, whose virtual table API differs from that of 0.43; the adapter alone also builds with 0.43. A build links one `rusqlite`, so a host on 0.43 moves to 0.44 first.

```rust
let conn = rusqlite::Connection::open("data.db")?;
tiervec::vtab::register(&conn)?;
```

As a loadable extension: build the crate `rust/sqlite-ext` (`cargo build --release -p tiervec-sqlite`) and load `libtiervec_sqlite.so` (`.dylib`, `.dll`) with entry point `sqlite3_tiervec_init`.

`register` adds the module `tiervec`, the functions `tiervec_l2_distance` and `tiervec_cos_distance`, and, when the connection has no `vec1_l2_distance` of its own (the real `vec1` is not loaded), also the module `vec1` and the functions `vec1_l2_distance`, `vec1_cos_distance`, `vec1_from_json`, `vec1_to_json`, `vec1_to_json_f`, `vec1_info`, `vec1_config` and `vec1_train`. So `CREATE VIRTUAL TABLE t USING vec1(vector, color)` runs unchanged, and a connection that has the real `vec1` keeps it.

```sql
CREATE VIRTUAL TABLE t USING vec1(vector, color, size);
INSERT INTO t(rowid, vector, color, size) VALUES (1, vec1_from_json('[1,2,3]'), 'red', 4);
SELECT rowid, distance FROM t(vec1_from_json('[1,2,3]'), 10) WHERE color = 'red';
INSERT INTO t(cmd, arg) VALUES ('rebuild', '{index:"graph"}');
```

## What is stored

| Table | Holds |
|---|---|
| `t_tv_base` | `id INTEGER PRIMARY KEY, v BLOB, c0, ...`: the rows, and the host table of `SqliteIndex::create_over` (the vector is stored once) |
| `t_tv_conf` | one row: vector size, distance, mode, whether an index is built, a generation that changes when it is made again |
| `t_tv_manifest`, `_seg`, `_img`, `_del` | the tables of `SqliteIndex`, made by `rebuild` with `{index:"graph"}` |

`INSERT`, `UPDATE` and `DELETE` are plain SQL on `t_tv_base`, so rollback, savepoints and crashes are SQLite's own (tested at the SQL level, `rust/tests/vtab.rs` and `rust/tests/vtab_crash.rs`). The triggers of `create_over` note updates and deletes for the index. A table that was never rebuilt, and `{index:"none"}` or `{index:"flat"}`, answer exactly with a SQL scan. `{index:"graph"}` answers with the segments and the exact tail of `SqliteIndex`.

## Which features of vec1

| Feature of `vec1` | Here | Note |
|---|---|---|
| `CREATE VIRTUAL TABLE` with a vector column and up to 256 metadata columns, the checks of column names | done | same messages; table names are letters, digits and underscores, in the main database |
| `INSERT`, `UPDATE`, `DELETE`, rowid lookups, full scans | done | vector size 2 to 4096, fixed by the first row |
| Search with `K` as an integer, as `'{K:..., nprobe:...}'`, and as `LIMIT` | done | same rules for when `LIMIT` is pushed down; K up to 33,554,432 |
| Hidden `distance`, ascending order | done | squared L2 or cosine distance, ties by rowid |
| Metadata filters pushed into the search (`=`, `<`, `<=`, `>`, `>=`, `IS`, `IS NULL`, `IS NOT NULL`, `IN`) | done | `<>` and `IS NOT` a value filter the answer afterwards, as in `vec1`; with a graph index the allowed ids are collected by SQL and the search runs under that filter |
| `rowid IN (...)` in a search | different | the search runs among the listed rows (below) |
| `vec1_l2_distance`, `vec1_cos_distance`, `vec1_from_json`, `vec1_to_json` (also `vec1_to_json_f`) | done | same text format (`%.9g`) |
| `INSERT INTO t(cmd, arg) VALUES ('rebuild', NULL)` and `'{index:"none"\|"flat", distance:"l2"\|"cos"}'` | done | exact, with the settings of the table; `NULL` keeps them |
| `vec1_config('nprobe')` and the other settings | done | `nprobe` per connection; `nthread` and `hwtimer` are accepted and ignored |
| `blocksize`, `blocksize-min` commands, `nprobe_slack` | accepted, no effect | validated like `vec1`; tiervec has no blocks |
| Approximate search of an IVF index | different | `{index:"graph"}` (not in `vec1`) builds a tiervec graph index; `nprobe` maps to a beam (below) |
| `rebuild` with a model blob of `vec1_train` (IVF, PQ, OPQ, BQ) | refused | the message says to use `{index:"graph"}` or `{index:"flat"}` |
| `vec1_train` | refused | the function exists and raises that message |
| `streaming` option of a search | done for exact tables, refused with a graph index | the message says so |
| `ALTER TABLE ... RENAME` | refused | rusqlite has no `xRename`: SQLite renames the table, the shadow tables keep their name, and the table says so when used; `ALTER TABLE ... RENAME` back repairs it. Create a new table and copy instead |
| `vec1_to_json_i`, the text of `vec1_info` | not built | `vec1_info` returns `version tiervec <version>` only |
| Extension commands | extra | `INSERT INTO t(cmd) VALUES ('maintain')` seals the tail of a graph index, inside the statement |

## Search among given rows

```sql
SELECT rowid, distance FROM t(?1, '{K:10}') WHERE rowid IN (SELECT id FROM docs WHERE kind = 'note');
```

The answer is the K nearest of the listed rows, on a flat and on a graph table. The whole list is taken in one call (`sqlite3_vtab_in`) and, on a graph table, is the filter of the search (`SearchParams::filter`), together with the metadata filters. A search of a graph index walks first and scans the allowed rows exactly where the filter lets too few through. The cost of making the set grows with the length of the list.

- Only `IN` with a list or a subquery does this. `rowid = x` and a join on `rowid` keep the meaning of `vec1`: the K nearest of all rows, then dropped where they do not match. A join could not use it, since it would then answer with every joined row and not with the K nearest.
- SQLite turns a list of exactly one literal or parameter, `rowid IN (5)`, into `rowid = 5`. A subquery is never turned.

## Upkeep

A write only adds to the exact tail of a graph index, which every search scans. `tiervec::vtab::Upkeep` seals the tail when it holds 2,000 rows and merges segments, from a thread of the host with its own connection:

```rust
let upkeep = std::sync::Arc::new(tiervec::vtab::Upkeep::new()); // one per database file
// on the host's own thread, after commits or on a timer
upkeep.maintain(&background_conn, "t")?;
// from the thread that closes the database, before it joins that thread
upkeep.stop(true);
```

- `maintain` needs a connection outside a transaction, with a busy timeout, on a database in WAL mode if searches are to run beside it. It builds outside the write lock and takes the lock for the short transactions of `SqliteIndex::maintain` (the module documentation of the adapter gives their times).
- It gives the database a second writer. A host whose transaction reads and then writes must begin it with `BEGIN IMMEDIATE`, or the write can fail with `SQLITE_BUSY_SNAPSHOT` after a publish.
- `stop` ends a running round with `SqliteError::Stopped` (or with the counts of what it had published). The adapter's documentation says how long that can take. It does not stop a `rebuild`, which runs in a statement of the writer (`sqlite3_interrupt` does not stop its build either).
- A table that was dropped or rebuilt while a round ran gives no error.
- `rebuild` holds the write lock for the whole build. At 100,000 uniform random rows on a 16-thread laptop with other work on it (load about 12), one rebuild took 23 s at 384 dimensions and 35 to 39 s at 768. That is a rough figure, not a benchmark.
- To build a large index without holding the write lock for the build, run `rebuild` with `{index:"graph"}` while the table is empty, fill it, and let `maintain` seal.

## Memory

The connections of a process on one database file share one handle for each graph table, and so one copy of the segments that it has read; `Upkeep` uses the same one. Two paths to a file meet (device and inode). Two in-memory databases share nothing, and a file that was deleted and made again, or an index that was rebuilt, gets a new handle. The handle is freed with the last connection and `Upkeep` that uses it (`rust/tests/vtab_shared.rs` counts the bytes). There is no memory limit to set on the table.

- A connection with its own uncommitted rows, or with an old snapshot, gets the answers of its own state from the shared handle. The handle keeps what the last search read of the tail and of the hidden rows, so searches that alternate between two states patch it each time, which costs in proportion to the change log.
- A segment that two states list differently is held as long as a search or the kept state of the handle holds it.
- After a `rebuild`, a connection that does not search again keeps the handle of the old index until it does or closes.
- A statement that writes the index (`rebuild`, the `maintain` command) opens a handle of its own for its duration, and may read segments into it.
- Connections that share a handle must be able to read the same columns (an authorizer that hides some of them from one of them is not supported).

## Deliberate differences

1. `nprobe` has no meaning in a graph index. A search that names none (no option, and no `vec1_config('nprobe', ...)`) uses the effort of the index: the beam that each large segment measured when it was built, and otherwise the default of the library. A named one is mapped to the beam of the search: a fraction `f` (0 to 1) gives `ef = max(K, ceil(4096 f))`, an integer `n` (1 and above) gives `max(K, 4n)`, as if there were 1024 buckets. The constants are a first guess and are not calibrated; the harness of [#502](https://github.com/humemai/tiervec/issues/502) sets them. The recall of both engines at three values is printed by `approximate_modes_recall` (`bench/vec1/tests/conformance.rs`), and tiervec's must stay above the bounds written in it.
2. `rebuild` of a graph index runs in the statement of the writer, resets the index and seals every row into one segment. No statement merges or seals on its own: SQLite refuses `SAVEPOINT`, `BEGIN` and `DROP TABLE` while a write statement runs, and `SqliteIndex` merges outside a transaction. New rows stay in the exact tail, which is searched, until `Upkeep::maintain`, the `maintain` command, or the next `rebuild`.
3. Errors from constraints (`UNIQUE`, wrong vector size) carry the message of the constraint, as in `vec1`; the names of the shadow tables in a `UNIQUE` message are shortened by the suite before it compares.
4. Transactions: the issue expected that a transaction sees its own rows in tiervec and not in `vec1`. In `vec1` 0.8 on SQLite 3.55.0 it does, for a flat table and for a trained IVF index too (checked in `approximate_modes_recall`), so no difference was found. The check stays, so that a change in either engine shows.
5. Text that is not a vector: `vec1_from_json('')` is an out-of-memory error in `vec1` (a `malloc(0)`); here it is the error of every other bad text.

6. Other schemas: `vec1` makes a table in an attached or TEMP schema; here `CREATE VIRTUAL TABLE aux.t` is refused with "the table must be in the main database". The shadow tables are always addressed as `main.<name>_tv_base`, so a TEMP table of the same name is neither read nor written.
7. A conflict on a rowid (`INSERT OR REPLACE`, `REPLACE INTO`, `UPDATE OR REPLACE`, `INSERT OR ABORT`, `FAIL`, `ROLLBACK`): `vec1` raises "constraint failed" and changes nothing, and so does this module; `OR IGNORE` skips the row in both (checked in script 07).
8. A rowid equality with a REAL or TEXT value (`rowid = 5.0`, `rowid = '5'`) finds the row, in a read, an `UPDATE` and a `DELETE`, as `vec1` and an ordinary table do.
9. A filter with more values than SQLite has variables (32766 by default) fails with the message of SQLite, as in `vec1`, on an exact and on a graph table.
10. A graph `rebuild` or `maintain` that fails after it wrote, in a host transaction that catches the error and commits: SQLite has no statement journal for a one-row statement and a savepoint cannot be opened inside a running statement, so the module heals the index itself. The settings and the rows stay, the index is emptied in place (every row is in the exact tail, so a search is exact), and the next `maintain` or `rebuild` seals again. The segments of before are not kept. A seal that is refused inside a statement is an error, never a success.

11. A search of a graph index that asks for more than 4,096 rows and at least half of the table is answered by the exact scan, which is cheaper than a walk for so many. A walk that ends with fewer rows than were asked for is followed by the exact scan too, so a K of every row gives every row.
12. `rowid IN (...)` in a search restricts the search (above). In `vec1` it drops rows from the K nearest of all.

## The conformance suite

`bench/vec1/conformance/*.sql` are scripts that run on each engine in a fresh in-memory database, statement by statement: `vec1` 0.8 (compiled in, `bench/vec1/vec1/vec1.c`, on the same SQLite), the module in this process, and the loadable extension when `TIERVEC_EXT_LIB` names its library. A statement that returns rows must return the same rows (reals within a relative 1e-5, `--@sorted` compares as a set); a statement that fails must fail with the same message; a statement that succeeds must succeed. `--@differs REASON` marks a deliberate difference: both run, the pair is printed, nothing is compared. `--@only vec1` and `--@only tiervec` run a statement on one side. The run prints the counts. Run it:

```
cd bench/vec1
cargo build --release -p tiervec-sqlite --manifest-path ../../rust/Cargo.toml
TIERVEC_EXT_LIB=<target>/release/libtiervec_sqlite.so cargo test --test conformance -- --nocapture
```

The SQL-level tests of rollback and savepoints are `rust/tests/vtab.rs` (in process), those of what HumemDB asks (statements, readers, processes, the search among rows, the upkeep) `rust/tests/vtab_humemdb.rs`, and those of crashes `rust/tests/vtab_crash.rs` (a loop that kills a child with SIGKILL, and, with the feature `kill-points`, kills at each named step of the seal inside `rebuild` and `maintain`, the steps of `rust/tests/sqlite_crash.rs`).
