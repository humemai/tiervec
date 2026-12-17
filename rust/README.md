# tiervec in Rust

The implementation of tiervec going forward. The Java implementation was removed on 2026-12-17 (last state: branch `java-final`), and Rust no longer follows it. The parity goal of 2026-12-08 ([issue #71](https://github.com/humemai/tiervec/issues/71)) is met except for one capability; the segment format stays the contract with the Java files, and ArcadeDB is to use this crate through its C interface ([#649](https://github.com/humemai/tiervec/issues/649)). Today the crate reads sealed segments and searches them (Java writes the files, and this crate reads them), and it has the in-memory write path of a tier: `add`, `delete` and `apply` into a flat tail, and a search of any view as of its version. It seals (`seal_now`) and checkpoints a directory that Java opens, and opens a directory that Java wrote, with its tail and after a crash; it merges segments (`merge_now`); mapped vectors (`vectorStorage MAPPED`) and the memory budget (`set_memory_budget`, `Error::BuildRefused`) are built; the background merge worker (`spawn_merge_worker`) and `mergeRatePerSec` are built; the compact layout (`vectorStorage AUTO`, `relayout_now`, `compactEfSearch`) is built; `mergeMode INSERT` is built; `HostEnv` (`create_in`, `open_in`: the host's budget and build permits) chooses the layout of `open` and the automatic segment limit; `open_records` reconciles a directory with a host's `RecordSource` (epoch, durable prefix, liveness, replay) and `rebuild_from_snapshot` rebuilds while writes go on (phases 5b and 6 of [docs/RUST-PARITY.md](../docs/RUST-PARITY.md)). It also has a SQLite adapter that stores an index inside a SQLite file, with merge and maintain (details in [The SQLite adapter](#the-sqlite-adapter), below). It is not published and its API can change at any time. Its dependencies outside the standard library are `arc-swap`, which holds the current view, `memmap2`, which maps segment files, `sha2`, which hashes the fingerprint of a configuration, and `libc` and `windows-sys` for the directory lock.

```rust
use tiervec::{Scratch, SealedIndex, SearchParams};

let index = SealedIndex::open("index-directory")?;
let mut scratch = Scratch::new();
let allow = |id: i64| id % 2 == 0;
let hits = index.search(&query, &SearchParams::new(10, 100).filter(&allow), &mut scratch)?;
```

## What it covers

| Part | Java | Rust |
|---|---|---|
| Segment file, with every section checksummed | `SegmentReader` | `Segment` |
| Generation file (manifest, tombstone section, tail section), with the fallback to an older generation | `Manifest`, `TieredIndex.open` | `SealedIndex::open` |
| fp32 dot and squared L2, SQ8 dot, in the summation order of the JVM | `VKern`, `Kernels`, `NKernels.dotF8N` | `SumOrder` |
| Build precision (issue #642, no Java form yet): the distances that pick neighbours at insert read fp32 (default), the fp16 copy (F16C), the SQ8 codes against the decoded row, or the codes of both sides (int8 dot: AVX-VNNI, AVX2, NEON `sdot`) | `BuildPrecision` (no `Sq8Sym` there) | `GraphParams::build_precision`, `src/quantkernel.rs`, `examples/build642.rs` |
| Graph search: upper layers, beam, filters, scan-first plan, visit budget, exact scan (ranked on the codes, best 100 rescored, when the graph has them), SQ8 rescore | `SealedGraph`, `FilterPlan` | `Segment::search` |
| Search over several segments: hidden rows, newest segment first, one shared fp32 rescoring list of `ef` rows for segments with SQ8 codes, merge by score and id | `TieredIndex.search` | `SealedIndex::search` |
| The tier in memory: `add`, `delete`, `apply`, the flat tail, versions, the view, search at a version, `close` | `TieredIndex.add`, `delete`, `apply`, `search`, `View`, `FlatIndex.searchAt` | `TieredIndex`, `Batch`, `View` |
| The seal: `seal_now` freezes the tail, builds the graph of [docs/GRAPH-BUILD.md](../docs/GRAPH-BUILD.md) off the write lock, publishes one segment; the segment file is written by `Segment::write` | `TieredIndex.sealNow`, `GraphIndex`, `SegmentWriter` | `TieredIndex::seal_now`, `Segment::write` |
| The flat index: exact, SQ8 and binary scans with an fp32 rerank, replace, delete, filter, compaction, and the file of `serialize` | `FlatIndex` | `FlatIndex`, `Sq8Kernel` (`src/flat.rs`; `tests/flat_interop.rs` against Java in both directions) |
| The IVF index: k-means centroids (the generator, seeding and sums of Java), lists with SQ8 codes, overlap, lazy training, retrain with a log, compaction, filters that keep probing | `IvfIndex` | `IvfIndex`, `IvfParams` (`src/ivf.rs`; `tests/ivf_interop.rs` reproduces the lists and answers of Java) |
| `Config` with its 17 settings, the defaults, the text form, `reconfigure` of the search-time keys | `TieredIndex.Config`, `ConfigMap` | `Config`, `TieredIndex::reconfigure` |

## The write path

The names and the semantics are those of the Java `TieredIndex`, so that the two documents can be read side by side; the signatures are Rust's (`Result`, borrowed slices, `&self` so that a tier is shared by an `Arc`).

```rust
use tiervec::{Batch, Config, IdVector, Metric, Scratch, SearchParams, TieredIndex};

let tier = TieredIndex::create(3, Metric::L2, Config::defaults())?;      // new TieredIndex(3, Metric.L2, cfg)
tier.add(7, &[1.0, 0.0, 0.0])?;                                          // add(7, v): a reused id replaces
let was_live = tier.delete(7)?;                                          // delete(7): true when the id was live
tier.apply(&Batch::new(                                                  // apply(batch): adds, then deletes,
    vec![IdVector { id: 8, v: vec![0.0, 1.0, 0.0] }],                    // one hold of the write lock,
    vec![7],                                                             // one published view
))?;
let mut scratch = Scratch::new();
let hits = tier.search(&[0.0, 1.0, 0.0], &SearchParams::new(10, 200), &mut scratch)?;
let view = tier.view()?;                                                 // the view of this moment; it answers as of its version
let same = view.search(&[0.0, 1.0, 0.0], &SearchParams::new(10, 200), &mut scratch)?;
```

| Java | Rust |
|---|---|
| `new TieredIndex(dim, metric, cfg)` | `TieredIndex::create(dim, metric, cfg)` |
| `TieredIndex.open(dir, cfg)` | `TieredIndex::open(dir, cfg)`: the sealed segments of a directory, then writes in memory; nothing is saved, and a directory with a tail is refused |
| `add(id, v)`, `delete(id)`, `apply(Batch)` | `add`, `delete`, `apply`; a vector of the wrong dimension is `Error::Argument`, and a batch with one applies nothing |
| `search(q, k, allow, ef)` | `search(&q, &SearchParams::new(k, ef).filter(&allow), &mut scratch)` |
| the view that a search reads | `tier.view()`, a `View` that stays valid and answers as of `view.version()`, whatever is written after |
| `config()`, `reconfigure(Map)` | `config()`, `reconfigure(changes)`: `graph.efSearch`, `compactEfSearch`, `splitBeam`; all or none |
| `Config.toMap()`, `fromMap`, `fromStoredMap` | `to_map()`, `from_map`, `from_stored_map`, with the Java keys |
| `close()`, `ClosedException` | `close()`, `Error::Closed` |

How it works, in short (the reasons are in [the design](../docs/RUST-WRITE-PATH-DESIGN.md#concurrency-model-views-and-reclamation)):

- A `View` is an immutable value: the sealed segments, the tail as far as it was written, and the version. A write builds the next view and stores it with one swap into an `ArcSwap`; a search takes the view that is there and never takes a lock. A view, and a segment that no view holds, is dropped by its last `Arc`.
- Every add and every delete of a live id takes the next version from one counter. A replace or a delete hides the old copy with a mark, one `AtomicU64` per row of a segment or per slot of the tail: the version of the write, set once. A search at version `v` skips a row whose mark is not 0 and at most `v`, so a view keeps answering as of its version while later writes mark more rows.
- `apply` makes all of its changes and then publishes one view: a search sees all of a batch or none of it. Applying the same batch again changes nothing visible.
- There is no `unsafe` code in the write path. The vectors of the tail are stored as `AtomicU32` bits and copied per row at a scan, which costs a little against a plain slice; the tail is small by design, and a benchmark decides whether that matters.

Tests of the write path (all in CI, `.github/workflows/rust.yml`): the model test (`tests/model.rs`, random operation lists against a plain reference model, on an empty tier and on the golden directories), loom (`tests/loom.rs`), shuttle (`tests/shuttle.rs`), and Miri on the safe core.

```
cargo test --release --test model
RUSTFLAGS="--cfg loom" cargo test --release --test loom
RUSTFLAGS="--cfg shuttle" cargo test --release --test shuttle
cargo +nightly miri test --lib -- tail:: config:: tiered::      # needs the miri component of a nightly toolchain
```

Under `--cfg loom` and `--cfg shuttle` the cell of the view is a mutex around an `Arc`, because neither tool sees the atomics inside `arc-swap`. Those tests check the order of the stores, the marks, the slot counts and the reclamation; `arc-swap` has tests of its own.

## Mapped vectors

`Config::vector_storage = VectorStorage::Mapped` keeps the fp32 vectors of a segment in its segment file, mapped read-only (`memmap2`), as `vectorStorage MAPPED` does in Java ([SEGMENT-FORMAT.md](../docs/SEGMENT-FORMAT.md#mapped-vectors)). `open` reads every section, the vectors included, to check its CRC32C and maps the vectors only after every check has passed. A tier that has a directory (from `open` or a first `checkpoint`) writes the file of each segment that a seal or a merge builds as soon as the graph is ready, flushes it, checks it and maps it; no manifest names the file until the next `checkpoint`, which does not write it again. The file is `PendingSegments` of Java (`src/pending.rs`): its id is held in the process, the cleanup of a checkpoint or an open keeps it, and it is removed when its segment is dropped before a checkpoint named it. A tier without a directory keeps its segments on the heap. The files and the answers are those of a heap tier (`tests/mapped.rs`, and `tests/dir_interop.rs` in both directions with Java). A row is read from the mapping with no copy, where Java copies it into an array first. `AUTO` is `HEAP` until the layout choice of phase 5b is built. As in Java, nothing may change a segment file while it is mapped; on Windows a mapped file that a cleanup cannot delete stays until a later checkpoint or open.

## The SQLite adapter

With the feature `sqlite` (`sqlite-bundled` also compiles SQLite, for the tests) the crate stores an index in the tables of a SQLite database instead of a directory (issue #499, first slice). `SqliteIndex::create`, `open`, `add`, `delete`, `search`, `seal` (or `prepare_seal` and `publish`) take the host's `rusqlite::Connection`; a `Transaction` derefs to one, so everything an index call writes commits or rolls back with the host's transaction. Reads use the connection's own snapshot, so a search sees the rows of its own open transaction. It has no background worker and no SQL surface yet (#500), and `create` keeps its own copy of each vector in `<name>_tv_vec`. `create_over(conn, name, table, column, ...)` is the store-once mode (#577): the vectors stay in the host column (a BLOB of little-endian fp32, the id is the `rowid`), a segment holds graph links and SQ8 codes only (`docs/SEGMENT-FORMAT.md`, "External vectors"), a search walks on the codes and rescores from the host column through a `VectorSource`, and triggers on the host table note its updates and deletes. It needs `graph.sq8`. Both `create` and `create_over` accept `graph.sq8Only` (#597, `docs/SEGMENT-FORMAT.md`, "Codes only"): a segment keeps its SQ8 codes and no vector, a search scores sealed rows on the codes alone (no rescore, and no read of the host column unless the tail holds rows), seals and merges still read the vectors to build codes, and an index opens only with the setting it was made with (`Error::Mismatch` otherwise); its tests are `tests/sqlite_host.rs`. A segment image is stored in parts, one row each of `<name>_tv_img` (`seg`, `part`, `bytes`), and read back as the concatenation in `part` order, so an image of any size fits on a stock SQLite (a value cannot pass `SQLITE_LIMIT_LENGTH`, 1 GB by default; a part is at most 256 MiB and at most half of the connection's limit) (#630); the parts are written and deleted in the transaction of the segment row, and an index made before this layout (one `image` column in `<name>_tv_seg`) is not read. Segments are merged in the host's tables too: `prepare_merge` picks segments by the rules of the file tier (`max_segments`, `merge_fan`, `dead_fraction`, `merge_trigger_ratio`) and builds their live rows into segments of at most `max_segment_rows` rows (one, unless they do not fit in one) with no lock held, `publish_merge` swaps them in one savepoint (the inputs and their marks go, a write that hid a row after the plan read it is carried over, a plan whose inputs are gone is refused), and `merge`, `merge_now` and `maintain` (seal at `tail_limit`, then merge while due; refused inside a transaction) run the steps on one connection. A handle is bound to the index instance it was made or opened for: after a drop and re-create it refuses to merge. `prepare_merge` and its wrappers (`merge`, `merge_now`, `maintain`) need a connection outside a transaction, since a plan is built from committed state; `publish_merge` may run inside the host's own transaction, so the swap commits or rolls back with the host's work. It returns `Ok(false)` for a stale plan (an input is consumed or replaced: plan again), and `Err` for a plan that does not belong to the index (it was dropped and made again, or the plan is of another index): a caller that retries only on `Ok(false)` must get a new plan from the current index after an `Err`. A merge also drops the `seg = 0` marks of deleted host rows that no surviving segment holds. An SQLite authorizer that masks a column of tiervec's own tables is refused with an error that names the column: `open` needs `<name>_tv_manifest.instance` (a search-only connection reads the manifest, the segments `id` and `uid`, the image parts `seg`, `part` and `bytes`, the marks `seg` and `id`, and the tail columns: `<name>_tv_vec` `id`, `v`, `seg`, or over a host column the manifest `watermark` and the host id and vector columns), and a merge needs `<name>_tv_del.seg` and, with own vectors, `<name>_tv_vec.seg`. `maintain` is the call a host makes after a commit (rollback-journal mode has no other time to build). The tests are `tests/sqlite.rs` and `tests/sqlite_merge.rs`: `cargo test --features sqlite-bundled --test sqlite --test sqlite_host --test sqlite_merge`.

## The C interface

`rust/c` is the crate `tiervec-c` (a member of the workspace in `rust/Cargo.toml`): a small C ABI over the flat index, the IVF index and the tiered index, built as a shared library, a static library and an rlib. Handles are opaque (`TvFlat`, `TvIvf`, `TvTier`), every function returns a status code (`TV_OK` is 0) and the text of the last error of the thread is `tv_last_error()`, a panic is caught at the boundary (`TV_ERR_PANIC`), and a null pointer is `TV_ERR_NULL`. A search takes an optional allowed-id callback (`TvFilter`). A tier is created in memory or opened from a directory that the Java build wrote, and `tv_tier_checkpoint` writes one that Java opens; a flat index is saved and loaded in the file format of `FlatIndex.serialize`. The header `rust/c/include/tiervec.h` is generated by cbindgen and checked in: `cargo test -p tiervec-c` fails when it is stale (`TIERVEC_BLESS=1` rewrites it), so a change of the interface shows in review. `TV_API_VERSION_MAJOR` and `TV_API_VERSION_MINOR` are in the header. `rust/c/tests/smoke.c` is compiled with `-Werror` against the header and run by the job `rust`. The interface is 0.1 and unstable; nothing is published.

```c
#include "tiervec.h"

TvFlat *flat = NULL;
tv_flat_new(8, TV_METRIC_L2, TV_QUANT_NONE, 0, TV_SQ8_F8X4, &flat);
tv_flat_add(flat, 7, vector, 8);
int64_t ids[5]; float scores[5]; size_t n;
tv_flat_search(flat, query, 8, 5, NULL, ids, scores, &n);
tv_flat_free(flat);
```

## The Python binding

`rust/py` is the crate `tiervec-py`, built by maturin into the package `tiervec` (PyO3, `abi3-py311`: one wheel per platform for every Python from 3.11). It binds the Rust core directly, not the C interface. Classes `FlatIndex`, `IvfIndex` and `TieredIndex` take a vector as any `float32` buffer (a NumPy row, `array.array("f")`) or any sequence of floats, return hits as `(id, score)` pairs, best first, and take a filter as a callable `id -> bool`. Errors: `ValueError` for an argument, `OSError` for a file, and `TiervecError` with the subclasses `ClosedError`, `LockedError` and `CorruptError`. Writes and searches release the GIL. The tier has `health()` (`"ok"`, `"degraded"` or `"failed"`), `last_error()`, `await_idle(timeout)` and `await_capacity(timeout)` (seconds; they release the GIL while they wait), `maintain()` and `metrics()` (a dict of the Java names, such as `tiervec.seals`, to integers) of the background maintenance of phase 6. The tier keeps its own worker thread; the push form of the metrics (`bind_metrics`) and a host that the caller supplies are not exposed. `rust/py/tests` runs against the wheel, including directories that the Java build wrote. Not published: the version is `0.0.0.dev0`. Build and test:

```bash
uvx --from maturin==1.16.0 maturin build --release -m rust/py/Cargo.toml -o target/wheels
uv run --no-project --with target/wheels/tiervec-*.whl --with pytest pytest rust/py/tests
```

The type stubs are `rust/py/python/tiervec/_tiervec.pyi`.

## The Node binding

`rust/node` is the crate `tiervec-node` and the npm package `tiervec` (napi-rs, Node-API 8; `private`, nothing is published). It binds the Rust core directly. Classes `FlatIndex`, `IvfIndex` and `TieredIndex` take a vector as a `Float32Array` or an array of numbers, return hits as `{ id, score }`, best first, and take a filter as a function `(id) => boolean`. An id is a JavaScript number and must be a safe integer. Errors are exceptions. The tier has `health()` (`'ok'`, `'degraded'` or `'failed'`), `lastError()`, `awaitIdle(timeoutMs)` and `awaitCapacity(timeoutMs)` (each returns a promise: the wait runs on the thread pool and the event loop goes on), `maintain()` and `metrics()` (an object of the Java names, such as `tiervec.seals`, to numbers) of the background maintenance of phase 6. The tier keeps its own worker thread; `bind_metrics` and a host that the caller supplies are not exposed. `npm run build` (the pinned `@napi-rs/cli`) writes `index.js`, `index.d.ts` and the `.node` file, which are not checked in; `npm test` runs `node:test` against them, including directories that the Java build wrote (`rust/node/test`). See [rust/node/README.md](node/README.md).

## What it leaves out (so far)

- **Merge and compaction** (phase 5), and **the seal by itself**. `seal_now` is the only way to seal: there is no `tailLimit`, no worker, no `hardTailFactor` back pressure. The graph build uses one thread whatever `build_threads` says, and refuses `outside_draws` above 0. A sealed segment is in memory unless `vectorStorage` is `MAPPED` (below).
- **The directory, as built in phase 4** ([#434](https://github.com/humemai/tiervec/issues/434)). `TieredIndex::open` reads the newest valid generation with its tail and hidden rows, takes the `LOCK` of the directory and deletes the files of older generations; `checkpoint` writes segments, the tombstone file, the tail file and the manifest in the eight steps of [SEGMENT-FORMAT.md](../docs/SEGMENT-FORMAT.md) and writes no new generation when nothing changed. Every filesystem call goes through the `Fs` trait, so the crash tests cut the power at each step (`tests/crash.rs`). A second `open` of a directory in the same process is refused (Java allows it).
- **The directory lock, in the read path.** Nothing is written or deleted, and `SealedIndex::open` and `TieredIndex::open` do not take `LOCK` (`DirectoryLock` does, see below). Java deletes the files of older generations at `checkpoint` and `open`, so do not read a directory that another process can write to: an open can then fail on a file that is gone. A host that needs both takes the lock first with `DirectoryLock::try_acquire` ([one process per directory](../docs/SEGMENT-FORMAT.md#one-process-per-directory)).
- `SealedIndex::search` does not split the beam between segments; `TieredIndex::search` does, as `splitBeam` says.

It refuses a few damaged files that the Java reader accepts at load: a row number or an offset in a graph section that is out of range is an error at `open` here, so that a search cannot panic.

## Equal scores

A float sum depends on its order, so each Rust kernel adds in the order of one Java kernel, and the same files give the same ids and the same score bits. The order belongs to the machine and the JVM that would read the files; the files do not record it.

| `SumOrder` | The Java it equals | Default on |
|---|---|---|
| `Lanes8` | JVM, 8 float lanes | x86-64 with AVX2 |
| `Lanes16` | JVM, 16 float lanes (computed with 256-bit registers here) | x86-64 with AVX-512 |
| `Lanes4` | JVM, 4 float lanes | aarch64 |
| `Scalar` | JVM with `-Dai.humem.tiervec.scalar=true`, or without the Vector API module | never |

`SealedIndex::open`, `TieredIndex::open` and `Segment::load` take the default; `open_with` and `load_with` take an order. A JVM can be set to a narrower species (`-XX:MaxVectorSize`, `-XX:UseAVX`), and then the order has to be named.

Limits of the claim:

- A **native image** adds the lanes with `reduceLanes(ADD)`, in the order of the instruction, so its scores can differ from the JVM and from this crate by rounding. No Rust order is made to equal it.
- On **aarch64** the JVM adds the four lanes of its SQ8 dot with `reduceLanes(ADD)` too, which only steers the walk (the hits are scored again in fp32). The crate adds them in pairs.
- Lane counts other than 4, 8, and 16 (some SVE machines) have no order here.
- Not tested: 16 lanes unless the CI runner has AVX-512, Windows, and macOS.

[#214](https://github.com/humemai/tiervec/pull/214) computes the Java lane sum in the same order in a cheaper form, so it changed no result here.

## Test

`cargo test` runs the tests that need no Java. Among them, every SIMD kernel is compared with its portable form, bit for bit, and the model test and the conformance cases run the write path.

The kernels of `src/quantkernel.rs` (the int8 dot and the fp16 dot, squared distance, and widening) have no summation order to match: the int8 dot is exact integer arithmetic, and the fp16 kernels add in one fixed order. Their tests call every form that the CPU has next to the portable form (`dot_i8_forms`, `f16_forms`), so the portable form is exercised on every CI machine, SIMD or not; the extreme codes (-128 against +127 and -127) are in the cases, because a form that adds pairs of bytes in 16 bits saturates there. The AVX2 int8 form sign-extends to 16 bits and uses `vpmaddwd` for that reason, and the AVX-VNNI form uses the non-saturating `vpdpbusd` on the row made unsigned by adding 128, with the surplus taken off. The variable `TIERVEC_QUANT_KERNEL=portable` makes a build, and so a screen run, use the portable forms. No build of this crate uses `target-cpu=native`: the forms are picked from the CPU features when the code runs, and the Arm CI runner (`rust.yml`, `ubuntu-24.04-arm`) runs the `sdot` form where its CPU has `dotprod`.

## Rust writes, Java reads

`tests/seal_interop.rs` builds 36 tiers (three metrics, with and without SQ8 codes, dimensions 3, 37 and 128), seals each twice, and writes the segment files with `Segment::write`. `interop/java/ai/humem/tiervec/RustSealInterop.java` opens each with `SealedGraph.load` and searches; the test reads its answers and compares ids and score bits with its own search of the same file. CI runs it for the default JVM, the scalar twins and 4 lanes (job `rust`, step "Rust writes, Java reads"); the commands are in the header of the test.

## Conformance set

`tests/conformance.rs` reads the golden directories of [`conformance/`](../conformance/README.md) ([docs/CONFORMANCE.md](../docs/CONFORMANCE.md)), which the Java build wrote and keeps in git, so it needs no Java and runs with `cargo test`. It checks the hash of every file, opens a copy of the directory with `SumOrder::Scalar`, and compares every answer with the ids and score bits of Java. It applies the operations that come after the open (`add`, `delete`, `apply`) to a `TieredIndex`, and it replays the operation list of every case that has a `seal` on a new tier: the answers and every segment file must be the ones of Java (`build_check`). A case that Rust cannot pass yet is listed in `conformance/rust-expected-fail.tsv`; the test fails when a case that is not listed fails and when a listed case passes. After a change that makes a case pass, remove its name from the list and run `uv run scripts/parity.py --write` to update [docs/RUST-PARITY.md](../docs/RUST-PARITY.md). The test writes its results to `target/tmp/conformance-results.tsv` (or the path in `TIERVEC_CONFORMANCE_RESULTS`).

```
cargo test --release --test conformance -- --nocapture
uv run ../scripts/parity.py
```

The cross-implementation test has two halves. A Java program (`interop/java`, not part of the library) writes index directories and segment files with deletes, replaced ids, filters, and SQ8, searches them with the library, and records the results. The Rust test reads the same files and must return the same. From the root of the repository, with JDK 25 or 21:

```sh
mvn -B -ntp -q -f java/pom.xml compile
mkdir -p target/rust-interop/classes
javac --add-modules jdk.incubator.vector -cp java/target/classes -d target/rust-interop/classes rust/interop/java/ai/humem/tiervec/RustInterop.java
java -Xbatch --add-modules jdk.incubator.vector -cp java/target/classes:target/rust-interop/classes ai.humem.tiervec.RustInterop target/rust-interop/files
cd rust && TIERVEC_INTEROP_DIR="$PWD/../target/rust-interop/files" cargo test --release --test interop -- --ignored --nocapture
```

CI runs it on x86-64 and arm64 Linux (`.github/workflows/rust.yml`) when the crate or the Java library changes.

### The directory lock

`DirectoryLock::try_acquire(dir)` takes the lock that the Java library takes on the file `LOCK` of an index directory: `fcntl(F_SETLK)` on Linux and macOS, `LockFileEx` on Windows ([the lock call](../docs/SEGMENT-FORMAT.md#the-lock-call)). It is not `std::fs::File::try_lock`, which is `flock` on Unix, and a Java holder does not stop that one. The tests in `src/lock.rs` need no Java. `tests/lock_interop.rs` starts Java as a child process that holds the lock, and Rust must be refused; then Rust holds it, and a second Java process must be refused. It needs only the Java source of the lock:

```sh
mkdir -p target/lock-interop/classes
javac -sourcepath java/src/main/java -d target/lock-interop/classes rust/interop/java/ai/humem/tiervec/RustLockInterop.java
cd rust && TIERVEC_LOCK_CLASSES="$PWD/../target/lock-interop/classes" cargo test --release --test lock_interop -- --ignored --nocapture
```

CI runs it on Linux, macOS, and Windows (the job `directory lock` of `rust.yml`).

## Speed

Not measured. The rules of the comparison with the Java native image, written before any run, are in [`research/71-rust-pilot/PLAN.md`](../research/71-rust-pilot/PLAN.md). Its Rust driver is [`examples/pilot71.rs`](examples/pilot71.rs), which is not part of the library; the rest of the harness is in [`research/71-rust-pilot/harness/`](../research/71-rust-pilot/harness/).
