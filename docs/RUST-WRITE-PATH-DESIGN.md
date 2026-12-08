# Rust build: design of the write path, its tests, bindings and layout

Design for [#71](https://github.com/humemai/tiervec/issues/71), written on 2026-12-08 before any write-path code. It follows the decision of that day: the Rust build aims at full parity with the Java build ([RUST-PARITY.md](RUST-PARITY.md) lists what exists). Marks: **(read)** was read in the source of the project named, **(claim)** is the project's own statement, **(inferred)** is a conclusion drawn here. The figures of the sources are from 2026-12-08 (GitHub and crates.io APIs).

## Method

1. **Port from the specification, not line by line.** The specification is [SEGMENT-FORMAT.md](SEGMENT-FORMAT.md), [DESIGN.md](DESIGN.md) and [PROVIDER-CONTRACT.md](PROVIDER-CONTRACT.md). The Java build is the reference that conformance and cross-implementation tests check against. Where Java and the specification disagree, the disagreement is an issue, and the specification is fixed first.
2. **Never a third implementation.** Other languages bind to the Rust core (see [Bindings and layout](#bindings-and-layout)).
3. **Java stays pure Java**, for ArcadeDB and the native image. Java as a binding over Rust is not decided (see [Questions for the owner](#questions-for-the-owner)).

## What the survey says

The write path of the Java build leans on the garbage collector in one place: a search reads one immutable view, and the collector frees it when the last search lets go ([DESIGN.md](DESIGN.md#atomic-swap-of-the-segment-list)). Rust needs a reclamation rule, and its tests. The files on disk are the same in both builds, so their crash rules come from the format, not from Rust.

Credibility is rated from the figures below: stars, downloads, first release, last push, authors. "One author" means one person wrote most of the commits.

| Source | What it gives tiervec | Credibility |
|---|---|---|
| [arc-swap](https://github.com/vorner/arc-swap) | An atomic pointer to an `Arc`; a writer swaps, readers load, the old value is freed when the last `Arc` drops. Hybrid debt list instead of a lock (read, docs.rs internals page). Its CI runs Miri (read) | High. 457M downloads, 2,340 dependents, since 2018, pushed 2026-11-09. One author |
| [crossbeam-epoch](https://github.com/crossbeam-rs/crossbeam) | Epoch-based reclamation: pin, defer, free after every pinned thread moved on. CI runs Miri, sanitizers and a loom job (read) | Top. 896M downloads, since 2017, pushed 2026-12-03, a team. Version 0.9.x, not 1.0 |
| [lance](https://github.com/lance-format/lance) | Table versions as immutable manifests; one writer wins by put-if-not-exists; losing writers rebase, retry, or fail (read, lance.org format pages) | High, young. 7.4k stars, 1,002 open issues, since 2022, three main authors, a company behind it. Crate at 15.0.0, so breaking changes are frequent. I found no fault-injection test in it (shallow search) |
| [tantivy](https://github.com/quickwit-oss/tantivy) | Immutable UUID-named segments, a small `meta.json` replaced atomically at commit, delete bitsets as separate immutable files, background merges by a `MergePolicy`, old files removed by a "living files" garbage collection (read, ARCHITECTURE.md and `segment_updater.rs`). A `failpoints` feature with the `fail` crate and its own test target (read) | High. 16.6k stars, 24M downloads, since 2016, two main authors, Quickwit behind it. Version 0.x |
| [redb](https://github.com/cberner/redb) | Crash-safe commit design: write data with checksums, flip a primary slot, `fsync`; recovery picks the slot with the newer valid transaction; a page is reused only when no reader holds an older root (read, `docs/design.md`). It states its assumptions about the file system | High. 18.7M downloads, 631 dependents, since 2018, pushed 2026-12-02. One author |
| [fjall](https://github.com/fjall-rs/fjall) | A living LSM engine with sealed memtables, flush and compaction threads, and a promise of a stable disk format (claim) | Medium-high. 2.5k stars, 2.5M downloads, since 2023, one author. Its testing is not described in what I read |
| [sled](https://github.com/spacejam/sled) | Ideas only. README says beta and unstable, the last crate is `1.0.0-alpha.124` from 2024-10-11, last push 2026-04-04 (read) | Popular (9.3k stars), not a dependency candidate |
| [usearch](https://github.com/unum-cloud/USearch) | A baseline for search speed and for how one core serves many languages. No crash-recovery design (inferred from the files read) | Medium-high. 4.4k stars, one author, a company (Unum). The C API header was rewritten in 2026-10 and has no stability policy that I found |
| [hnsw_rs](https://github.com/jean-pierreBoth/hnswlib-rs) | Reference for a Rust HNSW with parallel insert and dump and reload; no crash safety or views (claim) | Medium. 258 stars, one author, 1.6M downloads |
| [loom](https://github.com/tokio-rs/loom) | Exhaustive search of thread interleavings under the C11 memory model. It treats `SeqCst` weaker than the standard and cannot scale past a few threads and operations (read, README) | Very high. 87M downloads, 779 dependents, Tokio project |
| [shuttle](https://github.com/awslabs/shuttle) | Randomized scheduling with replay of a failing seed; it says that it is not sound (read, README), and scales to bigger tests than loom | Medium-high. 1.1k stars, AWS maintainers, 131 dependents, version 0.9.x |
| [Miri](https://github.com/rust-lang/miri) | Detects undefined behavior and some data races in unsafe code; cannot call foreign functions, little file-system support with isolation on (read, README) | Very high. Part of rust-lang |
| [fail](https://github.com/tikv/fail-rs) | Named failpoints compiled in behind a feature, global state, so a test binary of its own. Proven in tantivy (read) | Medium-high. 26.6M downloads. Last crate release 0.5.1 is from 2022-10, the repository was pushed 2026-11 |
| RocksDB `FaultInjectionTestFS` | The design to copy for a fault-injecting file system: wraps a base file system, tracks what is synced, drops unsynced data or files, injects errors per operation by probability, freezes and restores state (read, `utilities/fault_injection_fs.h`) | Very high (RocksDB). It is C++, so only the design carries over |
| Rust crates for a simulated file system (`dev-chaos`, `fstool`, `obj-core`) | Found by one web search, thin evidence | Not vetted: no figures read. I do not depend on them. I found no widely used Rust equivalent of the RocksDB wrapper, so tiervec writes its own small one |

Not checked: how Lance removes old versions, and whether redb or fjall has a simulated file system. The ALICE paper (OSDI 2014) and the rule that follows from it (flush the file, rename it, flush the parent directory) are already how [SEGMENT-FORMAT.md](SEGMENT-FORMAT.md#publish) publishes a generation.

## Concurrency model: views and reclamation

**Choice: `ArcSwap<View>` where `View` is an immutable value behind an `Arc`. Reclamation is the reference count of the `Arc`.**

- A `View` holds the list of `Arc<Segment>`, the active tail slice, the frozen tail, and the version, as the Java view does. A search loads the view once (`arc-swap` `Guard`, or `load_full` when it must outlive the call), and answers from it. A writer builds the next view and stores it with one swap. A seal or merge swaps in the same way.
- A segment is shared by `Arc` between views. A segment that no view holds is dropped by the last search that let go of it, and then its file may be removed (the file rule is under [Checkpoint](#checkpoint-and-crash-recovery)).
- Why not epochs: epoch reclamation (`crossbeam-epoch`) fits a structure whose nodes are freed one by one. Here the unit is a whole view or segment, a few swaps per second, and a search holds a view for milliseconds. A reference count costs two atomic operations per search and no unsafe code, which Miri and loom can then check without our own protocol. (inferred) `arc-swap` removes the cost of the shared count on the load path with its debt list (read).
- The marks that Java changes in place (the version at which a row was hidden, one `long` per row) become `AtomicU64` per row, written with `Release` and read with `Acquire`, set once and never cleared, as in Java. A search at version `v` treats a row as hidden when its mark is not zero and at most `v`. Tail slot counts and versions follow the same rule: the view says how many slots it holds, rows beyond are invisible.
- As built in phase 2 ([#426](https://github.com/humemai/tiervec/issues/426)): the cell is `arc_swap::ArcSwap<View>` and a search takes the view with `load_full` (one clone of the `Arc`); the guard of `load` is not used, because a search may hold its view for as long as it likes. The tail is chunks of slots (the first has 8, each next is twice as large), shared by the views, and a view holds the number of slots it may read. The vectors of a slot are `AtomicU32` bits, written `Relaxed` before the swap that publishes them, and copied into a row buffer at a scan; this is what "safe Rust" costs here, and a benchmark decides whether it matters. A segment is shared with its marks by an `Arc<SealedPart>`. The writer keeps the id-to-slot map of the tail (a `HashMap`) under the write lock, so a search never touches it.
- One write lock (a `Mutex`) serializes writers, seals' freeze step, and the publish of a merge result, as in Java. The query path takes no lock.
- `unsafe` is allowed only in the kernels and in mapped sections, behind small types with Miri tests. The view, the marks and the tail are safe Rust.

Rejected: `RwLock<Arc<View>>` (a writer waits for readers, which breaks "a search never waits for a batch"), and a copy of the Java object graph with hazard pointers (more unsafe code for no gain here).

## Batch and apply semantics, identical to Java

The contract is [PROVIDER-CONTRACT.md](PROVIDER-CONTRACT.md) items 6 and 7, and [DESIGN.md](DESIGN.md#batches). In Rust:

- `apply(batch)` takes the write lock once, applies the adds, then the deletes, takes one version per add and per delete of a live id from one counter (a delete of an absent id takes none, as in Java), and publishes one view with one swap. A search that started earlier answers from its view; one that starts later sees the adds and not the deleted ids.
- Applying the same batch again changes nothing visible (idempotent): a delete of an absent id is a no-op, and an add of an id with the same vector replaces it by an equal row.
- `add` of a reused id replaces: it marks every visible copy hidden at the new version. `delete` returns whether an id was live.
- Duplicate ids resolve newest source first: active tail, frozen tail, segments.
- The tests below run the same operation lists against Java and Rust and compare the hits.

## Seal, merge and compaction threads

- The host owns threads (contract item 4). The Rust core takes a `HostEnv`-like trait (`spawn`, `permit`, `memory_budget`, `metrics`, `schedule`), and a standalone implementation with one worker thread and a few build threads, as Java has. No `tokio` dependency in the core.
- Seal: freeze the tail under the write lock, build the graph and write the segment off the lock, publish with one swap. Merge and compaction (layout change) work as in [DESIGN.md](DESIGN.md#merge): build off to the side, copy the marks set meanwhile at the swap, swap once. The work lock that keeps `checkpoint`, `sealNow`, `mergeNow` and a rebuild from overlapping is a second `Mutex`.
- **Corrected in phase 3 ([#431](https://github.com/humemai/tiervec/issues/431)).** This page said that graph builds need not equal Java's graph bit for bit. That was too weak: the build of Java with one thread is a function of its input, and [GRAPH-BUILD.md](GRAPH-BUILD.md) specifies it. The Rust build follows it and writes the segment files of the conformance set byte for byte, so where Java is deterministic the check is equality of bytes. Only a build with several threads, which depends on thread scheduling, is checked by recall and structure ([CONFORMANCE.md](CONFORMANCE.md#graphs-that-no-build-reproduces)).
- As built in phase 3: `TieredIndex::seal_now` takes a second mutex (the work lock) for the whole seal, freezes the active tail under the write lock (the tail writer moves into the writer as the frozen tail, and a view holds a snapshot of both), builds off the write lock, and publishes under it. A write that hides a row of the frozen tail retires the slot in the frozen tail and remembers `(id, version)`; at the swap those become marks of the new segment, as `frozen.late` does in Java. A failed build leaves the frozen tail, and the next call seals it. The segment goes through the bytes of its file (`image`, then `Segment::from_image`), so what a search reads is what a reader of the file reads. Left: the worker that seals by itself, the build with several threads, the permit and the memory budget of a seal, and mapped vectors.

### As built in phase 5a: merge ([#439](https://github.com/humemai/tiervec/issues/439))

`TieredIndex::merge_now` and `merge_if_due` take the work lock, pick under the write lock with the rules of `pickMerge` (`rust/src/tiered/merge.rs`: `pick` works on the row and hidden counts only, so it is tested without building a graph), and note which rows each input has hidden (`hidden_bits`). Off the write lock they read the rows that were visible then, sort them by version (a stable sort, so a tie keeps the order of the inputs, as `orderByVersion` does), and build with `build_segments`, which is the build of a seal, so a merge with one build thread writes the segment files of Java byte for byte (the case `replay-merge`). Under the write lock the inputs are replaced by the new segments at the end of the list, and every row that an input has hidden since the note is hidden in the new segment with the same mark (`carryOver`). A view that was taken before keeps its inputs; their files go with the cleanup of the next checkpoint. Two things turned out different from the plan above: the rows are copied into one list before the build (Java reads them through a source that holds the inputs), which costs one more copy of the vectors of the inputs; and the marks of a segment are an array of atomics without an order of hiding, so the carry-over walks the rows and compares with the note instead of reading a list of hidden rows from `seenDead` on.

### As built in phase 5b, first part: mapped vectors ([#444](https://github.com/humemai/tiervec/issues/444))

`Segment` holds its fp32 vectors as `Vectors::Heap` or `Vectors::Mapped` (`rust/src/mapped.rs`, `memmap2`); `row_vector` returns a slice of either, so a distance on a mapped row copies nothing (Java copies the row into an array first). `Segment::load_mapped` checks every section, the vectors by reading the section once, and maps it only after the last check. With `vectorStorage MAPPED` a tier that has a directory (`open`, or a first `checkpoint`) writes each segment that `build_segments` makes to `seg-<id>.tvs` at once, flushes it, loads it mapped and holds a `PendingFile` (`rust/src/pending.rs`, the `PendingSegments` of Java) in its `SealedPart`. The id comes from `pending::reserve`: above the floor (`next_seg` of the manifest), above every file in the directory, above every id held. The cleanup of a checkpoint and of an `open` keeps a held id; the next `checkpoint` names the file without writing it (the entry is made from the info of the segment) and lets the id go; a segment that is dropped before that removes its file, and the field order of `SealedPart` drops the mapping before the file is removed (it matters on Windows). A checkpoint into another directory writes the mapped segments there from their image. Two things differ from the plan: Rust needs no copy of a mapped row, so there is no scratch array per thread; and `AUTO` is `HEAP` until the layout choice is built (the next part), where Java's `AUTO` already chooses.

### Memory budget (what it counts, for phase 5b)

In Java the budget is heap against native memory (#399): a heap-resident layout is held against the JVM heap, a mapped one against the page cache that the host's budget names. In Rust every array is native, so the budget counts **resident bytes that the tier owns**: the fp32 vectors, the SQ8 codes and the graph arrays of the segments that are loaded (not the pages of a mapped file that the tier did not touch), the rows of the active and the frozen tail, and, for a build that is about to start, the estimate of its arrays (graph, codes, a copy of the vectors that it reads). A build is refused with `BuildRefused` (the bytes that are needed and the room that there is) when the held bytes plus the estimate exceed the smaller of the host's budget and the configured limit; a refusal of a background build defers it, a forced one returns the error. Tests (5b): the held bytes never exceed the budget over a random list of operations with merges, a build whose estimate does not fit is refused with the numbers, and the held bytes that the tier reports equal the sum of the lengths of its arrays.

## Checkpoint and crash recovery

The files are the ones Java writes ([SEGMENT-FORMAT.md](SEGMENT-FORMAT.md#publish)): segment files, the tail file, `manifest-<generation>.tvm`, the tombstone file, `LOCK`. The Rust publish follows the same eight steps in the same order: write and flush the files, write the manifest to a temporary name, flush, rename to `manifest-<generation>.tvm`, flush the directory, then delete the older generation. The rename is the only moment a generation becomes visible. This is the same pattern as tantivy's atomic `meta.json` and redb's commit order (read), and it needs no new format.

- All file operations go through one trait (`Fs`: create, write, `sync_file`, `rename`, `sync_dir`, `remove`, `read`, `map`). The production type uses `std::fs`; the test type is the fault-injecting one below. On Windows the directory flush is a no-op, as in Java.
- Files are removed only when no view holds their segment (the `Arc` drop above) and the manifest no longer names them, so a search never loses a file under it. This replaces Java's rule that a segment file lives until `close` ([DESIGN.md](DESIGN.md#atomic-swap-of-the-segment-list)).
- Open is the existing `SealedIndex::open` with tail support: newest valid generation, fall back to an older one on a checksum failure, delete files the manifest does not name, reconcile with a record source as in [ID-EPOCH-AND-REPLAY.md](ID-EPOCH-AND-REPLAY.md).
- The directory lock is the existing `DirectoryLock`, taken inside `open` and held until close. It already excludes Java and Rust holders both ways (`tests/lock_interop.rs`).

**As built in phase 4 ([#434](https://github.com/humemai/tiervec/issues/434)).** The plan above held, with these differences. `Fs` has a `Step` hook that names each step of a publish, so a test fails the call at any step. The power-cut test records the events (data writes, renames, removes, `sync_dir`) and, for each cut point, builds the names that were durable at the last `sync_dir` plus every subset of the name events after it (unsynced data is kept as none, half or all); the slow tier takes all subsets, the PR tier a limited number of them. The lock of a directory is held by the `TieredIndex`, and a second `open` of the same directory in one process is refused, where Java lets one process hold it twice (its fcntl lock is per process). There is no `PendingSegments` yet: a checkpoint of a tier with a mapped segment is phase 5. The cross test compares scores as exact bits for the scalar twins and, for the lane modes, with a relative tolerance of 1e-6 and ids as a set: the score that Java returns in its last bits depends on whether the JIT has compiled the kernel (cold code sums in a different order), so exact bits are only checkable where the order cannot change.

## Test plan

| Layer | Tool | What it checks |
|---|---|---|
| Model | A plain `Vec`-based reference index in the tests (proptest, a dev dependency) | Random operation lists (add, delete, apply, seal, merge, checkpoint, reopen) give the same answers as the model, at every version |
| Interleavings of the publish core | `loom`, behind `cfg(loom)` | One writer swapping views, one or two readers, one reclaimer: no search sees a torn view, no use after free, a segment is dropped once. Small by design (few threads, few steps). **As built:** loom cannot see the atomics inside `arc-swap`, so under `--cfg loom` (and `--cfg shuttle`) the cell of `src/sync.rs` is a mutex around an `Arc`. The tests check what the crate builds on a cell: a batch is seen whole or not at all, a held view does not change, a mark is seen from its version on, and the `Arc` counts at the end. They do not check `arc-swap`, which has tests of its own. Use after free and a torn view cannot happen in safe Rust, so the logic is what is left to check |
| Whole-system schedules | `shuttle` | Seal, merge, checkpoint and writers and searchers as tasks, thousands of random schedules, failing seeds replayed. **As built in phase 2:** writers, readers and a reconfigurer on a tier opened with a sealed segment. **Phase 3:** a sealer joins (two `seal_now` calls beside the writers), and the end state is sealed again and compared (merge and checkpoint join in phases 4 and 5) |
| Undefined behavior | `cargo miri test` on the safe-core tests. The SIMD kernels are not run under Miri (it cannot run the intrinsics, and a run of the portable forms took longer than 2 minutes without ending); the normal tests compare them bit for bit with their portable forms | Unsafe code and the atomics. Tests that map real files are skipped under Miri. **As built:** the job runs the tests of `tail`, `config` and `tiered`, with one threaded test that checks the atomics for data races; the write path has no `unsafe`, so what Miri covers is the `arc-swap` calls and the data races |
| Crash safety | A fault-injecting `Fs` in the style of RocksDB's (tracks synced versus unsynced data, drops unsynced bytes and files at a chosen point, injects an error at the n-th operation, truncates or tears the last write) plus `fail` failpoints at the named steps of the publish (`MANIFEST_RENAMED`, `DIR_SYNCED_AFTER_RENAME`, as `FaultHook` names them in Java) | For every crash point: open returns generation N or N+1, never a mix, and every vector the host got an acknowledgement for after the last durable checkpoint is accounted for as the contract says. A process-kill test (the real page cache) runs in CI beside it, because an in-process simulation cannot evict cached pages |
| Corruption | `cargo-fuzz` on segment, manifest and tail readers | No panic, an error instead |
| Conformance | `conformance/`: golden segment directories and operation lists with expected answers, checked in by Java and read by both builds | Both builds give the same ids and score bits on the same directory |
| Cross, Rust writes and Java reads | Rust writes a directory (segments, tail, manifest, tombstones); Java opens it and searches. **Phase 3:** the segment files only (`tests/seal_interop.rs`, `RustSealInterop.java`): 36 files from tiers of 700 rows, Java loads each with all CRCs and searches, Rust compares with its own search of the same file. The directory follows with the checkpoint (phase 4) | Same hits as the Rust build, `CorruptStateException` never |
| Cross, Java writes and Rust reads | The existing `RustInterop` test, extended with tails | Same hits |
| Cross, mixed life | A directory is written by one build, extended and checkpointed by the other, repeatedly | Generations alternate cleanly; the lock refuses a second holder of either build |

CI runs loom and shuttle on the publish core on every pull request when the core changes (jobs `loom` and `shuttle` of `.github/workflows/rust.yml`), Miri on the safe-core tests (job `miri`), and the fuzz targets for a fixed time on a schedule (under the 10-minute limit for the pull-request tier).

## Bindings and layout

Other languages bind to the Rust core. Each of these projects was read for its structure; none is a model to copy whole.

| Project | Structure (read) | Credibility |
|---|---|---|
| Lance | `pylance` is a `cdylib` with PyO3 and `abi3-py310`, built by maturin; `lance-c` is a separate repo with hand-written headers under `include/lance/`, a C++20 wrapper, the Arrow C Data Interface, an ABI check with `abigail-tools`, and cbindgen switched off in its `build.rs`; Java is a JNI crate in the main repo | Main project high. `lance-c` has 8 stars, is from 2026-03, version 0.2.1: its "stable ABI" is a claim without a record |
| DuckDB | One C header with `DUCKDB_API_VERSION_*` macros and an opt-in unstable surface (`DUCKDB_API_ALLOW_UNSTABLE`); `duckdb-rs` is a workspace of `libduckdb-sys` and a safe crate, all pinned to one version | Engine top tier (43.9k stars, DuckDB Labs). `duckdb-rs` 998 stars, 7.1M downloads. The clearest ABI policy of the group |
| usearch | Hand-written C headers over a C++ core; Python, Node (`node-gyp-build`), Go (cgo), Java, Swift, C#, Rust each in a folder with its own release workflow | Medium-high. No ABI policy found; the C header was rewritten in 2026-10 |
| tantivy-py | A thin `cdylib` with PyO3 `abi3-py311`, built by maturin, in its own repo | Medium. 437 stars, 12 open issues, mostly dependabot commits |
| cbindgen | Generates C and C++ headers from Rust `extern "C"` items | High. 124M downloads, 488 dependents, Mozilla authors; version 0.29, last push 2026-08 |
| PyO3 and maturin | Rust to Python, wheels for many Pythons with `abi3` | Very high. 329M downloads, 16.5k stars, three main authors; still 0.x, and every minor release changed the API |
| napi-rs | Rust to Node through Node-API, prebuilt binaries | High. 70.8M downloads, 8.2k stars, one main author |

Decision: a `tiervec-c` crate exposes a small C ABI (opaque handles, `extern "C"`, error codes, no panics across the boundary), with its header generated by cbindgen and the generated header checked in and diffed in CI, so a change of the ABI shows in review. The header carries version macros and an opt-in unstable section as DuckDB's does. C, C++ and Go use that header. `tiervec-py` (PyO3 and maturin, `abi3`) and a Node package (napi-rs) are thin layers over the Rust core, not over the C ABI. Nothing is published until the owner says so.

Target layout of the repository, reached in steps:

| Path | Content |
|---|---|
| `spec/` | the format, contract and design pages (today `docs/SEGMENT-FORMAT.md`, `PROVIDER-CONTRACT.md`, `DESIGN.md`, `ID-EPOCH-AND-REPLAY.md`) |
| `conformance/` | golden segment directories and expected answers that every build must pass, as in `parquet-testing` and the Arrow integration tests (exists since phase 1, [CONFORMANCE.md](CONFORMANCE.md)) |
| `java/` | the Maven project, moved from the root |
| `rust/` | a Cargo workspace: `tiervec` (core), `tiervec-c` (C ABI), later `tiervec-py` |
| `bindings/` | later: Node and other packages |

The move of the Java build to `java/` is its own pull request (a hard cut: paths in docs, CI, `release-central.yml` and the README change with it), and it waits until no queued or running Tower job builds from root paths. The move of the specification pages to `spec/` is a second one.

## Phases and the first coding step

The phases are in [RUST-PARITY.md](RUST-PARITY.md#phases). The first coding step is **phase 1, the conformance set**: Java writes golden directories and expected answers from a fixed operation list; Rust reads them in a test that fails today where Rust lacks a capability (tail, deletes after reopen); such a case is listed as expected to fail, and the test fails when a listed case passes ([CONFORMANCE.md](CONFORMANCE.md)). It needs no design choice, it turns the specification into something both builds can fail, and every later phase uses it. Phase 2 starts with the model test and the `View` type under loom, before any seal code.

## Questions for the owner

1. **Java as a binding over the Rust core.** Not decided; Java stays pure Java for ArcadeDB and the native image. Revisit after parity. What to measure: search latency and throughput through JNI or the Foreign Function and Memory API against pure Java on the same segments (small calls cost), the native-image build and its size, memory outside the heap that the host cannot account for, and the cost of keeping two build chains. The cross-implementation and conformance tests make either answer cheap to check later.
2. **Names and publishing.** Crate and package names (`tiervec`, `tiervec-c`, `tiervec-py`), and when anything is published to crates.io, PyPI or npm. Not needed before phase 7.

Everything else here (the reference count over epochs, graph identity, the `Fs` trait, test tools) is an implementation choice and is decided in this design.
