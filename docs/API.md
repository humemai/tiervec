# Public API and stability policy

This page says what a host may depend on and what may change. The crate is `tiervec` (`rust/Cargo.toml`), the Python and Node packages wrap it (`rust/py`, `rust/node`), and `rust/c` (the crate `tiervec-c`) exports a C interface over it. The page describes the Rust crate. The first releases (`0.1.x`) were a Java library, removed on 2026-12-17 (last state: branch `java-final`); their classes are not described here.

Everything the crate exports is re-exported from the crate root (`rust/src/lib.rs`); the modules themselves are private. The `sqlite` feature adds the SQLite adapter.

## Supported items

The supported surface is these items, their public members, and the behavior that [PROVIDER-CONTRACT.md](PROVIDER-CONTRACT.md) marks `exists today`.

| Item | What it is |
|---|---|
| `Metric` | `Cosine`, `Dot`, `L2` |
| `Hit` | One result: an id and a score, higher is better |
| `IdFilter` | An allowed-id filter, implemented by every `Fn(i64) -> bool`. It can also say how many ids it allows (`allowed_count`), so that a search can scan a small set exactly |
| `SearchParams`, `Scratch` | The parameters of one search (`k`, `ef`, filter, context, freshness, `scan_below`) and the reusable state of a search thread |
| `SearchContext`, `POLL_INTERVAL` | What a host gives a search so that it can stop it: a deadline, a cancel flag, or both |
| `SearchResult`, `Freshness` | The hits of a search with what it did, and whether a search reads the tails (`Fresh`) or the segments only (`SealedOnly`) |
| `Error` | The one error type: `Io`, `Corrupt`, `Unsupported`, `NoManifest`, `Argument`, `Locked`, `Closed`, `Mismatch`, `BuildRefused`, `SearchCancelled` |
| `ContractVersion`, `CONTRACT_VERSION`, `Capability`, `capabilities` | What a host checks before it uses the library: the version of the contract and what exists |
| `MetricSink` | What a host offers so that `TieredIndex::bind_metrics` can push statistics to it |
| `HostEnv`, `standalone`, `BuildKind`, `Permit`, `Task` | What a host gives a tier that runs on its threads: the executor, the build permits, the memory budget |
| `RecordSource` | What a host offers so that `TieredIndex::open_records` can reconcile persisted state with the host's records |
| `VectorSource` | Where a search can read the fp32 vectors of its candidates, when the index holds codes only |
| `TieredIndex` | The index a host database uses: exact tail, sealed segments, merges, batches, checkpoint and reopen. The constructors (`create`, `create_in`, `open`, `open_in`, `open_records`, and their `_with` forms), `add`, `delete`, `apply`, `search`, `search_result`, `view`, `seal_now`, `merge_now`, `await_idle`, `await_capacity`, `rebuild_from`, `rebuild_from_snapshot`, `checkpoint`, `config`, `reconfigure`, `health`, `metrics`, `stats`, `close` |
| `Config`, `GraphParams`, `Quant`, `MergeMode`, `VectorStorage`, `Fingerprint`, `DEFAULT_COMPACT_EF_SEARCH` | The configuration of a tier and its enums |
| `Batch`, `IdVector`, `Snapshot`, `View`, `Stats`, `Health`, `Work`, `SegmentLayout` | The records and enums of the tier |
| `MergeWorker` | The handle of the background merge thread (`TieredIndex::spawn_merge_worker`) |
| `DirectoryLock`, `LOCK_FILE` | The lock of an index directory, which `open` and `checkpoint` take |
| `SealedIndex` | A read-only view of an index directory |
| `FlatIndex`, `Sq8Kernel`, `IvfIndex`, `IvfParams` | Standalone indexes: exact and quantized scan, and inverted file |
| `Segment`, `SegmentInfo`, `Section` | A segment file, the facts its header holds, and its sections (the format is in [SEGMENT-FORMAT.md](SEGMENT-FORMAT.md)) |
| `SumOrder` | The order in which the float kernels add, which decides the bits of a score |
| `process_limit`, `set_process_limit`, `heap_total` | The memory limit of the process and the sum of what its tiers hold |
| `Fs`, `StdFs`, `Step`, `SealHook` | Seams for tests that stop a publish after a step |
| `SqliteIndex` and its plan types (feature `sqlite`) | The SQLite adapter ([#576](https://github.com/humemai/tiervec/issues/576)) |

The three standalone indexes (`FlatIndex`, `IvfIndex`, `SealedIndex`) are the least settled part of the surface. A change to one of them is listed in the changelog like any other. The maintenance and diagnostic methods of the tier that only tests need (`set_seal_hooks`, `activity`, `worker_alive`, `segment_count`, `pending_tail`, `seal_rate_per_sec`, `set_seal_rate_per_sec`) can change in any release.

## The C interface

`rust/c` exports the flat index, the IVF index and the tiered index as opaque handles (`TvFlat`, `TvIvf`, `TvTier`) with status codes, as described in [rust/README.md](../rust/README.md). The header `rust/c/include/tiervec.h` is generated and checked in, and `TV_API_VERSION_MAJOR` and `TV_API_VERSION_MINOR` are in it. The interface is unstable until it is published; ArcadeDB is to call it ([#649](https://github.com/humemai/tiervec/issues/649)).

## Stability policy for 0.x

The version is `0.MINOR.PATCH` until the API is stable (see the plan in [issue 61](https://github.com/humemai/tiervec/issues/61)).

- A breaking change to the supported surface needs a new minor version, and a line in `CHANGELOG.md` that says what to change.
- A patch release never makes a breaking change to the supported surface.
- Breaking means: a supported item or member is removed, renamed or moved; a signature or a return type changes; a public field is added to a struct that callers build field by field; an enum variant is removed; or behavior changes against a guarantee that [PROVIDER-CONTRACT.md](PROVIDER-CONTRACT.md) marks `exists today`. Callers build `Config` and `GraphParams` from `defaults()`, so a new field with a default is not breaking.
- Not breaking: a new item, a new method, or a new variant of an enum that callers do not match exhaustively. A new variant is listed in the changelog.
- A guarantee marked `partly` or `planned` in the contract can change in any minor release.
- The members that are not in the table above can change in any release.
- The file format has its own version. Read [SEGMENT-FORMAT.md](SEGMENT-FORMAT.md#versioning-and-compatibility) for what a reader accepts. A change to the format that an older reader refuses is listed in the changelog.
- At 1.0 the rule tightens: a breaking change then needs a new major version.

The doc comments of the items are the reference for the details (`cargo doc --open` in `rust/`).
