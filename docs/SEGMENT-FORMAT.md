# Segment files and the manifest

This page describes what the code writes and reads today. A tier is written to a directory with `TieredIndex::checkpoint(dir)` and read back with `TieredIndex::open(dir, config)`: its sealed segments, the rows that deletes and replaces have hidden, and the rows of its tail ([#158](https://github.com/humemai/tiervec/issues/158)). One sealed segment can also be written alone with `Segment::write(path)` and read with `Segment::load(path)`. The code is in `rust/src/segment.rs`, `rust/src/writer.rs`, `rust/src/manifest.rs` and `rust/src/tiered/persist.rs`.

The format was designed by the Java implementation, which was removed on 2026-12-17 (its last state is the branch `java-final`). The golden directories of `conformance/` were written by it, and the Rust crate reads and writes the same bytes ([CONFORMANCE.md](CONFORMANCE.md)).

The records of the host stay the source of truth. Everything in the directory is derived data that can be deleted and rebuilt with `TieredIndex::rebuild_from`. When `open` cannot trust the directory, it returns an error, and the host rebuilds from its records.

The claim the format makes: a process kill at any point of a publish leaves generation N or generation N+1 of the directory, plus files that the next open removes. The first publish into a directory is the exception: killed before its rename, it leaves no generation, and the next `checkpoint` removes its files. No claim is made about power loss (see "What a crash leaves behind").

## Files in an index directory

| File | What it holds |
|---|---|
| `seg-<id>.tvs` | One immutable segment: the arrays of one sealed graph. The id is zero-padded to at least six digits. |
| `manifest-<generation>.tvm` | One generation, in one file: the live segments, a configuration fingerprint, the tombstone section, and the tail section when the tail is not empty. The generation is zero-padded to 20 digits. Files `tomb-<generation>.tvd` and `tail-<generation>.tvt` of the older layout are not read; the cleanup deletes them. |
| `*.tmp` | A file being written. Never named by a manifest. Removed at open. |
| `LOCK` | An empty file whose operating system lock says which process owns the directory (see "One process per directory"). Never deleted. |

Nothing that a manifest names is ever modified. A new state is a new manifest and, when needed, new segment files.

## One process per directory

`checkpoint` and every `open` take an exclusive lock on `LOCK` before they read or write anything else in the directory, and the tier keeps it until `close`, or until a `checkpoint` into another directory has succeeded. A second process gets `Error::Locked`, which names the directory, and nothing there changes. This includes `open_records`: it does not rebuild when the directory is locked, because two owners of one directory would delete each other's files. The tiers of one process do not share a directory: a second tier of the same process that opens or checkpoints into a held directory gets `Error::Locked` too, as a second process does.

A checkpoint reuses a segment file of the tier's last generation in the directory only while the newest manifest file there is byte for byte the one that the tier read or wrote (`manifest::is_newest`). Otherwise the checkpoint writes every segment again, under ids above every segment file in the directory. Because the lock is held for the whole life of the tier, no other tier or process can have published there in between, and the comparison is a second guard.

The lock is the operating system's, so it ends with the process, however the process ends, and there is no stale lock to remove. On Windows it can end a moment after the process has: an `open` right after a process was killed can return `Error::Locked`, and a host that restarts at once tries again (the documentation of `LockFileEx` gives no bound for the release). Do not delete the file while a process uses the directory. Whether the lock holds between machines on a network file system depends on that file system, and nothing here tests it.

### The lock call

The lock is exclusive, on the whole file, and fails at once instead of waiting. It is taken by `DirectoryLock::try_acquire` in `rust/src/lock.rs`. Another implementation that shares a directory with this library has to take the same lock with the same call. Other lock calls of the same system need not see it: on Linux, `flock`, which `std::fs::File::try_lock` uses, does not exclude this lock (found in [a test of 2026-11-30](https://github.com/humemai/tiervec/blob/main/research/71-rust-pilot/ECOSYSTEM.md#the-directory-lock)).

| Platform | Call | Arguments |
|---|---|---|
| Linux, macOS | `fcntl(fd, F_SETLK, &fl)`, a POSIX record lock | `l_type = F_WRLCK`, `l_whence = SEEK_SET`, `l_start = 0`, `l_len = 0` (to the end of the file, however long it grows) |
| Windows | `LockFileEx` | flags `LOCKFILE_EXCLUSIVE_LOCK` and `LOCKFILE_FAIL_IMMEDIATELY`, offset 0, length `i64::MAX` bytes (`0xFFFFFFFF` low, `0x7FFFFFFF` high) |

The library opens `LOCK` for writing and creates it when it is missing. A POSIX record lock belongs to the process, not to the descriptor: another lock call of the same process on the same file succeeds, and closing any descriptor of the file in that process releases the lock. So `DirectoryLock` keeps a process-wide set of the directories that it holds and refuses a second `try_acquire` of one of them. A library of another language in the same process is not covered by that set. The job `directory lock` of `.github/workflows/rust.yml` runs the lock tests on Linux, macOS, and Windows.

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

| 14 | `RABITQ_CODES` | u8 | `n * code_bytes` | The RaBitQ codes of the rows (see "RaBitQ codes"). Required, and present only with sections 15 and 16. |
| 15 | `RABITQ_FACTORS` | f32 | `5 * n` | The five factors of each row. Required. |
| 16 | `RABITQ_CENTROID` | f32 | `dim` | The centre that the residuals were taken from. Required. |
| 17 | `SQ8_MEAN` | f32 | `dim` | The mean that the SQ8 codes are taken about (`graph.sq8Centered`). Required when present. See "Centered SQ8 codes" below. |
| 18 | `SQ8_CHUNKS` | u32 | `1 + 2c` or `1 + 2c + n` | Only in an image that the SQLite adapter keeps in its database, instead of `SQ8_CODES`. Required when present. See "Codes in chunks" below. |
| 19 | `SQ8_CHUNK_ROWS` | u32 | 1 | Only beside `SQ8_CHUNKS`, when a full chunk is not 16,384 rows. Required when present. See "Codes in chunks" below. |

Section ids are never reused. The `REQUIRED` flag (bit 0 of the section flags) is set on the sections a reader cannot do without, and matters only for ids a reader does not know.

### Footer

The footer starts with 64 bytes of metadata (72 when it holds the count at offset 64), then one 40-byte entry per section.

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
| 48 | 4 | flags: bit 0 is the SQ8 parameter flag, bit 1 is the fp16 copy flag (set exactly when the file has `VEC16`), bit 2 is the external vectors flag (see "External vectors"), bit 3 is the codes-only flag (see "Codes only"), bits 4 to 7 are the width of the RaBitQ codes (0, 1, 2 or 4; see "RaBitQ codes"), bit 8 says that the graph is flat (`graph.flat`): no row is above layer 0 (the top level at footer offset 4 is 0, else the file is `Error::Corrupt`) and the entry row is the one nearest to the mean. A reader that does not know the bit reads the graph as any other graph of one layer |
| 52 | 4 | number of sections |
| 56 | 4 | offset of the first section entry: 64, or 72 when the metadata holds the count at offset 64. A reader takes the offset from here |
| 60 | 4 | measured effort: the search beam that the build found this graph needs on its SQ8 codes (see "Measured effort" in DESIGN.md), or 0 when none was measured (a segment under 50,000 rows, a walk on fp32 or RaBitQ codes, and every file that an older library wrote). Older readers ignore it (it was reserved and written as 0); the footer CRC covers it. A file with 0 here is byte for byte what it was before |
| 64 | 4 | present only when the offset at 56 is at least 72: the rows added to and removed from the segment since the effort at offset 60 was measured, by merges that copied its graph and kept that number ([#810](https://github.com/humemai/tiervec/issues/810)); `0xFFFFFFFF` when the measurement of this segment could not be made. A writer leaves it out when it is 0, so a file without it is byte for byte what it was before, and an older library reads a file with it and ignores it |
| 68 | 4 | zero, present with offset 64 |

A section entry is: id u16, flags u16, element width u32, element count u64, offset u64, length u64, CRC32C u32, reserved u32. The CRC covers exactly the section bytes.

### Locator

The last 32 bytes: magic `TVSEGEND` (8), footer offset u64, footer length u32, footer CRC32C u32, total file length u64. The locator is the last thing written. A file that was cut short, or that has bytes appended, does not end in a locator that agrees with its own length, and fails after reading 32 bytes.

### Sizes

The file holds the arrays of the in-memory graph, with `VERS` and `BYID` in place of the two sorted-id arrays the graph keeps, and no deletion bitmap. The file length is `4096`, plus the sections each rounded up to the alignment, plus `64 + 40 * sections`, plus 32. With `VEC16` the vectors count `2 * n * dim` bytes, in the file and in memory.

### The fp16 copy

A segment keeps its full-precision vectors in one of two forms, chosen when the segment is built ([#568](https://github.com/humemai/tiervec/issues/568), after the screen S34 of [#563](https://github.com/humemai/tiervec/issues/563)): `VEC`, the fp32 copy, or `VEC16`, the fp16 copy. Exactly one of the two is in a file. The option is `graph.fp16`, `false` by default, so an index that does not set it changes in nothing. It is meant for a graph with `graph.sq8`: the walk runs on the SQ8 codes, the rerank reads the fp16 copy, and the copy takes half the bytes of the fp32 one. A segment without codes can have it too; its walk and its exact scans then read the fp16 values.

- An element of `VEC16` is the little-endian bit pattern of the fp16 value nearest to the fp32 value, ties to even (`f32_to_f16` in `rust/src/segment.rs`). A value beyond 65,504 in magnitude becomes infinite and nothing checks for it; embeddings are far inside that range.
- A reader widens each element to fp32 exactly (`f16_to_f32`), so the rerank, an exact scan, a merge, and the SQ8 codes that a later layout change makes all read the fp16 values. Rounding a widened value again gives the same bits, so a merge of fp16 segments into an fp16 segment changes no vector: a merge inserts the stored rows as they are (`add_many` with `stored`), and does not normalize a cosine row a second time, which could move its last half-float bit. A row from the tail is normalized as before.
- The SQ8 codes and their parameters are made from the fp32 vectors that the build was given, before they are rounded. A file records them as they are, and a reader does not make them again.
- The footer flag bit 1 and the section agree. A file with both `VEC` and `VEC16`, with neither, or with the flag set and no `VEC16` (or the section and no flag) is `Error::Corrupt`.
- A file with `VEC16` has minor version 1. A file with `VEC` is written with minor 0 as before, byte for byte. A reader that does not know section 13 refuses the file, because the section is marked required (`Error::Unsupported`).
- With `vectorStorage` `MAPPED` a `VEC16` section stays in the file, as `VEC` does ([Mapped vectors](#mapped-vectors), [#646](https://github.com/humemai/tiervec/issues/646)). With `HEAP`, and under `AUTO` in either layout, it is read into an array of fp16 values (2 * dim bytes a row in memory). Both forms widen a row when a distance reads it.
- Old segments: a file without `VEC16` is read as it always was, and an index opened with `graph.fp16=true` keeps such a segment as it is. A merge or a rebuild writes the form that the configuration of that moment asks for, as it does for `graph.sq8`.

### External vectors

A third state of the vectors ([#577](https://github.com/humemai/tiervec/issues/577), part of [#499](https://github.com/humemai/tiervec/issues/499), store-once): the segment holds no full-precision vector, neither `VEC` nor `VEC16`, because the host database keeps them in its own column and that column is the only fp32 copy. Only a host that stores segments in its own storage writes such a segment (the Rust SQLite adapter, `rust/src/sqlite.rs`); a segment file in a directory never has this state.

- Footer flag bit 2 is set, and the file has neither `VEC` nor `VEC16`. The file has minor version 2. Flag bit 2 with `VEC` or `VEC16`, or with no SQ8 codes (flag bit 0 and the `SQ8_CODES` section), is `Error::Corrupt`: the walk of such a segment runs on its codes, and without them it could not walk.
- A search needs a `VectorSource` (Rust: `SearchParams::vectors`): the walk and every scan of candidates run on the SQ8 codes, and the candidates are rescored with the vector that `VectorSource::row(id, out)` copies from the host, one point read each. The source gives the vector as the host holds it, and a cosine index normalizes it after the read. A candidate that the host has no vector for is left out of the answer. The segment image carries the row ids (`IDS`), so a row of the segment is the host row of the same id.
- A reader that cannot supply the vectors refuses the file with `Error::Unsupported` (`Segment::load` of a file, and the in-memory tier). A file without `VEC` and `VEC16` that is not a codes-only or hosted file is `Error::Corrupt`.
- What the host promises: the vector of an id changes only through a host write that also hides the segment's copy of the id (the adapter's triggers write the hide mark in the same transaction), so a rescore never mixes the codes of an old vector with the value of a new one.
- Merge and rebuild of such a segment read the rows from the same source. The SQLite adapter has no merge yet, so no code reads a segment's rows for a merge today.

### Codes only

A fourth state of the vectors ([#562](https://github.com/humemai/tiervec/issues/562), `graph.sq8Only`): the segment holds no full-precision vector, neither `VEC` nor `VEC16`, and nobody else does. The SQ8 codes are the only copy of a row, and every score of the segment is a code score. See [DESIGN.md](DESIGN.md#segment-graphs) for what a user gives up and the check to run first.

- Footer flag bit 3 is set (with the SQ8 flag, bit 0, and not the fp16 flag, bit 1) and the file has `SQ8_CODES` and `SQ8_PARAMS`, and neither `VEC` nor `VEC16`. The file has **major version 2**, minor 0, and no other file does: major 2 without the flag is `Error::Unsupported`, and the flag in a file of major 1 is `Error::Corrupt`. Flag bit 3 without the SQ8 flag or the codes, with the fp16 flag, with external vectors (bit 2), or with `VEC` or `VEC16`, is `Error::Corrupt`.
- Why a new major and not a minor: a reader that does not know the mode reads a file of minor 3 with an unknown flag and no `VEC` as damage, and the directory logic then falls back to an older generation, which cleanup of that older checkpoint can promote over the newer one, or a rebuild from the host can replace. A reader refuses a larger major as unsupported and stops (`read_latest` in `rust/src/manifest.rs`; a checkpoint refuses to overwrite files of a newer format), so a release before this mode stops on a directory that holds a codes-only segment and changes nothing in it. Downgrading is not promised, but a downgrade must not lose a checkpoint.
- A row is decoded as `base + delta * code` in fp32 arithmetic (one multiply, one add, the code as a signed byte), with the `base` and `delta` of its `SQ8_PARAMS` entry. Both builds decode to the same bits, so the same segment answers with the same score bits in both. A merge reads the rows decoded and quantizes them again (the minimum and the step of a decoded row are those of the original), and a cosine row is stored as it is, not normalized again.
- The distance of a walk, an exact scan of the segment, and the last step of a search are all computed from the decoded row, so they agree: a hit carries the code score and the search does no rerank. Under cosine, centered or not, the library multiplies the dot by `1 / sqrt(qnorm)` when `0.5 < qnorm < 2` (and by 1 otherwise), so that the row is read at length 1 ([#752](https://github.com/humemai/tiervec/issues/752)); this changes no byte of a file.
- The manifest records the mode as bit 1 of its SQ8 byte (bit 0 is the SQ8 flag; bit 1 without bit 0 is damage), so a checkpoint that holds only a tail, with no sealed segment to say it, still carries it. The fingerprint text of the configuration carries `;graph.sq8Only=true`. `open` refuses a manifest whose mode differs from the configuration, and a directory in which a segment is codes-only and the configuration is not, or the other way round, with a `Error::Mismatch` that names the stored mode: open with the stored setting, or rebuild. The fp32 vectors cannot be made back from the codes, and a seal under the wrong mode would drop the exact vectors of the tail.

### Centered SQ8 codes

With `graph.sq8Centered` ([#779](https://github.com/humemai/tiervec/issues/779); `true`, or `AUTO` where it decides so, see [DESIGN.md](DESIGN.md)) the codes of a segment are of `x - m`, where `m` is one vector of the segment, the mean of its rows when it was built from all of them (a merge under `graph.sq8Only` keeps the mean of its largest input instead, and an `INSERT` merge that of the graph it copies).

- The file has section 17, `SQ8_MEAN`, `dim` f32, marked required, and **minor version 4** (also when it has RaBitQ codes or external vectors, which would give it 3 or 2; those are told apart by their flags and sections). A reader that does not know the section refuses the file (`Error::Unsupported`), so it never decodes the codes as codes of the rows. `SQ8_MEAN` without `SQ8_CODES`, or with another count than `dim`, is `Error::Corrupt`. A file without the flag has no section 17 and is byte for byte what it was.
- A row decodes as `base + delta * code + m` in fp32, in that order.
- The third number of `SQ8_PARAMS` (`qnorm`) is the squared norm of `base + delta * code` under L2, which is what the distance to `q - m` reads, and the squared norm of the reconstructed row (with `m`) under cosine and dot.
- Scores on the codes: L2 is `|q - m|^2 - 2 (q - m).x' + qnorm` with `x' = base + delta * code`; cosine and dot take `q.x' + q.m` as the dot. Under cosine the library then multiplies that dot by `1 / sqrt(qnorm)` when `0.5 < qnorm < 2` (and by 1 otherwise), so that the row is read at length 1 ([#752](https://github.com/humemai/tiervec/issues/752)); this changes no byte of a file.

### Codes in chunks

The SQLite adapter stores the SQ8 codes of a segment outside its image, in chunks that several segments can share ([SQLITE-ADAPTER-DESIGN.md](SQLITE-ADAPTER-DESIGN.md), section 7). No file of a directory holds this section, and `Segment::load` refuses an image that has it.

- Section 18, `SQ8_CHUNKS`, replaces section 11. It is marked required, so a reader that does not know it refuses the image. The two together are `Error::Corrupt`.
- It holds u32 values: the number of chunks `c`, then for each chunk its rows and the CRC32C of its bytes, then either nothing or `n` slots, one a row. A slot is the chunk number times the rows of a full chunk plus the place in the chunk. A full chunk holds 16,384 rows, unless section 19 says another number. With no slots, row `r` is in slot `r`.
- Section 19, `SQ8_CHUNK_ROWS`, is one u32: the rows of a full chunk. It is written only when that number is not 16,384, so an image without it is read with 16,384 and holds the bytes that it held before the section existed. A segment of a growing index (`mergeMode` `GROW`) has 256, so that the rows that come back to it rewrite little. It is marked required, so a reader that does not know it refuses the image instead of reading the slots wrongly. A reader refuses any number but 256 and 16,384, and a chunk with more rows than the number.
- A chunk is `rows * dim` bytes of codes. It can hold rows that no slot names (rows that were removed).

### RaBitQ codes

A segment can carry RaBitQ codes of 1, 2 or 4 bits per dimension ([#74](https://github.com/humemai/tiervec/issues/74), configuration key `graph.codes` = `rabitq1`, `rabitq2` or `rabitq4`; the default `none` writes the file of before, byte for byte). The walk of the segment, and an exact scan of its passing rows, run on the RaBitQ estimates, and the search ranks the answer on the full vectors of the segment, as it does for SQ8 codes: the vectors stay in the file (`VEC` or `VEC16`), and the scores that a search returns are exact. The code, the estimator and the error bound are `src/rabitq.rs`, which a segment calls and does not contain, so that an IVF list can call it too.

- Footer flag bits 4 to 7 hold the width (1, 2 or 4; 0 is none) and the file has the three sections `RABITQ_CODES`, `RABITQ_FACTORS` and `RABITQ_CENTROID`, all three or none. All three are marked required. The file has **minor version 3** (the fp16 copy and the external vectors are told apart by their flag and section, not by the minor). A reader that does not know the sections refuses the file (`Error::Unsupported`), so it never walks a graph without the codes it was written with. A reader that knows them refuses a file where the flag bits and the sections disagree, where the width is not 1, 2 or 4, where the dimension is below 2, or that is also external or codes-only (`Error::Corrupt`).
- `RABITQ_CODES` has `code_bytes = ceil(dim / 64) * 64 * bits / 8` bytes a row, in the layout of `src/rabitq.rs` (1 bit: bit `d % 8` of byte `d / 8`; 2 bits: 16 bytes a block of 64 dimensions; 4 bits: 32 bytes a block). `RABITQ_FACTORS` has, a row, `nr`, `1 / kappa`, `err`, the bits of the sum of the code values `sumu` (a u32 in an f32 slot), and `rc`. `RABITQ_CENTROID` is the mean of the rows of the segment. The rotation is seeded with the constant `0x524251540001`, which a file does not record.
- The codes are made from the stored vectors of the rows (for `VEC16`, the widened fp16 values), when the segment is built, in a seal and in a merge, so the centroid is that of the rows of the new segment. An open with another width, or with none, makes the codes in memory from the vectors, or drops them, and leaves the file as it is: the next seal or merge writes the width of the configuration.
- The fingerprint has `;graph.codes=rabitq<bits>` only when the width is not 0, so the text and the SHA-256 of every other configuration are what they were. A configuration with `graph.sq8Only` or an index over a host column (external vectors) does not take the key: the codes need the vectors of the segment.

## Integrity rules

- A reader reads the header block, the locator and the footer first, and checks the magic, the header CRC, the version, the byte-order probe, the locator against the real file length, and the footer CRC. This costs the same for a file of any size and happens before any section is read.
- The section table is checked: offsets aligned, ascending, inside the file, element width times count equal to the length, the width and count of every known section as expected, all required sections present.
- `Segment::load` checks the CRC32C of every section and names the section that failed (`Error::Corrupt { section, .. }`). `TieredIndex::open` does the same for every section that it reads into memory, and for a `VEC` or `VEC16` section that it maps it checks the bounds and the length only (the file length and the footer are checked for every segment): the CRC32C of a mapped section is checked by a merge or a change of layout that reads the segment, by a checkpoint that copies it into a new file, and by `TieredIndex::verify` ([Mapped vectors](#mapped-vectors)). `SegmentInfo::inspect(path)` reads the header and the section table without the section CRCs and is meant for inspection.
- The stored id order is checked while it is used (rows in range, ids strictly increasing), and the layer 0 offsets are checked against the edge count.
- A magic that is not `TVSEG001` is damage. The magic is the same in every version (the version is the major and minor fields after it), so a file that does not start with it is refused with `Error::Corrupt` (section `HEADER`), and the message names the file and the field. `TieredIndex::open` treats such a segment like any other damaged one: see "Open".
- A CRC32C detects accidental damage. It is not protection against tampering.

## Versioning and compatibility

A segment file has a format version `major.minor`.

- The header frame is the same in every version, newer major versions included: the magic in bytes 0 to 7, the major and minor version in bytes 8 to 11, the header length at offset 12, and a CRC32C of all header bytes before it in the last 4 bytes of the header, inside the 4096-byte header block. A reader checks that CRC before it believes the version.
- A header whose CRC does not match is damage, whatever its version field says (`Error::Corrupt`, section `HEADER`). A flipped bit in the version field is this case, and `TieredIndex::open` treats the segment like any other damaged one.
- A reader refuses a file with an intact header and a larger major version (`Error::Unsupported`). A major version of 0 with an intact header is refused the same way.
- A header whose byte-order probe reads back swapped (`0x04030201`) is a big-endian header and is refused with `Error::Unsupported` before the CRC, which does not read back in that case. No single flipped bit turns the probe into its swapped form.
- A reader opens a file with a larger minor version. It ignores a section whose id it does not know, unless the section is marked required, in which case it refuses.
- A newer minor may append header fields (the header length says where the header ends and where its CRC is) and footer metadata (the offset of the first section entry says where the table starts).
- A different byte order, an id width other than 8, a layer 0 layout other than CSR, and a row stride other than `dim` are refused in this version.

The manifest, the tombstone section, and the tail section carry their own `major.minor` under the same rule. The frame of a manifest is the same in every version: the magic, the major and minor version, the body length at offset 12, and the CRC32C of the body in the 4 bytes after the body. A reader checks the length and that CRC before it believes the version, so a damaged version field is `Error::Corrupt` and only an intact manifest can be refused as newer. The frame of a tail section is that of a segment header. The tombstone section is compared with the length and CRC that the manifest holds before it is read. A manifest, a segment, or a tail section that a reader does not understand is refused, not skipped: falling back to an older generation would silently serve stale data.

| File | Version written | Versions read |
|---|---|---|
| Segment | 1.0, 1.1 with `VEC16`, 1.2 with external vectors, 1.3 with RaBitQ codes, or 2.0 codes only | 1.0, 1.1, 1.3 and 2.0 (Rust also 1.2, from the host's storage only) |
| Tombstone section | 1 | 1 |
| Tail section | 1 | 1 |
| Generation file (manifest) | 3 | 3 only |

Major 3 of the manifest is the layout with the tombstone section and the tail section inside the generation file, after the body and its CRC32C: the file is `body (frame and fields), CRC32C of the body, tombstone section, tail section`, and its length is exactly the body length plus 4 plus the tombstone length plus the tail length that the body records (`bad manifest length` otherwise). `tombGeneration` must equal the generation. Majors 1 and 2 kept the tombstones and the tail in files of their own ([#331](https://github.com/humemai/tiervec/issues/331): a changed checkpoint flushed five times, about 29 ms on the benchmark host, against a bar of 20 ms for a changed unload); this version has no reader for them. It refuses a directory of major 1 or 2 with `Error::Unsupported` (never skipped for an older generation), on `open` and on `checkpoint`, and a release that reads only major 1 or 2 refuses a directory of major 3 the same way. There is no migration: a host that has such a directory rebuilds it from its records. The checksum of the tombstone section covers every byte before the section's own CRC32C ([#173](https://github.com/humemai/tiervec/issues/173)), so a tombstone section of the same generation, segments, and row counts that marks other rows is refused.

## Manifest and tombstone section

`manifest-<generation>.tvm` holds: magic `TVMAN001`, version, the body length, the generation, the epoch and the high-water id of the host (both "none" for a tier that never had an epoch; otherwise the host's epoch and the largest id that a segment or the tail holds), the version counter of the tier, the next free segment id, a fingerprint of the data-affecting configuration (dimension, metric, id width, `M`, `efConstruction`, whether SQ8 is on and whether the index keeps only codes, the layer 0 layout), the generation, length and CRC of the tombstone section (the CRC32C of the section without its last 4 bytes), the tail fields (row count u64, section length u64, CRC32C of the rows u32, reserved u32; all 0 for an empty tail), one entry per live segment (id, row count, file length, the header CRC, smallest and largest row version), and a CRC32C of everything before it. The tombstone section follows the CRC, then the tail section. File names are built from the ids in the manifest, never read from it.

The tombstone section holds: magic `TVTOMB01`, version, the generation, the number of segments, then for each segment its id, its row count and one bit per row (in 64-bit words, row `r` is bit `r & 63` of word `r >>> 6`), and a CRC32C.

A set bit marks a row that a delete or a replace has hidden. The row stays in its segment file, which is never modified, until a merge rewrites the segment. Each generation has its own tombstone section, so a checkpoint that only deleted ids writes a new generation file and no segment. A reader refuses (`Error::Corrupt`, section `TOMBSTONES`) a bit at or above the row count of its segment, and a section that leaves a row of an id visible while it marks a newer row of the same id: a tier hides older copies only.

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

A tail row is the only visible copy of its id. Every copy of that id in a segment is older and marked in the tombstone section: that covers a replace of a sealed id, and an id that was deleted and added again. A deleted id has no tail row. A reader refuses (`Error::Corrupt`, section `TAIL`) a section of another length, header, or row checksum than the manifest says, an id twice, versions that do not increase from at least 1 to at most the version counter, an id of which a segment shows a copy or holds a newer one, and inside an epoch an id above the high-water id.

Every `checkpoint` that publishes a generation (see [A checkpoint with nothing to record](#a-checkpoint-with-nothing-to-record)) writes the whole tail again, `40 + n * (16 + 4 * dim)` bytes and the same flush as the rest of the generation file, and writers wait while it does; searches do not. At dimension 768 that is 6.2 MB for 2,000 rows (the default seal threshold) and 24.7 MB for 8,000 rows (the default back pressure limit, which one batch can exceed). Neither the write nor the read holds the section as one array: the rows go through a buffer of 1 MiB (the tail section is written in place after the tombstone section, with its CRC32C computed on the way, and the manifest that records its length and CRC32C is written at the start of the file last), and `open` reads them through the same buffer. Only the manifest body is read at once, and it is capped at 64 MiB; a tail section is limited by the file system and by the row count (at most 2^31 - 9 rows), not by 2^31 bytes. `open` reads the file and puts the rows into the flat tail, in memory also with `MAPPED` storage, and builds no graph. The time of either is not measured yet.

## Publish

A publish (`publish` in `rust/src/tiered/persist.rs`) makes a new generation live. The segment files it names are written and flushed first (`Segment::write` creates a new file and flushes it), by `checkpoint` or earlier, by the build of a [mapped](#mapped-vectors) tier. Before the first generation of a directory, `checkpoint` makes the directory and the parents it lacks, one level at a time, and flushes each name into its parent; it flushes the name of the deepest directory that was already there too, because a killed `checkpoint` may have made it (when that parent may not be read, the name is left to whoever made the directory).

| Step | Action | Hook point (`Step`) |
|---|---|---|
| 1, 2 | Write the segment files, flush each | `SegmentsWritten` |
| 3 | Only for the first generation of a directory: flush the directory, so that the names of the segment files are durable. A later generation skips it: if a power cut loses a segment name, the readers skip that generation and the one before serves | (none) |
| 4 | Write the whole generation file (body, tombstone section, tail section) under a temporary name | `ManifestTmpWritten` |
| 5 | Flush the temporary file | `ManifestTmpSynced` |
| 6 | Rename it to `manifest-<generation>.tvm` | `ManifestRenamed` |
| 7 | Flush the directory | `DirSyncedAfterRename` |
| 8 | The caller switches its in-memory view, then `manifest::gc` deletes what the new manifest does not name | (none) |

A changed checkpoint whose segments are already on disk flushes twice: the generation file and the directory (three times when the tier does not know the generation it replaces to be durable: the first generation of a directory, a retry after a failed publish, the first checkpoint after an `open`; the directory is then flushed before the rename as well). A checkpoint with nothing to record flushes nothing. A test with a recording file system counts both (`rust/tests/crash.rs`, `rust/src/fs.rs`). Before [#331](https://github.com/humemai/tiervec/issues/331) a generation was a manifest, a tombstone file and a tail file, flushed one by one with a directory flush between them: five flushes, about 29 ms at every row count on the benchmark host, against the bar of 20 ms for a changed unload.

The rename is the only moment a generation becomes visible, and by then every byte it names was already flushed. Generation N is deleted only in step 8, after step 7, so an unfinished N+1 can exist only while N and all its files still exist. The cleanup at the end of `open` flushes the directory before its first delete: an open that finds an N+1 whose process was killed between steps 6 and 7 makes that rename durable before it removes N. The cleanup of step 8 does not flush it again ([#226](https://github.com/humemai/tiervec/issues/226)). It runs only after step 7 has returned, so the rename and every file and name of N+1 are durable before its first delete, and it deletes only files that N+1 does not name. A crash during it therefore leaves N+1 whole, with some older files left for the next cleanup, in whatever order its deletes reach the disk. When step 7 throws, the publish throws, no cleanup runs, and the next checkpoint publishes again (see the failed flush below). A manifest is never overwritten: publishing a generation that exists is an error.

On Windows the directory flush of steps 3 and 7 does nothing, because a directory cannot be opened there for it (`Fs::sync_dir` in `rust/src/fs.rs`). File contents are still flushed with `sync_file`, so the bytes of every file are flushed before the rename. The directory entry (the new name, the rename) is not flushed by the library, so a power loss right after a rename can lose the rename on Windows. A process kill is covered on Windows as on Linux, because the claim above is about process kills only.

### A checkpoint with nothing to record

`TieredIndex::checkpoint(dir)` publishes no generation, and returns after the steps below, when all of this holds ([#226](https://github.com/humemai/tiervec/issues/226)):

- `dir` is the directory of the tier's last `checkpoint` or `open`, and the tier knows its generation N.
- In memory nothing differs from N: the version counter (every `add`, `delete` of a live id, and `apply` that changes something raises it), the epoch, the segments (the same files in the same order; a segment that a seal, a merge, or a rebuild made is in no manifest yet, whether or not its build wrote a file), the fingerprint, and the high-water id.
- On disk nothing differs either. No file name in the directory has a higher generation than N. A manifest of another major (not read) or another minor is rewritten. Every segment it names passes the checks of `read_latest`. The generation file is byte for byte what this checkpoint would write: the tombstone section holds those bytes, and the tail section holds exactly the rows of the tail.

When any of these fails, or a file cannot be read, the call publishes a generation as the table above says. It also publishes when a publish or a flush of this process in `dir`, by this tier or another, has failed with an I/O error and no publish there has succeeded since.

Otherwise the call takes the lock like every checkpoint, flushes the generation file and the directory unless this tier has already done so (it has after its own publish, and has not for a generation that it read at `open`), and runs the cleanup, which flushes the directory before its first delete, as the one of `open` does.

Why every guarantee of a publish still holds:

- **What is visible.** The call writes no file and renames nothing, so a kill at any point of it leaves generation N, which was whole before the call. The cleanup deletes only files that N does not name, after a directory flush, as at `open`, and after a publish, whose last step flushed the directory.
- **What is durable on return.** After a publish by this tier, every file that N names and every name was flushed in the publish order before `checkpoint` returned, and nothing has written to them since. After an `open`, the writer of N flushed the file contents before the rename, but may have been killed before the flush of step 7; the first unchanged checkpoint flushes the directory, and the generation file again, which also covers files that another program copied there. Segment files are not flushed again, here or by a publish that reuses them.
- **After a failed flush.** A system may drop what a failed flush could not write and report success for the next one, so a failed flush is not repeated and trusted: the next checkpoint writes the generation file anew, as a publish. The process remembers this in memory only. A flush that failed in an earlier process is not known, and there the repeated flush is all that an unchanged checkpoint adds.
- **What the host sees.** The directory holds the state of the tier, which is what the call promises. The one difference from a publish is that the generation number does not rise.

The tests of `rust/tests/crash.rs` and `rust/src/tiered/persist.rs` cover each kind of change and of difference on disk, a failed publish, and a failed flush: they cut the first publish between the rename and its flush, open, checkpoint, and expect every directory that a power cut can then leave to open as that generation.

### Guarantees per platform

These are the platforms that CI runs. "N or N+1" means that the directory opens as the generation before the publish or the new one, never a mixture.

| | Linux x86-64 | Linux arm64 | macOS arm64 | Windows x64 |
|---|---|---|---|---|
| File contents flushed before the rename (`sync_file`) | yes | yes | yes | yes |
| The rename itself flushed (directory flush) | yes | yes | yes | no |
| A process kill during a publish leaves N or N+1 | yes | yes | yes | yes, and the lock of the killed process can be released a moment later |
| A power loss | no claim | no claim | no claim | no claim, and a rename that has returned can be lost |
| Tested by cutting the publish after each step and from the directories a power cut can leave (`rust/tests/crash.rs`, `rust/tests/model.rs`) | every change | every change | every change | every change |
| Tested by a model of a power cut over random operations (`rust/tests/model.rs`) | every change | every change | every change | every change |
| Flush order tested on a recording file system (`rust/src/fs.rs`, `rust/tests/crash.rs`) | every change | every change | every change | no, there is no directory flush to order |

"Every change" is the checks of `rust.yml` on a pull request. None of these tests cuts the power. With the heap reader (`Heap`, and `Auto` while the vectors fit in the memory budget) no file is mapped while a merge replaces it; what the mapped reader changes is in [Mapped vectors](#mapped-vectors).

### What a crash leaves behind

The table is for a process kill (the page cache survives). A crash after a step leaves:

| Crash after | Visible generation | Left on disk for the next open to remove |
|---|---|---|
| 1, 2 or 3 | N | a complete or partial new segment file |
| 4 or 5 | N | new segment files and a temporary generation file |
| 6 or 7 | N+1 | the files of generation N |
| 8 | N+1 | whatever the cleanup had not yet deleted |

In the first publish into a directory there is no generation N. After a crash before the rename (steps 1 to 5), `open` returns `Error::NoManifest` and deletes nothing. The next `checkpoint` into the directory numbers its files above the leftover ones and removes them after its publish.

`rust/tests/crash.rs` cuts the publish after each step, with rows in the tail and with deleted, replaced and re-added ids in both generations, and checks which generation `open` finds, that the segments serve the same results as the in-memory graphs, and that the next open leaves exactly the files of that generation. Run with `TIERVEC_CRASH_STORAGE=mapped` it does the same with mapped vectors. The recording file system builds the directories that a crash can leave after each write, flush, rename and delete: a file keeps what was flushed, and each new name, rename or delete since the last flush of its directory may or may not be there. Each directory must open as exactly generation N or exactly generation N+1.

The claim stays a process kill. The recording file system is a model: it shows that the library asks for its flushes in an order that holds under it, not what a particular file system or drive does when the power goes, and it does not cover Windows, where the directory cannot be flushed.

## Open

`TieredIndex::open(dir, config)`:

1. `read_latest`: list the manifests, newest first. For each, check magic, version, CRC, that every named file exists with the recorded length and a valid header (for a segment also footer and locator), and that the file has the length that its body says and the tombstone section matches. The first that passes is current. A candidate that fails is skipped; a segment whose first eight bytes are not the magic fails like one with a bad header CRC. If none passes it returns `Error::Corrupt`; an empty directory returns `Error::NoManifest`; a manifest in a newer format returns `Error::Unsupported` at once.
2. Compare the fingerprint with the configuration: the dimension and the metric, and `M` and `efConstruction` when the configuration holds another value than the library's default. A difference returns `Error::Mismatch`. The SQ8 flag is not compared, because each segment file records its own codes ([#325](https://github.com/humemai/tiervec/issues/325)); the codes-only mode is compared, because it cannot be changed after the index is created.
3. Read the tail section and compare its row checksum with the manifest, then read every segment with every section checksummed and compare it with its manifest entry. With `vector_storage` set to `Mapped` the `VEC` or `VEC16` section is mapped instead of copied, and its bounds and length are checked but not its CRC32C ([Mapped vectors](#mapped-vectors)).
4. Delete the files that the manifest does not name (orphans of a crashed publish, older generations).
5. Restore the version counter and the epoch, mark the rows of the tombstone section as hidden, and start the tier with the segments and with the tail rows back in the tail.

A damaged row of the tail is found in step 3, like a damaged section of a segment: `open` returns an error and does not fall back to an older generation. A generation file that is cut or longer than its body says, or whose tail section has a damaged header, is found in step 1.

Any failure returns an error. `TieredIndex::open_records(dir, dim, metric, config, host)` catches it and builds the tier from the records of the host (`host.all_live()`) with `rebuild_from`; `open_fallback_cause()` tells why. The files of the directory are left as they were in that case; a mapped tier adds the segment files of its rebuild beside them, except when the cause is `Error::Unsupported`. A process killed during such a rebuild leaves them until the next successful `open` or `checkpoint`. The next `checkpoint` replaces the contents, with one exception: when `open` failed with `Error::Unsupported`, `checkpoint` into that directory returns the same error and changes nothing, so that an older reader does not destroy files that a newer one wrote.

`open_records` adds, after step 5, the epoch comparison (another epoch gives a cold index), the drop of ids above the host's recovered maximum (rebuilt segments and a new generation before it returns), the liveness check, and the replay of the host's live records above the high-water id: see [ID-EPOCH-AND-REPLAY.md](ID-EPOCH-AND-REPLAY.md).

## Mapped vectors

Every section of a segment can be in memory. With `Config::vector_storage` set to `Mapped`, or under the default `Auto` when fp32 vectors do not fit in the memory budget ([DESIGN.md](DESIGN.md#memory-budget-and-layout)), the fp32 vectors (section `VEC`) stay in the segment file, which is mapped read-only ([#27](https://github.com/humemai/tiervec/issues/27)): in the segments that `open` reads, and in those that a tier with a directory builds ([#327](https://github.com/humemai/tiervec/issues/327)). `Mapped` does the same for the fp16 copy (section `VEC16`, [The fp16 copy](#the-fp16-copy), [#646](https://github.com/humemai/tiervec/issues/646)); `Auto` does not map that copy. What this section says of `VEC` holds for a mapped `VEC16`, with 2 bytes an element instead of 4. The file format does not change. The code is `rust/src/mapped.rs` (the `Vectors` enum).

The key of the configuration map is `vectorStorage`. It is not in the fingerprint, and `reconfigure` does not change it.

| | `HEAP` | `MAPPED` |
|---|---|---|
| fp32 vectors of a segment, or the fp16 copy | one array, `4 * n * dim` bytes in all (fp16: `2 * n * dim`); the file is one section | the mapped file |
| Ids, versions, graph, SQ8 or RaBitQ codes and their parameters | heap | heap |
| Checks at `open` | every section CRC32C | every section CRC32C except `VEC` or `VEC16`, which gets its bounds and length checked; it is checksummed by a merge, a change of layout, a copy into a new file, and `verify` |
| Bytes read at `open` | the whole file | the file without the vectors |
| Hits and scores | | the same |
| A distance to a vector | reads the array | reads the mapping, with no copy |

**What it saves and costs.** The vectors leave the heap, and the pages in use are in the page cache of the operating system. The section has the alignment of the format (4096), so the rows are aligned for `f32` and for fp16. The cost of a distance on a mapped row, and the memory per row of each layout on Rust, are not measured yet ([#774](https://github.com/humemai/tiervec/issues/774)). The heap and mapped numbers that the Java implementation measured are in `results/` as the record. The default keeps fp32 on the heap while it fits in the memory budget.

**What it covers.** The segments that `open` reads, and the ones that a tier builds once it has a directory (next section). A segment that was built without a directory is in memory, also after a `checkpoint` has written it; a later `open` maps it. The memory held that `HostEnv` compares with its budget leaves the mapped vectors out.

**Checks.** `open` does not read a mapped `VEC` or `VEC16` section: it checks that the section lies inside the file, that its length is rows times dimensions times 4 (fp16: times 2), and, as for every segment, the header, the footer, the file length and the CRC32C of every other section. It maps the section only after every check of the segment has passed: a segment that is refused is not mapped. The first searches fault the pages of the mapping in. This is the split that Lucene makes for its flat vector files: a length and footer check at open, the whole checksum when the segment is merged or when the user asks (Lucene's `checkIntegrity`). Opening a collection of 2,000 rows of 1,536 dimensions no longer reads its 12.3 MB of vectors, and opening 100 million rows of 768 dimensions no longer reads 307 GB ([#716](https://github.com/humemai/tiervec/issues/716)).

What checks the vectors, and when: a merge and a change of layout check the CRC32C of every input before they read it, so a damaged vector is never copied into a new segment that would carry a valid checksum of its own; a checkpoint that writes a mapped segment into a new file checks it first; `TieredIndex::verify()` returns a line for each problem and never fails for a damaged file. A damaged vector page is therefore found by the next merge or by `verify`, not by `open`, and it can no longer make `open` fall back to an older generation. A file that was cut short or whose footer was not written fails the length and footer checks at `open` as before. Pages of the section that never reached the disk are excluded by the order of the writes: the file is flushed before the manifest that names it is renamed into place ([Publish](#publish)), so a generation that `open` accepts names only files that were complete on disk.

**Sections above 2 GiB.** The limit of the format, `n * dim` at most 2^31 - 9, holds for the heap and the mapped reader.

**Unmapping.** A mapping lives as long as the view of the tier that reads the segment. A search can still be reading a segment that a merge has replaced, so the file is removed only after the last view that reads the segment is gone (the file belongs to a `PendingFile` in `rust/src/pending.rs`, which is dropped after the mapping). `close` releases the directory lock.

**Deleting a mapped file.** A `checkpoint` or an `open` can retire a segment whose file is still mapped. The file is removed after the last view is gone, so the delete never meets a live mapping on any platform, Windows included.

**The files must not change.** Nothing may modify, truncate, or overwrite a file that is mapped; the library itself never modifies a segment file. The CRC32C of the vectors is checked by a merge, a change of layout, a copying checkpoint, and `verify`, not at `open`, so a change of the file reaches searches unnoticed until one of those, and a page that cannot be loaded (a file that was cut short, a read error of the device) ends the process with a signal. A tier with the heap reader does not depend on its segment files after `open`. Use `Heap` for a directory on a network file system.

### Segment files written at build time

A mapped tier has a directory once an `open` has returned it, or after its first `checkpoint` (a checkpoint of an empty tier is enough). From then on each seal, merge, `merge_now`, and rebuild writes every segment as soon as its graph is built: the vectors go from the builder's blocks straight into the file (no second copy of them), the file is flushed, its vector section is read back and checksummed, and it is mapped, all before the next segment of the same build starts. One swap publishes the segments to searches, as before. Without a directory, in one that cannot be written, or on a file system other than the default one, the tier builds in memory.

- **No manifest names the file** until the next `checkpoint` into that directory, which names it instead of writing it again. A process killed in between leaves a file that the next `open` removes; the generation before it opens as it did. A file that has gone missing is written again from the mapping. A file whose length or header is not the written one makes `checkpoint` throw `Error::Corrupt`.
- **Other tiers of the process** in the same directory keep the file and do not reuse its id: the ids that wait for a checkpoint are held in memory, per directory. Other processes are kept out by `LOCK`.
- **The tier deletes it** when a merge or a rebuild retires its segment, when a build fails (every file that the build wrote), when a `checkpoint` moves the tier to another directory, and at `close`. So a `close` without a `checkpoint` leaves the directory with the files of its generations only.
- **A publish that fails** after the manifest step has begun may have left a manifest that names the file. The tier then neither deletes it nor names it again: the next `checkpoint` writes that segment from its vectors, and its cleanup removes the old file.
- **A write that fails** (a full disk) fails the build. Nothing changes, and a background build is tried again later; the segment is not kept in memory instead.
- **Rebuild.** `rebuild_from` reads one segment of records, reserves their versions, builds and writes the segment, and drops the vectors before it reads on; it keeps ids and graphs. An id that comes again in a later segment hides the earlier row, which stays in its file until a merge.
- **Moving a heap segment** into the mapped layout needs no reopen: under `Auto` the maintenance writes a compact segment file for one segment at a time ([DESIGN.md](DESIGN.md#memory-budget-and-layout), [#325](https://github.com/humemai/tiervec/issues/325)).

`rust/tests/mapped.rs` covers each of these with small segment limits: a tier that answers and writes as a heap tier, the file of a build that waits for a checkpoint and goes with its segment, a tier without a directory that keeps its segments in memory until it has one, a checkpoint into another directory, a damaged vector section that is refused and not mapped, and searches and writes that go on while a mapped tier seals and merges. `rust/tests/mapped_fp16.rs` covers the fp16 copy: the same hits, score bits, and files as a heap tier for SQ8 and RaBitQ codes, and a damaged or cut `VEC16` section. The memory of a build in this layout is not measured.

### SQ8 codes with mapped vectors: not measured yet

This is the compact layout that the default `Auto` takes when fp32 vectors do not fit in the memory budget ([DESIGN.md](DESIGN.md#memory-budget-and-layout)). A segment file records whether it has codes, so one directory can hold segments with and without them.

`graph.sq8=true` with `vectorStorage=MAPPED` keeps the SQ8 codes in memory and the fp32 vectors in the file. It passed the storage screen ([S14](SCREEN-IDEAS.md#s14-results)) at 10,000 rows and then at 100,000 rows of dimension 768: at 100,000 rows, against the same reopened tier with fp32 vectors on the heap, it held 0.306 times the bytes per live row, computed 1.055 times the distances per search, and had a recall under churn from 0.0011 below to 0.0014 above. A screen times nothing and reads no resident memory, so this is an opt-in setting without a recommendation. It needs these first ([#774](https://github.com/humemai/tiervec/issues/774)):

1. A measurement, under rules written before it, of float32 and SQ8, each with `Heap` and `Mapped`, at 100,000 and 1,000,000 rows of dimension 768 and 1536: memory held and resident bytes per live row, read after the searches with the state of the file cache stated, and recall with the p50 latency at matched recall.
2. A way for a running tier to stay in the setting. A tier with a directory now maps the segments that it builds ([#327](https://github.com/humemai/tiervec/issues/327)); the measurement has to run on that.
3. The costs next to the saving: the first searches after an `open` fault pages in, the exact scans and the rescoring read the mapped file, the tail keeps fp32 vectors in memory, and a mapped file must not change (above).

## What the first cut leaves out

- Memory mapping of anything but the vectors. Only `VEC` and `VEC16` can be mapped ([Mapped vectors](#mapped-vectors)); the other sections are in memory.
- A log of the writes between two checkpoints. The library writes at `checkpoint` only; the host replays what a generation lacks through `RecordSource`.
- An incremental tail: every `checkpoint` writes all of it.
- Soft-deleted rows inside a segment file: `Segment::write` refuses a graph that has them. The tier does not make such graphs; it records hidden rows in the tombstone section.
- Lazy and chunked CRC verification. Every section is verified at open.
- The fixed-stride layer 0 layout and padded rows.
- Formats for the flat tail and for IVF.
- A marker for an unclean shutdown.
- A claim about power loss. The order of the flushes is tested on a simulated file system only.
- Per-segment repair: any integrity failure rebuilds the whole tier.
