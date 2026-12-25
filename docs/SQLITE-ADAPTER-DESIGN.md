# SQLite adapter: design

This page is the target design of the SQLite adapter ([#499](https://github.com/humemai/tiervec/issues/499), code in `rust/src/sqlite.rs`), the audit of what the adapter does today against it, and the order of the slices. The direction of 2026-12-17: the core never syncs and never owns a transaction. The adapter writes every byte of the index (codes, links, segment headers, manifest) inside the host's transaction, so the host's log gives atomic commit, rollback, and crash recovery. After a restart the adapter reloads the index state from host storage. A rerank reads the full vectors from the host table, so a vector is stored once. The survey behind it is `research/host-integrated-index-survey-20261217.md` (pgvectorscale and VectorChord write through the PostgreSQL log; DuckDB vss serializes the whole index and is the case to avoid). The contract the adapter implements is [HOST-CONTRACT.md](HOST-CONTRACT.md).

Line numbers are those of `rust/src/sqlite.rs` on main at the time of writing.

## 1. What the adapter does today

The adapter is already close to the direction. It has no file of its own, no `fsync`, no background thread, and no state in memory that a rollback could leave wrong. Everything below is a statement about the code, checked by the tests named in section 5.

| Operation | What happens | Where |
|---|---|---|
| Every call that writes | Runs inside `SAVEPOINT tv_atomic` (`atomically`, `atomically_unless`). Inside the host's transaction the savepoint is a nested one, so the host's `COMMIT` or `ROLLBACK` decides. On an idle connection a call that writes begins `BEGIN IMMEDIATE` and ends with `COMMIT` (autocommit semantics, as for any single statement; slice 2, departure 2 below), and a call that only reads opens a deferred savepoint. A failure rolls the savepoint back, or the whole opened transaction; if even that fails the error is `Cleanup` and says to roll the host's transaction back | 191-246 |
| `create` / `create_over` | Six tables and one manifest row in one savepoint. `create_over` also makes four triggers on the host table | 474, 529 |
| `add` (own-vector mode) | One read (`seg` of the old copy), one upsert into `_tv_vec` with `seg = 0` (the tail) and a random `ver`, one entry in the change log `_tv_log`, and, when an older copy sits in a segment, one mark in `_tv_del`. Nothing is built | 971-1002 |
| host-column insert, update, delete | No adapter call: the host writes its own table, and the triggers record updates and deletes in `_tv_del` (`seg = 0`, random `ver`) and every change in `_tv_log`. The tail is the host rows above the manifest `watermark` plus the marked ones | 346-389 |
| `delete` | `DELETE ... RETURNING seg` on `_tv_vec`, and a mark when the row was in a segment | 1004-1022 |
| `prepare_seal` | Reads the tail and manifest in a short savepoint, releases it, builds the graph with no lock held, and returns a `SealPlan` (image bytes, row list, hashes) that lives in memory only. The read writes nothing: both arms of the tail query over a host column come in the order of their keys, so SQLite puts no vectors in a temporary file to sort them | 1081-1209 |
| `publish` (the seal) | One savepoint: check manifest `version` and `instance`, bump `version`, insert the `_tv_seg` row, write the image as parts of at most 256 MB into `_tv_img` (unless `stage_seal` wrote it before as parts of at most 1 MiB under an id from `next_seg`: the publish then checks the rows and does not write the image, issue #735), move the rows (own-vector: `seg = 0` to the new id; host column: move the `watermark` and absorb the marks), and cut the change log. Returns `Ok(false)` with nothing changed when a publish came first. It may run inside the host's transaction | 1211-1300, 1412 |
| `prepare_merge`, `publish_merge` | The plan is built outside a transaction from committed state (refused otherwise, 1848). `stage_merge` writes the outputs' images first, as `stage_seal` does. The swap is one savepoint that removes the input segment rows and tombstones and writes the outputs; it may run inside the host's transaction. It deletes no image row (SQLite walks every page of a large image to free it, which held the write lock for most of a second at 1,000,000 vectors, issue #745): the input images are then rows that no segment names, and `publish_merge` deletes them in small transactions after its commit when the connection is idle, else the next staging does. The staged output segment is handed to the handle, so the first search after the publish reads no image from the database | 1848, 2045 |
| `maintain` | Seal if the tail has `tail_limit` rows, then merge while due. Refused inside a transaction (2245) | 2245 |
| commit | Nothing. SQLite's commit is the adapter's commit | none |
| rollback | Nothing. The segment cache (`cache`, 304) is keyed by segment id and a random `uid` and is checked against `_tv_seg` of the calling connection at every read (`segments`, 1454), so a segment that a rollback removed, and an id that a rollback reuses, are never served from it. The handle holds no other state except `instance`, checked at every write (`check_instance`, 1818) | 1454, 1818 |
| reopen | `open` reads the manifest row and checks the fingerprint and the instance (665-760). It reads no segment. The first search reads each image whole (`read_image`, 1426) into a `Vec` and parses it (`from_hosted_image`, `segment.rs:688`). Recovery is SQLite's: the journal or the WAL is replayed when the file is first opened | 665, 1426, 1454 |
| search | Reads the caller's snapshot, or takes what the last search kept when the tag says nothing changed (see "What a search keeps"): the tail rows (exact scan), the segments, one `hidden_bits` scan of `_tv_del` per segment, and, over a host column, one point read of the host row per candidate | 1584-1700 |

Where today's adapter departs from the direction, or has not shown that it meets it:

1. **No crash test.** Nothing kills the process in a transaction that holds an index change. The file tier has one (`rust/tests/crash.rs`: kill loop, injected faults, power-cut orders). The SQLite adapter has rollback and reopen tests (`rust/tests/sqlite.rs:170`, `:231`) but no process kill and no fault injection. Slice 1 of this page adds the kill test. The SQLite file system itself is the host's, so a power-cut model of the page cache is a test of SQLite, not of the adapter; the adapter's claim is only "every write is in the host's transaction".
2. **Deferred savepoint, read then write (fixed in slice 2).** `atomically` and `atomically_unless` opened `SAVEPOINT` (deferred) on an idle connection, and `publish` and `publish_merge` read first (`check_instance`, `manifest_version`) and wrote afterwards. In WAL mode a connection that read, and whose snapshot another connection's commit has since made old, gets `SQLITE_BUSY_SNAPSHOT` at its first write, and the busy handler does not wait for it, so a publish could end as `database is locked` where the plan check would have answered `Ok(false)`. Reproduced by `a_publish_on_an_idle_wal_connection_is_not_a_busy_snapshot_error` (`rust/tests/sqlite_txn.rs`): an authorizer on connection A fires when A prepares its first write, after its read, and there connection B commits; before the fix the publish returned `Err("sqlite: database is locked")`. Fix: a call that writes begins with `BEGIN IMMEDIATE` when the connection is idle (and ends with `COMMIT`), so it holds the write lock from its first statement; a call that only reads (`reading`: `open`, `search`, `prepare_seal`, `prepare_merge`) keeps the deferred form and never blocks a writer. Inside the host's transaction the adapter nests a `SAVEPOINT` as before and cannot choose: a host whose transaction began deferred and has read, after another connection committed, gets the busy error at the adapter's first write, as it would at its own. The host begins its transaction with `BEGIN IMMEDIATE` when it will call the adapter's writes (documented on `begin_scope`). No retry loop: the error stays an error.
3. **Whole images, read whole, in heap.** An image is one value of up to 256 MB per part, written once per seal or merge (write amplification of a merge is the size of its inputs) and read entirely on the first search after open, and again when a merge or a seal publishes a segment that the connection has not cached. There is no read of a part of an image, no `mmap`, and no sharing of the loaded bytes between connections of one process (each handle has its own cache). Cold start after a reopen is O(index bytes). This is the cost of keeping the segment format identical to the file tier. A host with a large index needs paged access (section 4, slice 4).
4. **Only structural checks at open.** `open` checks the manifest. A segment row without image parts, or the other way round, is found by the first search that loads it (`read_image`: "has no image rows"). The segment image has the checks of the segment format at parse. There is no `check` call that a host can run at startup or after an unclean shutdown. SQLite's own journal already guarantees that the manifest, segment rows, and images of a committed transaction are all there or none is, so this is a guard against a bug, not against a crash.
5. **`hidden_bits` is rebuilt at every search**, one scan of `_tv_del` per segment (1502). The cost grows with the marks, not with the query. Issue #742: over a host column the marks with `seg > 0` change only in a publish, so a handle keeps their bits under a random token that every publish, merge and `settle` replaces (the row `seg = -2` of `_tv_del`, read with the segment ids and uids), and a search after a change hides the ids of the new entries of the change log (see "What a search keeps"). The marks with `seg = 0` are no longer listed by a search; a seal, a merge and `settle` keep them down to what changed since the last seal by turning the marks of deleted rows into marks on the segments that hold a copy. An index over its own vectors still reads its marks at every search that finds another stamp (they change with every write).
6. **A seal or merge is built from committed state only.** `prepare_merge` and `maintain` are refused inside a transaction, and `prepare_seal` reads the snapshot of its connection. A host's uncommitted rows are searched from the tail, never sealed. This is the intended behavior (a segment built from rows that may roll back would be wasted), and the plan is rechecked at publish, so it is not a correctness gap; it is listed because the direction says the adapter writes inside the host's transaction, and the structure change of a seal is written inside it only when the host calls `publish` there.
7. **Own-vector mode keeps a second copy of the vectors** (`_tv_vec`). Host-column mode (`create_over`, #577) is the store-once mode of the direction; own-vector mode is for a host that has no vector column. Not a gap, a mode.
8. **`jvm_default` sum order** (`handle`, 440): the adapter scores in the order that the Java implementation fixed, so a result is the same on every CPU. Kept until the quantization work (#642) says otherwise.

What was checked and is not a gap: no write outside the host's transaction (the only statements are those of section 1, all inside the savepoint; the code has no `ATTACH`, no `std::fs`, no `PRAGMA` that writes, and no SQLite hook), no file beside the database, no in-memory state that a rollback leaves wrong, and no sync.

## 2. Target design

The tables stay: `<name>_tv_manifest`, `_tv_seg`, `_tv_img`, `_tv_del`, `_tv_log`, and `_tv_vec` (own-vector mode only). They are the shadow tables of the host's database; the design adds rules, not tables.

**One transaction per host commit.** Everything the adapter writes for a host change is in the host's transaction, written by the host's own statements (triggers over the host column) or by an adapter call that the host makes inside it. The adapter never commits, never opens a transaction that the host did not ask for while a host transaction is open, and never calls `fsync`. On an idle connection a call is its own transaction, which is the autocommit of SQLite and the same as a host statement.

| What | Written in | By |
|---|---|---|
| host row insert, update, delete | the host's transaction | the host; the triggers add the marks of `_tv_del` in the same statement |
| seal (segment row, image parts, manifest `version` and `watermark`, absorbed marks) | one savepoint, inside the host's transaction if it calls `publish` there, else its own transaction | the adapter, `publish` |
| merge (inputs removed, outputs written) | one savepoint, same rule | the adapter, `publish_merge` |
| graph build for a seal or a merge | no transaction, no lock | the caller's thread, from a read snapshot |

**Rollback reaches the core's memory by never leaving it there.** The core holds three kinds of state: immutable segments (cached by `(id, uid)`), the plan of a seal or merge (a value that is checked at publish), and the handle (`instance`, fingerprint). None of them is a copy of mutable database state, so a rollback needs no hook. SQLite's `rollback_hook` is not used, for two reasons: it runs on one connection only, and a handle may be used from several; and a cache that is checked against the table at each read is correct for every ordering of commit and rollback, with or without the hook. The rule that keeps this true: **no field of the handle may hold a value that a transaction wrote**. A review item for every slice. If a later feature needs one (a count, a tail copy), it is read inside the transaction and keyed by `manifest.version` plus `instance`, and rolled back with a `rollback_hook` only as a cache drop.

**What a search keeps ([#735](https://github.com/humemai/tiervec/issues/735)).** A handle keeps the last snapshot that a search read (the tail as a flat index, and the rows of each segment that a mark hides), at most twice `tail_limit` rows of it (a tail is above `tail_limit` while its seal builds), with the tag of the snapshot it was read in. This is the "tail copy" of the rule above, and it follows the rule: the tag is read in the same snapshot as the data, so the cache is checked against the database at each search and a rollback needs no hook. The tag is the manifest's `instance` and `stamp`, the schema cookie (`PRAGMA schema_version`), and the last `(seq, token)` of the change log. The log gets one entry `(seq, id, token)` for each change of a row, in the transaction that makes the change: from the host triggers (insert, update, delete, so also `INSERT OR REPLACE`, which fires the insert trigger of the new row), or from `add` and `delete` of an own-vector index. The `stamp` is a random number that the manifest update of a seal and of a merge replaces. Both are random where it counts, so a rollback, also to a savepoint, takes entry and stamp back with the change, and neither comes back with other contents, as a counter would: equal tags mean the same tail, the same hidden rows and the same segments, whichever connection or process wrote them. A snapshot with another tag than the kept one (an own uncommitted change, a rolled back one, a commit of another connection or process, an older snapshot of a reader, a dropped and made again index, a schema change) patches the kept state from the log. It reads the entries from the last one that it had; when that exact entry is not the first one read, or the `stamp` differs, it reads the whole log and compares the last token of each id with the kept one. A database made before the change log is refused by `open`, which says how to drop it (over a host column its triggers go by hand first, because `drop_index` drops only the triggers that this build makes). What the cost of a write is: one appended row. The log needs only the last entry of each id that is a tail row. A seal removes the rest, and so does `settle`, which `maintain` calls when the log holds more than twice `tail_limit` entries and more than twice what the last one left. A `settle` that removes an id (not only a superseded entry) also replaces the `stamp`, so that every reader reads the whole log once. A connection that may not read the log keeps nothing and reads at every search.

**Reopen and crash.** SQLite recovers the file when the first connection opens it (replay the WAL, or roll the journal back). The adapter then reads the manifest. Because a seal, a merge, and their marks are each one savepoint, a committed database holds the manifest, segment rows, and images of one consistent state, and a killed transaction holds none of them. There is nothing for the adapter to replay. After recovery:

1. `open` reads and checks the manifest (as today).
2. A `check` call (slice 3) verifies that every `_tv_seg` row has image parts of the stored length and a header that parses, that no image or mark names a missing segment, and that `watermark` is at least the largest id in a segment (host-column mode). A host runs it after an unclean shutdown that it detects; the adapter does not run it on every open, because it reads every image.
3. A failed `check`, or a corrupt image found by a search, is not repaired in place: the host drops the index and rebuilds it from its table (`drop_index`, `create_over`, one seal). The index is derived data. The rebuild path is tested in slice 3.

**WAL mode.** WAL is the expected mode and works as the other modes do, because the adapter uses only SQL. Three points matter. The write lock is the database's single writer; `publish` holds it only while it writes the image, so the build (the long part) never holds it. A reader that began before a publish keeps its snapshot, so a search that is running keeps seeing the old segments (the cache is keyed by `uid`, so both generations may be in it). A WAL that grows while a long reader pins it is the host's checkpoint policy; image parts make the WAL large (a merge writes the size of its outputs), so slice 4 measures it and advises `wal_autocheckpoint`. In rollback-journal mode a writer waits for readers: the adapter holds no read cursor across the build for that reason (1092).

**Concurrency with the single writer.** At most one transaction writes. Seal and merge are optimistic: plan on a read snapshot, publish with a `version` check, `Ok(false)` when another publish won. Every publish begins with a read, so under WAL it needs the upgrade to be safe; see departure 2. With `BEGIN IMMEDIATE` a publish waits for the busy handler of the host's connection and then runs against the latest state, so a stale plan ends as `Ok(false)` at the version check and not as a busy error. The adapter sets no busy timeout of its own: that is a host setting.

**Cost per write** (own-vector mode; host-column mode has no adapter statements per row, only the triggers').

| Event | Statements and bytes |
|---|---|
| `add` | 1 select, 1 upsert of the row (vector, 4 `dim` bytes plus the row overhead), 1 log entry, 1 mark when the old copy is in a segment |
| `delete` | 1 delete with `RETURNING`, 1 log entry, 1 mark at most |
| host row update or delete (host column) | the host's statement plus one upsert into `_tv_del` and one log entry by the triggers |
| seal of `n` rows | one image of about `n` times (codes + links + ids), written once, plus one `UPDATE` per row (own-vector) or one for the watermark |
| merge | every input image read, one or more output images written: bytes written equal the bytes merged |
| search | one scan of `_tv_seg`, the new log entries (over its own vectors also one scan of `_tv_del` per segment), the exact scan of the tail, and a point read per rescored candidate |

Figures for these are a measurement and belong in the benchmark issue, not here.

## 3. Test plan

Each item says what it asserts and which slice builds it. All run on `sqlite-bundled`, in the existing CI step (`rust.yml`, "SQLite adapter").

| Test | Asserts | Slice |
|---|---|---|
| Kill -9 in a loop (`rust/tests/sqlite_crash.rs`) | child writes steps of rows, deletes, a seal inside the transaction, and `maintain`; the parent kills it after N steps and a delay; after reopen: `integrity_check` is `ok`, the live ids are those of a whole number of steps (the last reported one or the next), each segment row has an image, hits are live ids, and the next child continues from the same file | 1 |
| Kill at each named step of a publish (`sqlite_crash.rs`, feature `kill-points`) | a child with `TIERVEC_KILL_AT` ends itself with SIGKILL at a named step: seal at `seal.bumped`, `seal.segment_row`, `seal.image_part.K` (K = 0..3, images are several parts under a 2048-byte value limit), `seal.end` (all written, not committed); merge at `merge.bumped`, `merge.inputs_removed`, `merge.segment_row.0`, `merge.image_part.K`, `merge.rows_moved`, `merge.end`. Run for own-vector and host column, a seal on an idle connection and inside the host's transaction. The parent asserts `integrity_check` ok, segment rows equal image rows, no deleted hit, and the state (count, tail, segments, parts, manifest version, hits) equal to the one before the call; then the call runs to its end | 2 |
| Rollback matrix (`sqlite_txn.rs`) | host `BEGIN` or `BEGIN IMMEDIATE`, then add, delete, replace, seal, or add, delete, seal together (own-vector, and host-column writes), `ROLLBACK`; the answers of the index (count, tail, segments, manifest version, hits of 50 queries) equal those before the `BEGIN`, on the same handle, on a second connection, and after a reopen. Merge is refused inside a transaction, so it is not in the matrix; `create`, `drop_index`, and the savepoint rollback of the host inside a seal stay with the existing tests (`sqlite.rs:170`, `:231`) | 2 |
| BUSY_SNAPSHOT (`sqlite_txn.rs`) | two connections in WAL: A reads, B tries to commit between A's read and A's write; before the fix an error (departure 2), after it A holds the lock and B waits; a stale plan gives `Ok(false)` | 2, done |
| Fault injection | the repo has a fault hook for the file tier only (`crash.rs`). For SQLite use a custom VFS wrapper (`rusqlite` does not expose one) in the test crate, or SQLite's `SQLITE_FCNTL` test hooks, to fail a write or a sync after k calls and to drop unsynced writes at a simulated power cut. Asserts the same invariants as the kill test. If neither is available in the bundled build, the item stays open and the kill test with `synchronous=FULL` is the evidence | 3 |
| Reopen after an unclean copy | copy the database file and `-wal` while a writer runs (a crash-consistent snapshot), open the copy, `check` | 3 |
| Check call | corrupt one image byte, drop one image row, drop a segment row: `check` names each | 3 |
| Store-once | host-column index: the file size grows by codes and links only, no fp32 copy, rerank from the host table; checked by `dbstat` | exists (#577), keep |
| Host column in fp16 (`sqlite_host_fp16.rs`) | `create_over_as` with `HostPrecision::F16`: hits and score bits equal those of an fp32 index over the widened values (plain, `sq8Only`, three metrics, tail, updates, deletes, merge); the precision is stored and checked on reopen; wrong lengths and non-finite values; section 6 | exists (#692) |
| Cold start and WAL growth | time and bytes of the first search after reopen; WAL size after a merge. Measured on the Tower queue, not on the laptop | 4 |

## 4. Slices, in order

1. **Kill test (done).** `rust/tests/sqlite_crash.rs` and its CI line. No change to `sqlite.rs`. Result: it passes today (6 kills in 0.5 s), so the atomicity of the adapter under `kill -9` is now tested, not only claimed.
2. **Busy upgrade (departure 2), named-step kills, rollback matrix. Done.** `atomically*` begin with `BEGIN IMMEDIATE` on an idle connection; read-only calls use `reading`; the three test groups of section 3 are `sqlite_txn.rs` and the `steps` module of `sqlite_crash.rs`.
3. **`check` call and rebuild path; fault injection** if a VFS hook is available.
4. **Paged images.** Read a segment by parts or by page (`sqlite3_blob_open` incremental I/O) and keep one parsed copy per process, so reopen is not O(index bytes). Needs the segment reader to take a positioned read; a larger change to `segment.rs`, gated on a measurement of cold start from slice 3.
5. **Incremental `hidden_bits`** (cache by `manifest.version` and the mark count), and the host-column triggers' cost under a bulk update. Done in #735 in the whole: the marks are kept with the tail under the tag, and read again after every change; an incremental form that reads only the new marks is not made.
6. **ArcadeDB adapter** from the same rules ([#649](https://github.com/humemai/tiervec/issues/649)): the host's transaction is the unit, shadow storage is the host's, the core is unchanged.

A later change to the core that adds mutable in-memory state (a delete bitmap kept across calls, a built-in tail copy) must be added to this page under "Rollback reaches the core's memory" first.

## 6. Precision of the host column ([#692](https://github.com/humemai/tiervec/issues/692))

`create_over` reads each vector from the host column as little-endian fp32. `create_over_as(.., HostPrecision::F16, ..)` reads it as little-endian IEEE 754 binary16 (`2 * dim` bytes), so the host stores half the bytes. This is the precision of the host's own column. It is not `graph.fp16` ([DESIGN.md](DESIGN.md), [SEGMENT-FORMAT.md](SEGMENT-FORMAT.md#the-fp16-copy)), which is tiervec's fp16 copy inside a segment and which an index over a host column refuses, because it keeps no vector of its own.

- **Declared, stored, checked.** The precision is an argument at creation and a nullable manifest column `host_prec` (`NULL` is fp32). `open` reads it, so a connection needs no argument; `open_as(.., precision)` returns `Error::Mismatch` when the index holds another one; `host_precision()` reports it. It is never guessed from the length of a blob, and a blob of the wrong length for the declared precision is refused as before (`Corrupt` in a seal or a tail scan, a missing candidate in a rescore, a refused merge plan). A manifest from before the column opens as fp32. The precision is not in `Config` and not in the fingerprint, so the fingerprint of every index is what it was.
- **Where the column is read.** The tail of a search, the rescore (`HostRows`), the tail of a seal, and the live rows of a merge with its unreadable-row check. Each widens through one function, with the `widen_f16` kernel of `quantkernel` (F16C, NEON, or portable). Widening is exact, and everything after it is the code of the fp32 path, so the hits and score bits equal those of an index over the same values as fp32. `graph.sq8Only` reads the column in the tail, seals, and merges only, and needs nothing else. The triggers test the column for NULL, and the plan hashes are over the raw bytes, so both are independent of the precision.
- **Values that fp16 cannot hold.** The host writes the blob. A read applies the rules that fp32 has: no check of a stored NaN or infinity (an fp32 column is not checked either), and an all-zero vector is as for fp32. `encode_fp16(&[f32])` makes a blob and refuses a component that is NaN, infinite, or too large (65,520 or more, which would round to an infinity), so a host that uses it never writes an infinity; a component too small for fp16 rounds to a subnormal or zero.
- **What is not claimed.** Recall and speed of a host column in fp16 are not measured here. S34 judged tiervec's own fp16 copy at 100,000 rows (see S34 in [SCREEN-IDEAS.md](SCREEN-IDEAS.md)); the host column's fp16 values are the same rounding, and the tests show equality with the widened fp32 values, but a result at scale needs its own measurement.
- **Bindings.** The C interface, Python, and Node do not expose `create_over`, so they have no change.

## 7. Codes in chunks of their own

A merge that keeps the graph (`mergeMode` `INSERT`) wrote a whole new image of the large segment, though most of its rows and their 8-bit codes had not changed. In memory the codes already lie in chunks of 16,384 rows that the old and the new segment share ([#796](https://github.com/humemai/tiervec/issues/796)). The database now stores each chunk once. In a growing index (`mergeMode` `GROW`) a chunk holds 256 rows, and the image says so (section `SQ8_CHUNK_ROWS` of [SEGMENT-FORMAT.md](SEGMENT-FORMAT.md)): the rows that come back to a grown graph lie all over it, and a compaction writes only the chunks that they lie in.

The parts of an image at 100,000 rows of 768 dimensions (Cohere Wikipedia vectors, over a host column, codes only, one segment), in bytes a row:

| Part | Bytes a row | At 100,000 rows | At 1,000,000 rows (same bytes a row) | After the change |
|---|---|---|---|---|
| `SQ8_CODES` | 768 | 76.8 MB | 768 MB | chunk rows, written when new or changed |
| `L0_EDGES`, `UP_EDGES`, `UP_OFF` | 118 | 11.8 MB | 118 MB | in the image, as before |
| `IDS`, `VERS`, `BYID`, `LEVEL`, `L0_OFF`, `UP_IDX`, `SQ8_PARAMS` | 41 | 4.1 MB | 41 MB | in the image, as before |

So the image of a kept graph shrinks to about a sixth. What is left is mostly links, which a merge changes all over the graph (new neighbours, repaired lists, rows numbered again), so they are not worth chunking. `BYID`, `L0_OFF`, and `UP_IDX` (12 bytes a row) could be computed at open instead of stored.

### Tables

| Table | Holds |
|---|---|
| `<name>_tv_chunk` | `(id, part, uid, bytes)`: the codes of one chunk, cut into parts of at most 1 MiB. `id` comes from `next_chunk` of the manifest, `uid` is random. A row is never updated. |
| `<name>_tv_ref` | `(seg, k, chunk)`: chunk number `k` of segment `seg`. Part of the image of the segment: written and deleted with the same rules as `<name>_tv_img`. |

The image holds the section `SQ8_CHUNKS` in place of `SQ8_CODES` ([SEGMENT-FORMAT.md](SEGMENT-FORMAT.md), "Codes in chunks"): the rows and the CRC32C of each chunk, and the slot of each row when a chunk still holds removed rows. A chunk that does not match is `Error::Corrupt`, not other hits.

A handle remembers, with each chunk in memory, the `(id, uid)` under which the database has it. Any change of the chunk in memory forgets it. A merge that keeps the graph therefore writes only the chunks it added to or copied to drop removed rows.

### Why it is safe

The one rule: **a chunk row is deleted only when no ref row names it, and a ref row is only made in a statement or transaction that knows the chunk is whole.**

- A new chunk: its first part and its ref row are written in one transaction, so no committed state has the chunk without the ref. Each further part is inserted only if that ref row is still there.
- A chunk that the database already has: one statement inserts the ref row if the chunk has this `uid` and all its bytes. SQLite runs one writer at a time, so no cleanup can come between the check and the insert. When the statement inserts nothing, the chunk is written again.
- The tag in memory is only a hint. After a rolled back transaction it may name a chunk that is gone or, when the counter gave the `id` out again, another chunk. The `uid` then differs.
- Ref rows are deleted by the rule of image rows: their segment is not in `<name>_tv_seg`, and it was taken by a merge, or no plan of this handle holds it and its id is older. A stale staging of another handle can lose its ref rows and so its chunks. Its publish then counts its ref rows and the bytes of their chunks, finds them short, and refuses. The plan is made again.
- A live segment keeps its ref rows, so its chunks stay, also when an older segment that shares them is cleaned up.
- A reader with an old snapshot reads segments, images, refs, and chunks in one read transaction, so it sees all of them as they were.
- A kill leaves either a staged image (ref rows and chunks that the next cleanup deletes) or a published segment with all its rows. The publish writes no chunk when the plan was staged.

### What it costs

- A database made before this change is refused by `open` with a message that says so. No release wrote that layout, so nothing is migrated. A build from before the change refuses a new image because `SQ8_CHUNKS` is a required section that it does not know.
- A stored chunk keeps rows that were removed since it was written, until a merge copies it: 20 to 28 percent more code rows than the segments hold, in the runs below. An open leaves those rows out of memory and remembers, with one bit a row of the chunk, which rows of the stored chunk it holds, so that a reader holds what it held before and can still name the chunk. A merge counts the removed rows of the stored chunk when it decides what to copy, as if the handle had never been closed.
- Only SQ8 codes are chunked. The fp32 rows and the fp16 copy in the images of an index with its own vectors are written whole, as before.

### Measured

`rust/examples/churn_bytes.rs`: a host column of Cohere Wikipedia vectors (768 dimensions), codes only, centered, `mergeMode` `INSERT`, as many rows changed as there were at the start, in batches of 5,000 (60% updates, 20% adds, 20% deletes) with `maintain` after each. Bytes are `write_bytes` of `/proc/self/io` per added or updated row, with a checkpoint after each step, on a laptop. "Index" is what `maintain` wrote; "total" adds the host's own writes and the triggers (13 to 14 kB, the same before and after). "Segments" is the default settings, "one graph" is `maxSegments` 1 and `tailLimit` 5,000.

| Rows, settings | Index, kB a row, before | after | Total, before | after |
|---|---|---|---|---|
| 100,000, segments | 17.9 | 10.1 | 30.5 | 22.7 |
| 100,000, one graph | 24.1 | 11.3 | 36.8 | 24.1 |
| 300,000, segments | 24.4 | 12.0 | 38.0 | 25.8 |
| 300,000, one graph | 71.1 | 19.8 | 84.9 | 33.4 |

At 300,000 rows, memory after an open and a first search was 285 MiB before and 288 MiB after (segments), and 291 and 293 MiB (one graph); the peak of the open fell from 560 to 390 MiB and from 568 to 370 MiB; the database file grew by 1 to 3 percent; and the peak of the churn rose from 719 to 737 MiB and from 664 to 687 MiB. 1,000,000 rows were not measured.
