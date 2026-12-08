# tiervec in Rust

A second implementation of tiervec. The goal, decided on 2026-12-08, is full parity with the Java build, so that a Rust database can use every capability the way ArcadeDB uses the Java build; the segment format stays the contract between the two ([issue #71](https://github.com/humemai/tiervec/issues/71)). Today the crate reads sealed segments and searches them: Java writes the files, and this crate reads them. It is not published, its API can change at any time, and it has no dependency outside the Rust standard library.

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
| Manifest and tombstone file, with the fallback to an older generation | `Manifest`, `TieredIndex.open` | `SealedIndex::open` |
| fp32 dot and squared L2, SQ8 dot, in the summation order of the JVM | `VKern`, `Kernels`, `NKernels.dotF8N` | `SumOrder` |
| Graph search: upper layers, beam, filters, scan-first plan, visit budget, exact scan (ranked on the codes, best 100 rescored, when the graph has them), SQ8 rescore | `SealedGraph`, `FilterPlan` | `Segment::search` |
| Search over several segments: hidden rows, newest segment first, one shared fp32 rescoring list of `ef` rows for segments with SQ8 codes, merge by score and id | `TieredIndex.search` | `SealedIndex::search` |

## What it leaves out (so far)

- **Writes, builds, merges, deletes, and `checkpoint`.** Not ported yet. They come next, after the design in [`docs/RUST-WRITE-PATH-DESIGN.md`](../docs/RUST-WRITE-PATH-DESIGN.md).
- **The tail.** A directory whose newest valid generation has a tail is refused. In Java, call `sealNow()` before `checkpoint`, with no write in between.
- **The directory lock, in the read path.** Nothing is written or deleted, and `SealedIndex::open` does not take `LOCK` (`DirectoryLock` does, see below). Java deletes the files of older generations at `checkpoint` and `open`, so do not read a directory that another process can write to: an open can then fail on a file that is gone. A host that needs both takes the lock first with `DirectoryLock::try_acquire` ([one process per directory](../docs/SEGMENT-FORMAT.md#one-process-per-directory)).
- Mapped vectors (everything is read into memory), `splitBeam`, `SearchContext`, the id epoch and the replay from a record source, the flat and IVF indexes, and a C interface.

It refuses a few damaged files that the Java reader accepts at load: a row number or an offset in a graph section that is out of range is an error at `open` here, so that a search cannot panic.

## Equal scores

A float sum depends on its order, so each Rust kernel adds in the order of one Java kernel, and the same files give the same ids and the same score bits. The order belongs to the machine and the JVM that would read the files; the files do not record it.

| `SumOrder` | The Java it equals | Default on |
|---|---|---|
| `Lanes8` | JVM, 8 float lanes | x86-64 with AVX2 |
| `Lanes16` | JVM, 16 float lanes (computed with 256-bit registers here) | x86-64 with AVX-512 |
| `Lanes4` | JVM, 4 float lanes | aarch64 |
| `Scalar` | JVM with `-Dai.humem.tiervec.scalar=true`, or without the Vector API module | never |

`SealedIndex::open` and `Segment::load` take the default; `open_with` and `load_with` take an order. A JVM can be set to a narrower species (`-XX:MaxVectorSize`, `-XX:UseAVX`), and then the order has to be named.

Limits of the claim:

- A **native image** adds the lanes with `reduceLanes(ADD)`, in the order of the instruction, so its scores can differ from the JVM and from this crate by rounding. No Rust order is made to equal it.
- On **aarch64** the JVM adds the four lanes of its SQ8 dot with `reduceLanes(ADD)` too, which only steers the walk (the hits are scored again in fp32). The crate adds them in pairs.
- Lane counts other than 4, 8, and 16 (some SVE machines) have no order here.
- Not tested: 16 lanes unless the CI runner has AVX-512, Windows, and macOS.

[#214](https://github.com/humemai/tiervec/pull/214) computes the Java lane sum in the same order in a cheaper form, so it changed no result here.

## Test

`cargo test` runs the tests that need no Java. Among them, every SIMD kernel is compared with its portable form, bit for bit.

## Conformance set

`tests/conformance.rs` reads the golden directories of [`conformance/`](../conformance/README.md) ([docs/CONFORMANCE.md](../docs/CONFORMANCE.md)), which the Java build wrote and keeps in git, so it needs no Java and runs with `cargo test`. It checks the hash of every file, opens a copy of the directory with `SumOrder::Scalar`, and compares every answer with the ids and score bits of Java. A case that Rust cannot pass yet is listed in `conformance/rust-expected-fail.tsv`; the test fails when a case that is not listed fails and when a listed case passes. After a change that makes a case pass, remove its name from the list and run `uv run scripts/parity.py --write` to update [docs/RUST-PARITY.md](../docs/RUST-PARITY.md). The test writes its results to `target/tmp/conformance-results.tsv` (or the path in `TIERVEC_CONFORMANCE_RESULTS`).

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
