# Segment files and the manifest

> The Java implementation was removed on 2026-12-17 (last state: branch `java-final`). Paths, class names and commands on this page that name Java refer to that state. The Rust crate in `rust/` is the implementation.

This page describes what the code writes and reads today (the first cut of [#9](https://github.com/humemai/tiervec/issues/9)). A tier is written to a directory with `TieredIndex.checkpoint(dir)` and read back with `TieredIndex.open(dir, config)`: its sealed segments, the rows that deletes and replaces have hidden, and the rows of its tail ([#158](https://github.com/humemai/tiervec/issues/158)). One sealed graph can also be written alone with `SealedGraph.serialize(file)` and read with `SealedGraph.load(file)`.

A second reader, in Rust, is a pilot ([rust/README.md](../rust/README.md), [#71](https://github.com/humemai/tiervec/issues/71)). It reads segment files and generation files (manifest, tombstones, tail), opens a directory with a tail, has the write path of a tier, seals a tail into a segment ([GRAPH-BUILD.md](GRAPH-BUILD.md)), and checkpoints: it writes the segment files and the generation file in the order of the publish steps below, and recovers from a crash in the same way (`rust/src/tiered/persist.rs`, tested against a model of a power cut). The bytes of a segment are those of `SegmentWriter` for the same graph, and each of the two reads the other's directories in CI. It differs from Java in one point: a second `open` of the same directory in one process is refused, where Java lets the lock of the process cover both (the lock is the same fcntl lock, so another process is refused by either). It has no `PendingSegments` and no mapped storage yet. CI checks that it returns the same ids and scores as this library, so a change to the format changes both.

The records of the host stay the source of truth. Everything in the directory is derived data that can be deleted and rebuilt with `TieredIndex.rebuildFrom`. When `open` cannot trust the directory, it throws, and the host rebuilds from its records.

The claim the format makes: a process kill at any point of a publish leaves generation N or generation N+1 of the directory, plus files that the next open removes. The first publish into a directory is the exception: killed before its rename, it leaves no generation, and the next `checkpoint` removes its files. No claim is made about power loss (see "What a crash leaves behind").

## Files in an index directory

| File | What it holds |
|---|---|
| `seg-<id>.tvs` | One immutable segment: the arrays of one `SealedGraph`. The id is zero-padded to at least six digits. |
| `manifest-<generation>.tvm` | One generation, in one file: the live segments, a configuration fingerprint, the tombstone section, and the tail section when the tail is not empty. The generation is zero-padded to 20 digits. Files `tomb-<generation>.tvd` and `tail-<generation>.tvt` of the older layout are not read; the cleanup deletes them. |
| `*.tmp` | A file being written. Never named by a manifest. Removed at open. |
| `LOCK` | An empty file whose operating system lock says which process owns the directory (see "One process per directory"). Never deleted. |

Nothing that a manifest names is ever modified. A new state is a new manifest and, when needed, new segment files.

## One process per directory

`checkpoint` and every `open` take an exclusive lock on `LOCK` before they read or write anything else in the directory, and the tier keeps it until `close`, or until a `checkpoint` into another directory has succeeded. A second process gets `DirectoryLockedException`, which names the directory, and nothing there changes. This includes the `open` overloads with a rebuild source: they do not rebuild, because two owners of one directory would delete each other's files. The tiers of one process share the lock, and it is released when the last of them lets go.

The tiers of one process may checkpoint into one directory, and each checkpoint stands alone: the last one wins, and `open` serves what it wrote ([#247](https://github.com/humemai/tiervec/issues/247)). A checkpoint reuses a segment file of the tier's last generation in the directory (from its last `checkpoint` or `open` there) only while the newest manifest file there is byte for byte the one that call read or wrote. Otherwise another tier has published there since: its cleanup may have deleted those files, and a file of the same name may hold its rows, which the checks of `open` (header, length, row count, version range) cannot tell apart from the tier's own. The checkpoint then writes every segment again, under ids above every segment file in the directory. The lock is what makes the comparison enough: no other process writes the directory while the tier holds it, so only another tier of the process can have changed it, and every publish of another tier leaves a newer manifest. A process runs the checkpoints and opens of one directory one at a time, a checkpoint from its first look at the directory to the end of its cleanup and an open from its first read to its return, so that the comparison and the publish are one step and one tier's cleanup never deletes the files of a publish that has not named them yet. `SharedDirectoryTest` covers this.

The lock is the operating system's, so it ends with the process, however the process ends, and there is no stale lock to remove. On Windows it can end a moment after the process has: an `open` right after a process was killed can throw `DirectoryLockedException`, and a host that restarts at once tries again (seen in `TierKillLongTest` on the Windows runner; the documentation of `LockFileEx` gives no bound for the release). Do not delete the file while a process uses the directory. No lock is taken on a file system other than the default one, or in a directory that the process cannot write to. Whether the lock holds between machines on a network file system depends on that file system, and nothing here tests it. A version before this one neither takes nor checks the lock.

### The lock call

The lock is the one that Java's `FileChannel.tryLock()` takes: exclusive, on the whole file, failing at once instead of waiting (`tryLock(0, Long.MAX_VALUE, false)`). Another implementation that shares a directory with this library has to take the same lock with the same call. Other lock calls of the same system need not see it: on Linux, `flock`, which Rust's `std::fs::File::try_lock` uses, does not exclude this lock, and a Rust process got the lock while a Java process held it ([test of 2026-11-30](https://github.com/humemai/tiervec/blob/main/research/71-rust-pilot/ECOSYSTEM.md#the-directory-lock)).

| Platform | Call in OpenJDK | Arguments |
|---|---|---|
| Linux, macOS | `fcntl(fd, F_SETLK, &fl)`, a POSIX record lock ([`UnixFileDispatcherImpl.c`](https://github.com/openjdk/jdk/blob/4824e351680944d84773304377c713c1ff8a0971/src/java.base/unix/native/libnio/ch/UnixFileDispatcherImpl.c#L240-L266)) | `l_type = F_WRLCK`, `l_whence = SEEK_SET`, `l_start = 0`, `l_len = 0` (to the end of the file, however long it grows) |
| Windows | `LockFileEx` ([`FileDispatcherImpl.c`](https://github.com/openjdk/jdk/blob/4824e351680944d84773304377c713c1ff8a0971/src/java.base/windows/native/libnio/ch/FileDispatcherImpl.c#L471-L492)) | flags `LOCKFILE_EXCLUSIVE_LOCK` and `LOCKFILE_FAIL_IMMEDIATELY`, offset 0, length `Long.MAX_VALUE` bytes (`0xFFFFFFFF` low, `0x7FFFFFFF` high) |

The library opens `LOCK` for writing and creates it when it is missing. A POSIX record lock belongs to the process, not to the descriptor: another lock call of the same process on the same file succeeds, and closing any descriptor of the file in that process releases the lock. So on Linux and macOS the lock does not keep a second implementation in the same process out; that needs a guard inside the process. `TierLockTest` checks on Linux, macOS, and Windows that a second Java process is refused while one holds the directory, in both directions. The Rust crate takes the same lock with `DirectoryLock::try_acquire` (`rust/src/lock.rs`), and the job `directory lock` of `.github/workflows/rust.yml` checks on Linux, macOS, and Windows that a Java holder refuses it and that a Rust holder refuses Java.

## Segment file

All numbers are little-endian. The file is, in order:

```
[0, 4096)                 header block
[4096, ...)               sections, each starting at a multiple of the alignment, in table order
[F, F + footer length)    footer: metadata and the section table
[end - 32, end)           locator
```

The header block holds nothing that depends on the section bytes, and the CRCs live in the footer, so a writer streams the file from front to back and never goes back.

### Header block

| Offset | Size | Field |
|---|---|---|
| 0 | 8 | magic `TVSEG001` |
| 8 | 2 | major version |
| 10 | 2 | minor version |
| 12 | 4 | header length (52 in this version; the last 4 bytes of the header are its CRC) |
| 16 | 4 | byte-order probe `0x01020304` |
| 20 | 4 | flags (none defined) |
| 24 | 4 | `dim` |
| 28 | 4 | `stride_floats` (equal to `dim` in this version; rows are not padded) |
| 32 | 8 | `n`, the number of rows |
| 40 | 1 | metric code: 0 cosine, 1 dot, 2 L2 |
| 41 | 1 | id width in bytes (8) |
| 42 | 1 | layer 0 layout (0 is CSR, offsets plus edges) |
| 43 | 1 | reserved |
| 44 | 4 | section alignment (4096) |
| 48 | 4 | CRC32C of bytes 0 to 47 |
| 52 | 4044 | zero fill, not covered by the CRC |

Enums are stored as explicit codes, never as ordinals.

### Sections

Every section is a plain array of one fixed-width type. Each starts at a multiple of the alignment; the bytes between the end of one section and the start of the next are zero and are not covered by any CRC.

| Id | Name | Element | Count | Notes |
|---|---|---|---|---|
| 1 | `IDS` | i64 | `n` | Id of each row, in row order. Required. |
| 2 | `VERS` | i64 | `n` | Version of each row, written by the tier. Optional for a standalone graph. |
| 3 | `BYID` | i32 | `n` | Rows in increasing id order. A load uses it as is and does not sort. Required. |
| 4 | `VEC` | f32 | `n * dim` | The fp32 vectors (unit length when the metric is cosine). Required unless the segment has `VEC16`, which replaces it, or has external vectors (footer flag bit 2), which leaves it out. |
| 5 | `LEVEL` | u8 | `n` | Top layer of each row. Required. |
| 6 | `L0_OFF` | i32 | `n + 1` | CSR offsets of layer 0. Required. |
| 7 | `L0_EDGES` | i32 | `L0_OFF[n]` | Layer 0 neighbor rows. Required. |
| 8 | `UP_IDX` | i32 | `n` | Index into `UP_OFF` for rows above layer 0, -1 otherwise. Required. |
| 9 | `UP_OFF` | i32 | free | Offsets of the upper layers. Required. |
| 10 | `UP_EDGES` | i32 | free | Neighbor rows of the upper layers. Required. |
| 11 | `SQ8_CODES` | i8 | `n * dim` | Present when the graph has SQ8 codes. |
| 12 | `SQ8_PARAMS` | f32 | `3 * n` | `qbase`, then `qdelta`, then `qnorm`. Present with section 11, never alone. |
| 13 | `VEC16` | u16 | `n * dim` | The vectors as IEEE 754 binary16 bit patterns (the fp16 copy), instead of `VEC`. Required, and present only when `VEC` is absent. |

Section ids are never reused. The `REQUIRED` flag (bit 0 of the section flags) is set on the sections a reader cannot do without, and matters only for ids a reader does not know.

### Footer

The footer starts with 64 bytes of metadata, then one 40-byte entry per section.

| Offset | Size | Field |
|---|---|---|
| 0 | 4 | entry row of the graph |
| 4 | 4 | top level |
| 8 | 4 | `M` |
| 12 | 4 | `efConstruction` |
| 16 | 4 | `efSearch` (a default for searches, not part of the data) |
| 20 | 4 | `alpha` (f32) |
| 24 | 8 | `seed` |
| 32 | 8 | smallest row version (0 when there is no `VERS`) |
| 40 | 8 | largest row version |
| 48 | 4 | flags: bit 0 is the SQ8 parameter flag, bit 1 is the fp16 copy flag (set exactly when the file has `VEC16`), bit 2 is the external vectors flag (see "External vectors"), bit 3 is the codes-only flag (see "Codes only") |
| 52 | 4 | number of sections |
| 56 | 4 | offset of the first section entry (64 in this version) |
| 60 | 4 | reserved |

A section entry is: id u16, flags u16, element width u32, element count u64, offset u64, length u64, CRC32C u32, reserved u32. The CRC covers exactly the section bytes.

### Locator

The last 32 bytes: magic `TVSEGEND` (8), footer offset u64, footer length u32, footer CRC32C u32, total file length u64. The locator is the last thing written. A file that was cut short, or that has bytes appended, does not end in a locator that agrees with its own length, and fails after reading 32 bytes.

### Sizes

The file holds the arrays of the in-memory graph, with `VERS` and `BYID` in place of the two sorted-id arrays the graph keeps, and no deletion bitmap. So, with `VERS` present and the vectors on the heap, the sum of the section lengths equals `SealedGraph.bytesHeld()` minus `8 * ceil(n / 64)` (the bitmap). The file length is `4096`, plus the sections each rounded up to the alignment, plus `64 + 40 * sections`, plus 32. `SegmentFormatTest` checks both for two dimensions, with and without SQ8. With `VEC16` the vectors count `2 * n * dim` bytes, in the file and on the heap.

### The fp16 copy

A segment keeps its full-precision vectors in one of two forms, chosen when the segment is built ([#568](https://github.com/humemai/tiervec/issues/568), after the screen S34 of [#563](https://github.com/humemai/tiervec/issues/563)): `VEC`, the fp32 copy, or `VEC16`, the fp16 copy. Exactly one of the two is in a file. The option is `graph.fp16`, `false` by default, so an index that does not set it changes in nothing. It is meant for a graph with `graph.sq8`: the walk runs on the SQ8 codes, the rerank reads the fp16 copy, and the copy takes half the bytes of the fp32 one. A segment without codes can have it too; its walk and its exact scans then read the fp16 values.

- An element of `VEC16` is the little-endian bit pattern of the fp16 value nearest to the fp32 value, ties to even (`Float.floatToFloat16` in Java). A value beyond 65,504 in magnitude becomes infinite and nothing checks for it; embeddings are far inside that range.
- A reader widens each element to fp32 exactly (`Float.float16ToFloat`), so the rerank, an exact scan, a merge, and the SQ8 codes that a later layout change makes all read the fp16 values. Rounding a widened value again gives the same bits, so a merge of fp16 segments into an fp16 segment changes no vector: a merge inserts the stored rows as they are (`GraphIndex.addStored`, `add_many` with `stored`), and does not normalize a cosine row a second time, which could move its last half-float bit. A row from the tail is normalized as before.
- The SQ8 codes and their parameters are made from the fp32 vectors that the build was given, before they are rounded. A file records them as they are, and a reader does not make them again.
- The footer flag bit 1 and the section agree. A file with both `VEC` and `VEC16`, with neither, or with the flag set and no `VEC16` (or the section and no flag) is `CorruptException`.
- A file with `VEC16` has minor version 1. A file with `VEC` is written with minor 0 as before, byte for byte. A reader that does not know section 13 refuses the file, because the section is marked required (`UnsupportedException`).
- Mapped vectors are for `VEC` only. A `VEC16` section is read into heap arrays whatever `vectorStorage` says: arrays of fp16 values in both builds (2 * dim bytes a row on the heap, a row widened when a distance reads it).
- Old segments: a file without `VEC16` is read as it always was, and an index opened with `graph.fp16=true` keeps such a segment as it is. A merge or a rebuild writes the form that the configuration of that moment asks for, as it does for `graph.sq8`.

### External vectors

A third state of the vectors ([#577](https://github.com/humemai/tiervec/issues/577), part of [#499](https://github.com/humemai/tiervec/issues/499), store-once): the segment holds no full-precision vector, neither `VEC` nor `VEC16`, because the host database keeps them in its own column and that column is the only fp32 copy. Only a host that stores segments in its own storage writes such a segment (the Rust SQLite adapter, `rust/src/sqlite.rs`); a segment file in a directory never has this state.

- Footer flag bit 2 is set, and the file has neither `VEC` nor `VEC16`. The file has minor version 2. Flag bit 2 with `VEC` or `VEC16`, or with no SQ8 codes (flag bit 0 and the `SQ8_CODES` section), is `CorruptException`: the walk of such a segment runs on its codes, and without them it could not walk.
- A search needs a `VectorSource` (Rust: `SearchParams::vectors`): the walk and every scan of candidates run on the SQ8 codes, and the candidates are rescored with the vector that `VectorSource::row(id, out)` copies from the host, one point read each. The source gives the vector as the host holds it, and a cosine index normalizes it after the read. A candidate that the host has no vector for is left out of the answer. The segment image carries the row ids (`IDS`), so a row of the segment is the host row of the same id.
- A reader that cannot supply the vectors refuses the file with `UnsupportedException` (Rust `Segment::load` of a file, and the in-memory tier). Java refuses it until it has a source: a file without `VEC` and `VEC16` is `CorruptException` there.
- What the host promises: the vector of an id changes only through a host write that also hides the segment's copy of the id (the adapter's triggers write the hide mark in the same transaction), so a rescore never mixes the codes of an old vector with the value of a new one.
- Merge and rebuild of such a segment read the rows from the same source. The SQLite adapter has no merge yet, so no code reads a segment's rows for a merge today.

### Codes only

A fourth state of the vectors ([#562](https://github.com/humemai/tiervec/issues/562), `graph.sq8Only`): the segment holds no full-precision vector, neither `VEC` nor `VEC16`, and nobody else does. The SQ8 codes are the only copy of a row, and every score of the segment is a code score. See [DESIGN.md](DESIGN.md#graph-index) for what a user gives up and the check to run first.

- Footer flag bit 3 is set (with the SQ8 flag, bit 0, and not the fp16 flag, bit 1) and the file has `SQ8_CODES` and `SQ8_PARAMS`, and neither `VEC` nor `VEC16`. The file has **major version 2**, minor 0, and no other file does: major 2 without the flag is `UnsupportedException`, and the flag in a file of major 1 is `CorruptException`. Flag bit 3 without the SQ8 flag or the codes, with the fp16 flag, with external vectors (bit 2), or with `VEC` or `VEC16`, is `CorruptException`.
- Why a new major and not a minor: a reader that does not know the mode reads a file of minor 3 with an unknown flag and no `VEC` as damage, and the directory logic then falls back to an older generation, which cleanup of that older checkpoint can promote over the newer one, or a rebuild from the host can replace. A reader refuses a larger major as unsupported and stops (`Manifest.readLatest`, `read_latest`; a checkpoint refuses to overwrite files of a newer format), so a release before this mode stops on a directory that holds a codes-only segment and changes nothing in it. Downgrading is not promised, but a downgrade must not lose a checkpoint.
- A row is decoded as `base + delta * code` in fp32 arithmetic (one multiply, one add, the code as a signed byte), with the `base` and `delta` of its `SQ8_PARAMS` entry. Both builds decode to the same bits, so the same segment answers with the same score bits in both. A merge reads the rows decoded and quantizes them again (the minimum and the step of a decoded row are those of the original), and a cosine row is stored as it is, not normalized again.
- The distance of a walk, an exact scan of the segment, and the last step of a search are all computed from the decoded row, so they agree: a hit carries the code score and the search does no rerank.
- The manifest records the mode as bit 1 of its SQ8 byte (bit 0 is the SQ8 flag; bit 1 without bit 0 is damage), so a checkpoint that holds only a tail, with no sealed segment to say it, still carries it. The fingerprint text of the configuration carries `;graph.sq8Only=true`. `open` refuses a manifest whose mode differs from the configuration, and a directory in which a segment is codes-only and the configuration is not, or the other way round, with a `MismatchException` that names the stored mode: open with the stored setting, or rebuild. The fp32 vectors cannot be made back from the codes, and a seal under the wrong mode would drop the exact vectors of the tail.

## Integrity rules

- A reader reads the header block, the locator and the footer first, and checks the magic, the header CRC, the version, the byte-order probe, the locator against the real file length, and the footer CRC. This costs the same for a file of any size and happens before any section is read.
- The section table is checked: offsets aligned, ascending, inside the file, element width times count equal to the length, the width and count of every known section as expected, all required sections present.
- `SegmentReader.read(file, true)` also checks the CRC32C of every section and names the section that failed (`CorruptException.section()`). `SealedGraph.load` and `TieredIndex.open` always do. `read(file, false)` skips the section CRCs and is meant for inspection.
- The stored id order is checked while it is used (rows in range, ids strictly increasing), and the layer 0 offsets are checked against the edge count.
- A magic that is not `TVSEG001` is damage. The magic is the same in every version (the version is the major and minor fields after it), so a file that does not start with it is refused with `CorruptException` (section `HEADER`), and the message names the file and the field. `TieredIndex.open` treats such a segment like any other damaged one: see "Open".
- A CRC32C detects accidental damage. It is not protection against tampering.

## Versioning and compatibility

A segment file has a format version `major.minor`.

- The header frame is the same in every version, newer major versions included: the magic in bytes 0 to 7, the major and minor version in bytes 8 to 11, the header length at offset 12, and a CRC32C of all header bytes before it in the last 4 bytes of the header, inside the 4096-byte header block. A reader checks that CRC before it believes the version.
- A header whose CRC does not match is damage, whatever its version field says (`CorruptException`, section `HEADER`). A flipped bit in the version field is this case, and `TieredIndex.open` treats the segment like any other damaged one.
- A reader refuses a file with an intact header and a larger major version (`UnsupportedException`). A major version of 0 with an intact header is refused the same way.
- A header whose byte-order probe reads back swapped (`0x04030201`) is a big-endian header and is refused with `UnsupportedException` before the CRC, which does not read back in that case. No single flipped bit turns the probe into its swapped form.
- A reader opens a file with a larger minor version. It ignores a section whose id it does not know, unless the section is marked required, in which case it refuses.
- A newer minor may append header fields (the header length says where the header ends and where its CRC is) and footer metadata (the offset of the first section entry says where the table starts).
- A different byte order, an id width other than 8, a layer 0 layout other than CSR, and a row stride other than `dim` are refused in this version.

The manifest, the tombstone section, and the tail section carry their own `major.minor` under the same rule. The frame of a manifest is the same in every version: the magic, the major and minor version, the body length at offset 12, and the CRC32C of the body in the 4 bytes after the body. A reader checks the length and that CRC before it believes the version, so a damaged version field is `CorruptException` and only an intact manifest can be refused as newer. The frame of a tail section is that of a segment header. The tombstone section is compared with the length and CRC that the manifest holds before it is read. A manifest, a segment, or a tail section that a reader does not understand is refused, not skipped: falling back to an older generation would silently serve stale data.

| File | Version written | Versions read |
|---|---|---|
| Segment | 1.0, 1.1 with `VEC16`, 1.2 with external vectors, or 2.0 codes only | 1.0, 1.1 and 2.0 (Rust also 1.2, from the host's storage only) |
| Tombstone section | 1 | 1 |
| Tail section | 1 | 1 |
| Generation file (manifest) | 3 | 3 only |

Major 3 of the manifest is the layout with the tombstone section and the tail section inside the generation file, after the body and its CRC32C: the file is `body (frame and fields), CRC32C of the body, tombstone section, tail section`, and its length is exactly the body length plus 4 plus the tombstone length plus the tail length that the body records (`bad manifest length` otherwise). `tombGeneration` must equal the generation. Majors 1 and 2 kept the tombstones and the tail in files of their own ([#331](https://github.com/humemai/tiervec/issues/331): a changed checkpoint flushed five times, about 29 ms on the benchmark host, against a bar of 20 ms for a changed unload); this version has no reader for them. It refuses a directory of major 1 or 2 with `UnsupportedException` (never skipped for an older generation), on `open` and on `checkpoint`, and a release that reads only major 1 or 2 refuses a directory of major 3 the same way. There is no migration: a host that has such a directory rebuilds it from its records. The checksum of the tombstone section covers every byte before the section's own CRC32C ([#173](https://github.com/humemai/tiervec/issues/173)), so a tombstone section of the same generation, segments, and row counts that marks other rows is refused (`TierCorruptionTest`).

## Manifest and tombstone section

`manifest-<generation>.tvm` holds: magic `TVMAN001`, version, the body length, the generation, the epoch and the high-water id of the host (both "none" for a tier that never had an epoch; otherwise the host's epoch and the largest id that a segment or the tail holds), the version counter of the tier, the next free segment id, a fingerprint of the data-affecting configuration (dimension, metric, id width, `M`, `efConstruction`, whether SQ8 is on and whether the index keeps only codes, the layer 0 layout), the generation, length and CRC of the tombstone section (the CRC32C of the section without its last 4 bytes), the tail fields (row count u64, section length u64, CRC32C of the rows u32, reserved u32; all 0 for an empty tail), one entry per live segment (id, row count, file length, the header CRC, smallest and largest row version), and a CRC32C of everything before it. The tombstone section follows the CRC, then the tail section. File names are built from the ids in the manifest, never read from it.

The tombstone section holds: magic `TVTOMB01`, version, the generation, the number of segments, then for each segment its id, its row count and one bit per row (in 64-bit words, row `r` is bit `r & 63` of word `r >>> 6`), and a CRC32C.

A set bit marks a row that a delete or a replace has hidden. The row stays in its segment file, which is never modified, until a merge rewrites the segment. Each generation has its own tombstone section, so a checkpoint that only deleted ids writes a new generation file and no segment. A reader refuses (`CorruptException`, section `TOMBSTONES`) a bit at or above the row count of its segment, and a section that leaves a row of an id visible while it marks a newer row of the same id: a tier hides older copies only.

Version 0.1.0 and 0.1.1 write only zero bits.

## Tail section

The tail section holds the rows that the tier held outside its segments when `checkpoint` ran: the active tail, and a frozen tail that a failed seal left behind. All numbers are little-endian.

| Offset | Size | Field |
|---|---|---|
| 0 | 8 | magic `TVTAIL01` |
| 8 | 2 | major version |
| 10 | 2 | minor version |
| 12 | 4 | header length (40 in this version; a newer minor may append fields) |
| 16 | 8 | generation |
| 24 | 8 | `n`, the number of rows, at least 1 |
| 32 | 4 | `dim` |
| 36 | 4 | CRC32C of the header bytes before it (in the last 4 bytes of the header) |
| 40 | `8 * n` | id of each row (i64) |
| | `8 * n` | version of each row (i64), strictly increasing: the rows are in the order in which they arrived |
| | `4 * n * dim` | the vector of each row (f32), as the tail held it: the tail holds each vector once, so under `COSINE` it is the normalized vector. A file of minor 0 holds the vector as the host passed it, and `open` normalizes it |

The minor version is 1 since the tail holds each vector once. A file of minor 0 is read as before: its vectors are as the host passed them, and `open` normalizes them under `COSINE`.

The file ends with the last vector, so its length is `40 + n * (16 + 4 * dim)`. It has no checksum of its own after the rows: the manifest holds the CRC32C of every byte after the header. (A CRC32C over bytes followed by their own CRC32C is the same constant for any bytes, so a manifest checksum over such a file would not tie the manifest to its content.)

A tail row is the only visible copy of its id. Every copy of that id in a segment is older and marked in the tombstone section: that covers a replace of a sealed id, and an id that was deleted and added again. A deleted id has no tail row. A reader refuses (`CorruptException`, section `TAIL`) a section of another length, header, or row checksum than the manifest says, an id twice, versions that do not increase from at least 1 to at most the version counter, an id of which a segment shows a copy or holds a newer one, and inside an epoch an id above the high-water id.

Every `checkpoint` that publishes a generation (see [A checkpoint with nothing to record](#a-checkpoint-with-nothing-to-record)) writes the whole tail again, `40 + n * (16 + 4 * dim)` bytes and the same flush as the rest of the generation file, and writers wait while it does; searches do not. At dimension 768 that is 6.2 MB for 2,000 rows (the default seal threshold) and 24.7 MB for 8,000 rows (the default back pressure limit, which one batch can exceed). Neither the write nor the read holds the section as one array: the rows go through a buffer of 1 MiB (the tail section is written in place after the tombstone section, with its CRC32C computed on the way, and the manifest that records its length and CRC32C is written at the start of the file last), and `open` reads them through the same buffer. Only the manifest body is read at once, and it is capped at 64 MiB; a tail section is limited by the file system and by the row count (at most 2^31 - 9 rows), not by 2^31 bytes (`TailStreamingTest`). `open` reads the file and puts the rows into the flat tail, on the heap also with `MAPPED` storage, and builds no graph. The time of either is not measured yet.

## Publish

`Manifest.publish` makes a new generation live. The segment files it names are written and flushed first (`SegmentWriter.write` creates a new file and flushes it), by `checkpoint` or earlier, by the build of a [mapped](#mapped-vectors) tier. Before the first generation of a directory, `checkpoint` makes the directory and the parents it lacks, one level at a time, and flushes each name into its parent; it flushes the name of the deepest directory that was already there too, because a killed `checkpoint` may have made it (when that parent may not be read, the name is left to whoever made the directory).

| Step | Action | Hook point (`FaultHook.Step`) |
|---|---|---|
| 1, 2 | Write the segment files, flush each | `SEGMENTS_WRITTEN` |
| 3 | Only for the first generation of a directory: flush the directory, so that the names of the segment files are durable. A later generation skips it: if a power cut loses a segment name, the readers skip that generation and the one before serves | (none) |
| 4 | Write the whole generation file (body, tombstone section, tail section) under a temporary name | `MANIFEST_TMP_WRITTEN` |
| 5 | Flush the temporary file | `MANIFEST_TMP_SYNCED` |
| 6 | Rename it to `manifest-<generation>.tvm` | `MANIFEST_RENAMED` |
| 7 | Flush the directory | `DIR_SYNCED_AFTER_RENAME` |
| 8 | The caller switches its in-memory view, then `Manifest.gc` deletes what the new manifest does not name | (none) |

A changed checkpoint whose segments are already on disk flushes twice: the generation file and the directory (three times when the tier does not know the generation it replaces to be durable: the first generation of a directory, a retry after a failed publish, the first checkpoint after an `open`; the directory is then flushed before the rename as well). A checkpoint with nothing to record flushes nothing. `UnchangedCheckpointTest` counts both. Before [#331](https://github.com/humemai/tiervec/issues/331) a generation was a manifest, a tombstone file and a tail file, flushed one by one with a directory flush between them: five flushes, about 29 ms at every row count on the benchmark host, against the bar of 20 ms for a changed unload.

The rename is the only moment a generation becomes visible, and by then every byte it names was already flushed. Generation N is deleted only in step 8, after step 7, so an unfinished N+1 can exist only while N and all its files still exist. The cleanup at the end of `open` flushes the directory before its first delete: an open that finds an N+1 whose process was killed between steps 6 and 7 makes that rename durable before it removes N. The cleanup of step 8 does not flush it again ([#226](https://github.com/humemai/tiervec/issues/226)). It runs only after step 7 has returned, so the rename and every file and name of N+1 are durable before its first delete, and it deletes only files that N+1 does not name. A crash during it therefore leaves N+1 whole, with some older files left for the next cleanup, in whatever order its deletes reach the disk. When step 7 throws, the publish throws, no cleanup runs, and the next checkpoint publishes again (see the failed flush below). A manifest is never overwritten: publishing a generation that exists is an error.

On Windows the directory flush of steps 3 and 7 does nothing, because Java cannot open a directory there (`FileChannel.open` is refused). File contents are still forced with `FileChannel.force`, so the bytes of every file are flushed before the rename. The directory entry (the new name, the rename) is not flushed by the library, so a power loss right after a rename can lose the rename on Windows. A process kill is covered on Windows as on Linux, because the claim above is about process kills only.

### A checkpoint with nothing to record

`TieredIndex.checkpoint(dir)` publishes no generation, and returns after the steps below, when all of this holds ([#226](https://github.com/humemai/tiervec/issues/226)):

- `dir` is the directory of the tier's last `checkpoint` or `open`, and the tier knows its generation N.
- In memory nothing differs from N: the version counter (every `add`, `delete` of a live id, and `apply` that changes something raises it), the epoch, the segments (the same files in the same order; a segment that a seal, a merge, or a rebuild made is in no manifest yet, whether or not its build wrote a file), the fingerprint, and the high-water id.
- On disk nothing differs either. No file name in the directory has a higher generation than N. A manifest of another major (not read) or another minor is rewritten. Every segment it names passes the checks of `Manifest.readLatest`. The generation file is byte for byte what this checkpoint would write: the tombstone section holds those bytes, and the tail section holds exactly the rows of the tail.

When any of these fails, or a file cannot be read, the call publishes a generation as the table above says. It also publishes when a publish or a flush of this process in `dir`, by this tier or another, has failed with an `IOException` and no publish there has succeeded since.

Otherwise the call takes the lock like every checkpoint, flushes the generation file and the directory unless this tier has already done so (it has after its own publish, and has not for a generation that it read at `open`), and runs the cleanup, which flushes the directory before its first delete, as the one of `open` does.

Why every guarantee of a publish still holds:

- **What is visible.** The call writes no file and renames nothing, so a kill at any point of it leaves generation N, which was whole before the call. The cleanup deletes only files that N does not name, after a directory flush, as at `open`, and after a publish, whose last step flushed the directory.
- **What is durable on return.** After a publish by this tier, every file that N names and every name was flushed in the publish order before `checkpoint` returned, and nothing has written to them since. After an `open`, the writer of N flushed the file contents before the rename, but may have been killed before the flush of step 7; the first unchanged checkpoint flushes the directory, and the generation file again, which also covers files that another program copied there. Segment files are not flushed again, here or by a publish that reuses them.
- **After a failed flush.** A system may drop what a failed flush could not write and report success for the next one, so a failed flush is not repeated and trusted: the next checkpoint writes the generation file anew, as a publish. The process remembers this in memory only. A flush that failed in an earlier process is not known, and there the repeated flush is all that an unchanged checkpoint adds.
- **What the host sees.** The directory holds the state of the tier, which is what the call promises. The one difference from a publish is that the generation number does not rise.

`UnchangedCheckpointTest` covers each kind of change and of difference on disk, a failed publish, and a failed flush. `SimulatedFsCrashTest` kills the first publish between the rename and its flush, opens, checkpoints, and expects every directory that a power cut can then leave to open as that generation.

### Guarantees per platform

These are the platforms that CI runs. "N or N+1" means that the directory opens as the generation before the publish or the new one, never a mixture.

| | Linux x86-64 | Linux arm64 | macOS arm64 | Windows x64 |
|---|---|---|---|---|
| File contents flushed before the rename (`FileChannel.force`) | yes | yes | yes | yes |
| The rename itself flushed (directory flush) | yes | yes | yes | no |
| A process kill during a publish leaves N or N+1 | yes | yes | yes | yes, and the lock of the killed process can be released a moment later |
| A power loss | no claim | no claim | no claim | no claim, and a rename that has returned can be lost |
| Tested by a child process halted at each publish step, and from the directories a power cut can leave (fast: `TierHaltTest`, `TierPowerCutTest`, `ManifestCrashTest`, `TierReopenTest`) | every change | every change | every change | every change |
| Tested by many seeds and random process kills (slow: `TierHaltLongTest`, `TierKillLongTest`) | slow runs | no | no | slow runs |
| Flush order tested on a simulated file system (`SimulatedFsCrashTest`) | every change | every change | every change | no, there is no directory flush to order |

"Every change" is the fast tests of a pull request. "Slow runs" is a push to `main` that changes the library or its tests, the daily run, and a pull request with the label `ci:slow`. None of these tests cuts the power. With the heap reader (`HEAP`, and `AUTO` while the vectors fit in the memory budget) no file is mapped while a merge replaces it; what the mapped reader changes, on Windows above all, is in [Mapped vectors](#mapped-vectors).

### What a crash leaves behind

The table is for a process kill (the page cache survives). A crash after a step leaves:

| Crash after | Visible generation | Left on disk for the next open to remove |
|---|---|---|
| 1, 2 or 3 | N | a complete or partial new segment file |
| 4 or 5 | N | new segment files and a temporary generation file |
| 6 or 7 | N+1 | the files of generation N |
| 8 | N+1 | whatever the cleanup had not yet deleted |

In the first publish into a directory there is no generation N. After a crash before the rename (steps 1 to 5), `open` throws `NoSuchFileException` and deletes nothing. The next `checkpoint` into the directory numbers its files above the leftover ones and removes them after its publish.

`TierTombstoneTest` does the steps of the table with deleted, replaced and re-added ids in both generations. `TierHaltTest`, `TierKillLongTest`, `TierPowerCutTest`, and `SimulatedFsCrashTest` do their crashes with rows in the tail, and `TierTailTest` and `TierTailCorruptionTest` cover what a reopen brings back and what damage to the tail section does. `ManifestCrashTest` and `TierReopenTest` run the publish with a hook that throws after each step and check which generation `readLatest` and `open` find, that the segments serve the same results as the in-memory graphs, and that the next open leaves exactly the files of that generation. `TierHaltTest` does the same with a real process: a child JVM halts itself (`Runtime.halt`, so no shutdown hook and no cleanup) at each step of a publish, and the parent opens the directory and compares its answers with those of the child's in-memory index. `TierHaltLongTest` (slow) does that for every step in each of three checkpoints with eight seeds, and `TierKillLongTest` (slow) kills a child that publishes in a loop at random moments (`SIGKILL` on Linux), opens the directory after each kill, and goes on in the same directory with the next child. The slow tests run on JDK 21 and 25. `TierPowerCutTest` starts from the files at each step and takes away what the publish order does not yet make durable at that step (a name that was not flushed, the bytes of the temporary manifest), and it also breaks the order on purpose (the rename reached the disk and the bytes of the generation file or of the new segment did not). In every case `open` serves exactly generation N or exactly generation N+1 and leaves exactly its files. None of those checks that the flushes are issued in the right order.

`SimulatedFsCrashTest` does, on a simulated file system. It records every write, flush, rename and delete of three publishes (the third after a merge, so it also deletes files), then builds the directories a crash can leave after each of those changes: a file keeps what was flushed and may keep all, part, none, or a torn mix of what was written later, and each new name, rename or delete since the last flush of its directory may or may not be there, in every combination. Each directory must open as exactly generation N or exactly generation N+1 (nothing before the first one is there), answer as the in-memory index of that generation did, hold only that generation's files afterwards, and take the next publish. The test also removes the flushes one at a time and expects a broken directory: every file flush is needed, so is the flush of the directory after the rename (step 7), and the flush of step 3 is needed for the first generation. In later generations a crash that loses a name because step 3 is missing still opens generation N, which is whole until step 7 has returned. A third run kills the process after each change, opens the directory in the next process, and crashes during and after that open. Two more publish into a directory that `checkpoint` makes itself, once straight through and once retried after a kill while the directory was made.

The claim stays a process kill. The simulated file system is a model: it shows that the library asks for its flushes in an order that holds under it, not what a particular file system or drive does when the power goes, and it does not run on Windows, where the directory cannot be flushed.

## Open

`TieredIndex.open(dir, config)`:

1. `Manifest.readLatest`: list the manifests, newest first. For each, check magic, version, CRC, that every named file exists with the recorded length and a valid header (for a segment also footer and locator), and that the file has the length that its body says and the tombstone section matches. The first that passes is current. A candidate that fails is skipped; a segment whose first eight bytes are not the magic fails like one with a bad header CRC. If none passes it throws `CorruptException`; an empty directory throws `NoSuchFileException`; a manifest in a newer format throws `UnsupportedException` at once.
2. Compare the fingerprint with the configuration: the dimension and the metric, and `M` and `efConstruction` when the configuration holds another value than the library's default. A difference throws `MismatchException`. The SQ8 flag is not compared, because each segment file records its own codes ([#325](https://github.com/humemai/tiervec/issues/325)); the codes-only mode is compared, because it cannot be changed after the index is created.
3. Read the tail section and compare its row checksum with the manifest, then read every segment with every section checksummed and compare it with its manifest entry. With `vectorStorage` set to `MAPPED` the `VEC` section is checksummed and then mapped instead of copied ([Mapped vectors](#mapped-vectors)).
4. Delete the files that the manifest does not name (orphans of a crashed publish, older generations).
5. Restore the version counter and the epoch, mark the rows of the tombstone section as hidden, and start the tier with the segments and with the tail rows back in the tail.

A damaged row of the tail is found in step 3, like a damaged section of a segment: `open` throws and does not fall back to an older generation. A generation file that is cut or longer than its body says, or whose tail section has a damaged header, is found in step 1.

Any failure throws. The overload `open(dir, dim, metric, config, rebuildSource)` catches it and builds the tier from the records with `rebuildFrom`; `openFallbackCause()` tells why. The files of the directory are left as they were in that case; a `MAPPED` tier adds the segment files of its rebuild beside them, except when the cause is `UnsupportedException`. A process killed during such a rebuild leaves them until the next successful `open` or `checkpoint`. The next `checkpoint` replaces its contents, with one exception: when `open` failed with `UnsupportedException`, `checkpoint` into that directory throws the same exception and changes nothing, so that an older reader does not destroy files of a newer format. A host that wants to give those files up deletes the directory.

`open(dir, dim, metric, config, recordSource)` adds, after step 5, the epoch comparison (another epoch gives a cold index), the drop of ids above the host's recovered maximum (rebuilt segments and a new generation before it returns), the liveness check, and the replay of the host's live records above the high-water id: see [ID-EPOCH-AND-REPLAY.md](ID-EPOCH-AND-REPLAY.md).

## Mapped vectors

Every section of a segment can be in heap arrays. With `Config.vectorStorage` set to `MAPPED`, or under the default `AUTO` when fp32 vectors do not fit in the memory budget ([DESIGN.md](DESIGN.md#memory-budget-and-layout)), the fp32 vectors (section `VEC`) stay in the segment file, which is mapped read-only ([#27](https://github.com/humemai/tiervec/issues/27)): in the segments that `open` reads, and in those that a tier with a directory builds ([#327](https://github.com/humemai/tiervec/issues/327)). The file format does not change.

```java
TieredIndex.Config config = TieredIndex.Config.defaults().withVectorStorage(TieredIndex.VectorStorage.MAPPED);
TieredIndex index = TieredIndex.open(dir, config);
```

The key of the configuration map is `vectorStorage`. It is not in the fingerprint, and `reconfigure` does not change it.

| | `HEAP` | `MAPPED` |
|---|---|---|
| fp32 vectors of a segment | heap arrays of at most 256 KiB each, `4 * n * dim` bytes in all (never one array that G1 treats as humongous, [#367](https://github.com/humemai/tiervec/issues/367)); the file is one section | the mapped file |
| Ids, versions, graph, SQ8 codes and parameters | heap | heap |
| Checks at `open` | every section CRC32C | the same, `VEC` included |
| Hits and scores | | the same |
| A distance to a vector | reads the array | first copies the row into a `float[]` of the searching thread |

**What it saves and costs.** On shared CI runners the used heap after opening one segment fell from 153.8 to 55.8 MiB for 200,000 vectors of dimension 128 (vector section 97.7 MiB), and from 194.2 to 46.3 MiB for 50,000 of dimension 768 (146.5 MiB). On JDK 21 without preview features the kernels read a `float[]`, so every distance on a mapped row copies it first. In that run a walk of fp32 vectors took 0.92 to 1.40 times as long as on the heap, a walk of SQ8 codes, which reads fp32 vectors only to rescore, 0.99 to 1.03 times, and the exact scan 1.10 to 1.54 times. An earlier run measured 1.13 to 1.37 for the fp32 walk. For that cost the default keeps fp32 on the heap while it fits in the memory budget. The method, the tables, and the commands are in [BENCHMARKS.md](BENCHMARKS.md#the-cost-of-a-row-copy).

**What it covers.** The segments that `open` reads, and the ones that a tier builds once it has a directory (next section). A segment that was built without a directory is on the heap, also after a `checkpoint` has written it; a later `open` maps it. `bytesHeld`, which `HostEnv.memoryBudgetBytes` is compared with, leaves the mapped vectors out. The pages in use are in the page cache of the operating system.

**Checks.** `open` reads the `VEC` section once through the file channel to check its CRC32C, so the open still reads every byte. It maps the section only after every check of the segment has passed: a segment that is refused is not mapped. The first searches can have to fault the pages of the mapping in.

**Sections above 2 GiB.** One mapping holds at most 2^31 - 1 bytes. A larger section is mapped in several pieces, each a power of two of whole rows, so no row crosses a piece. The tests lower the limit of a piece to cover this with small files; no test writes a section above 2 GiB. The limit of the format, `n * dim` at most 2^31 - 9, holds for both readers.

**Unmapping.** The library never unmaps. A search can still be reading a segment that a merge has replaced, or one of a tier that was closed meanwhile, and a read of an unmapped page ends the JVM. The JVM unmaps a piece after the garbage collector has found it unreachable, and nothing bounds when that happens. `close` releases the directory lock and not the mappings, so drop the references to a closed tier.

**Deleting a mapped file.** A `checkpoint` or an `open` can retire a segment whose file is still mapped.

- Linux and macOS delete the file as usual, and free its disk space only when the mapping is gone.
- Windows: on the CI runner (Windows Server 2025, Temurin 21) the retired file was deleted while it was still mapped, and the mapping went on serving its bytes (`MappedVectorsTest`, the line `MAPPED-DELETE`). Windows is also known to refuse such a delete. When it does, `checkpoint` and `open` leave the file and go on, and a later one tries again. No test reaches that path, because the runner allows the delete, and nothing here says which Windows versions or file systems refuse it.

**The files must not change.** Nothing may modify, truncate, or overwrite a file that is mapped; the library itself never modifies a segment file. The CRC32C is checked before the mapping only (at `open`, or right after the build wrote the file), so a later change reaches searches unnoticed, and a page that cannot be loaded (a file that was cut short, a read error of the device) can throw an `InternalError` out of a search or end the JVM. A heap tier does not depend on its segment files after `open`. Use `HEAP` for a directory on a network file system.

### Segment files written at build time

A `MAPPED` tier has a directory once an `open` has returned it, or after its first `checkpoint` (a checkpoint of an empty tier is enough). From then on each seal, merge, `mergeNow`, and rebuild writes every segment as soon as its graph is built: the vectors go from the builder's blocks straight into the file (no second `float[]` of them), the file is flushed, its vector section is read back and checksummed, and it is mapped, all before the next segment of the same build starts. One swap publishes the segments to searches, as before. Without a directory, in one that cannot be written, or on a file system other than the default one, the tier builds on the heap.

- **No manifest names the file** until the next `checkpoint` into that directory, which names it instead of writing it again. A process killed in between leaves a file that the next `open` removes; the generation before it opens as it did. A file that has gone missing is written again from the mapping. A file whose length or header is not the written one makes `checkpoint` throw `CorruptException`.
- **Other tiers of the process** in the same directory keep the file and do not reuse its id: the ids that wait for a checkpoint are held in memory, per directory. Other processes are kept out by `LOCK`.
- **The tier deletes it** when a merge or a rebuild retires its segment, when a build fails (every file that the build wrote), when a `checkpoint` moves the tier to another directory, and at `close`. So a `close` without a `checkpoint` leaves the directory with the files of its generations only.
- **A publish that fails** after the manifest step has begun may have left a manifest that names the file. The tier then neither deletes it nor names it again: the next `checkpoint` writes that segment from its vectors, and its cleanup removes the old file.
- **A write that fails** (a full disk) fails the build. Nothing changes, and a background build is tried again later; the segment is not kept on the heap instead.
- **Rebuild.** `rebuildFrom` reads one segment of records, reserves their versions, builds and writes the segment, and drops the vectors before it reads on; it keeps ids and graphs. An id that comes again in a later segment hides the earlier row, which stays in its file until a merge.
- **Moving a heap segment** into the mapped layout needs no reopen: under `AUTO` the maintenance writes a compact segment file for one segment at a time ([DESIGN.md](DESIGN.md#memory-budget-and-layout), [#325](https://github.com/humemai/tiervec/issues/325)).

`MappedBuildTest` covers each of these with segment limits of a few hundred rows, and `MappedBuildHaltTest` halts a child process after a write, after a mapping, after a swap, before a checkpoint, and inside one. Neither runs on Windows. The memory of a build in this layout is not measured.

**Tests.** The round-trip and corruption tests run with both readers: `MappedSegmentFormatTest`, `MappedSegmentCorruptionTest`, `MappedSegmentForgedFileTest`, `MappedManifestCrashTest`, `MappedTierReopenTest`, and `MappedTierCorruptionTest` run the tests of their parent classes with the mapped reader. They do not run on Windows: they rewrite and delete segment files right after a load, while a file can still be mapped, and that was not checked there. `MappedVectorsTest` runs on every platform: rows over several mappings, one scratch array per thread, a mapped tier that goes on writing and merging, a refused file, and a retired file that is still mapped.

### SQ8 codes with mapped vectors: not measured yet

This is the compact layout that the default `AUTO` takes when fp32 vectors do not fit in the memory budget ([DESIGN.md](DESIGN.md#memory-budget-and-layout)). A segment file records whether it has codes, so one directory can hold segments with and without them.

`graph.sq8=true` with `vectorStorage=MAPPED` keeps the SQ8 codes on the heap and the fp32 vectors in the file. It passed the storage screen ([S14](SCREEN-IDEAS.md#s14-results)) at 10,000 rows and then at 100,000 rows of dimension 768: at 100,000 rows, against the same reopened tier with fp32 vectors on the heap, it held 0.306 times the bytes per live row, computed 1.055 times the distances per search, and had a recall under churn from 0.0011 below to 0.0014 above. A screen times nothing and reads no resident memory, so this is an opt-in setting without a recommendation. It needs these first ([#164](https://github.com/humemai/tiervec/issues/164)):

1. A measurement, under rules written before it, of float32 and SQ8, each with `HEAP` and `MAPPED`, at 100,000 and 1,000,000 rows of dimension 768 and 1536: heap after a collection and resident bytes per live row, read after the searches with the state of the file cache stated, and recall with the p50 latency at matched recall.
2. A way for a running tier to stay in the setting. A tier with a directory now maps the segments that it builds ([#327](https://github.com/humemai/tiervec/issues/327)); the measurement has to run on that.
3. The costs next to the saving: the first searches after an `open` fault pages in, the exact scans and the rescoring read the mapped file, the tail keeps fp32 vectors on the heap, and a mapped file must not change (above).

## What the first cut leaves out

- Memory mapping of anything but the vectors. Only `VEC` can be mapped ([Mapped vectors](#mapped-vectors)); the other sections are in heap arrays.
- A log of the writes between two checkpoints. The library writes at `checkpoint` only; the host replays what a generation lacks through `RecordSource`.
- An incremental tail: every `checkpoint` writes all of it.
- Soft-deleted rows inside a segment file: `SegmentWriter` refuses a graph that has them. The tier does not make such graphs; it records hidden rows in the tombstone section.
- Lazy and chunked CRC verification. Every section is verified at open.
- The fixed-stride layer 0 layout and padded rows.
- Formats for the flat tail and for IVF.
- A marker for an unclean shutdown.
- A claim about power loss. The order of the flushes is tested on a simulated file system only.
- Per-segment repair: any integrity failure rebuilds the whole tier.
