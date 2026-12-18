# FFM downcall cost (issue #649)

Part of [#649](https://github.com/humemai/tiervec/issues/649): ArcadeDB (Java 21+) calls the Rust core through its C interface with FFM downcalls only (no upcalls), on HotSpot and on a GraalVM native image. The host does the I/O. This folder holds the first measurement before the API is fixed: the cost of one downcall per search and per rerank batch, against the time of the call itself.

**Status: a laptop smoke, not a timed result.** The runs below were made on the owner's laptop while it was in use (nice 10, 6 GB scope), single run per JVM per repetition, to size the boundary and to find build problems. A timed run on a quiet host replaces them before any number is quoted outside this issue.

## What is measured

| case | what one call does |
|---|---|
| `nanotime_pair` | two `System.nanoTime()` calls back to back: the cost of the clock itself |
| `empty` | an empty C function (`ffm_empty`, returns 0), handle created at run time from a `SymbolLookup` |
| `empty_addr_arg` | the same function through a handle built before run time (at image build time in the native image) that takes the function address as its first argument |
| `empty_critical` | the empty function with `Linker.Option.critical(false)`, handle created at run time |
| `search_flat_sq8` | `tv_flat_search`: a 768-float query segment in, `k = 10` ids and scores out, over 1,000,000 rows held in Rust (`tv_flat_new` cosine, SQ8, default kernel; rows added through `tv_flat_add`) |
| `rerank_100x768` | `ffm_rerank`: one query and 100 vectors of 768 floats in one `MemorySegment`, the best 10 out |
| `rust-inproc` | the same cases called as Rust functions (`rust/src/bin/inproc.rs`), no boundary |

Method:

- Rows and queries come from one generator (splitmix64, floats in [-1, 1)), repeated byte for byte in Java (`java/FfmBench.java`) and Rust (`rust/src/lib.rs`). 64 queries are used in turn.
- Segments (query, batch, ids, scores, out count) are allocated once from one confined `Arena` and reused; the query is copied into its segment before the clock starts. Nothing is allocated in a measured loop. The function addresses and the handles are `static final`.
- Each sample is one `System.nanoTime()` pair around one call, except the three `empty` cases, where a sample is a batch of 1000 calls divided by 1000 (the clock costs more than the call). Warm-up: 100 batches for `empty`, 30 searches, 2000 reranks. Measured: 2000 batches, 300 searches, 20000 reranks. Reported: median and p99 over the samples of a run.
- `rerank_100x768` is a **stand-in**: the C interface has no rerank function yet, so the shim library (`rust/src/lib.rs`) has a scalar dot product and a top-10 selection. It sizes the boundary for a batch of that shape; its own time is a placeholder for the real kernel. `ffm_rerank` returns -1 (and writes nothing) when `dim` is not a multiple of 8 or `k` is 0; the measured runs used `dim` 768 and `k` 10, so they are not affected.
- `search_flat_sq8` is the existing flat index with the default `TV_SQ8_F8X4` kernel, one thread, rerank factor 5. The Rust in-process search is `FlatIndex::search` (what `tv_flat_search` calls).
- Rust: `rust/` builds the shim (`libffmshim.so`) and `inproc`; the library under test is `libtiervec_c.so` built from `rust/c` in release mode.
- Native image: GraalVM CE 25.4.4.1.1 (from the official release, checksum checked), `-H:+UnlockExperimentalVMOptions -H:+ForeignAPISupport --enable-native-access=ALL-UNNAMED -O2`, the downcall shapes registered in `java/META-INF/native-image/.../reachability-metadata.json`, and `--initialize-at-build-time=FfmBench$Late` (the class that holds the address-taking handles). The native library is loaded with `dlopen` at run time (`SymbolLookup.libraryLookup`); linking it beside the binary is not tested here.
- Before `run.sh`, stage the Rust artifacts (the script builds and copies none of them):

```
cargo build --release -p tiervec-c --manifest-path rust/Cargo.toml        # rust/target/release/libtiervec_c.so
cargo build --release --manifest-path bench/ffm-downcall/rust/Cargo.toml   # bench/ffm-downcall/rust/target/release/{libffmshim.so,inproc}
mkdir -p WORKDIR/lib
cp rust/target/release/libtiervec_c.so bench/ffm-downcall/rust/target/release/{libffmshim.so,inproc} WORKDIR/lib/
```

- `run.sh WORKDIR` does the whole run (javac, native-image, 3 repetitions each of Corretto, native image and Rust, one of the Ubuntu JDK); `summarize.py` makes the tables from the raw files. Raw output is in `results/laptop-smoke-20261217/raw/` (one `.jsonl` per run, `.err` for build time and the log, `env.txt`).

Which run used what:

| harness label | runtime |
|---|---|
| `corretto-25-hotspot` | Amazon Corretto 25.0.5.1.2 (the JDK of the arcadedb-python bundle), HotSpot JIT, `-Xmx512m`, 3 runs |
| `ubuntu-openjdk-25-hotspot` | Ubuntu OpenJDK 25.0.5.1, HotSpot JIT, `-Xmx512m`, 1 run |
| `graalvm-ce-25.4.4.1.1-native-image` | native image built by GraalVM CE 25.4.4.1.1 (serial GC), 3 runs |
| `rust-inproc` | Rust 1.100.1 release build, 3 runs |

Host: Intel Core Ultra X9 388H, Linux 7.0.0-48-generic (Ubuntu), 2026-12-17; the laptop was in use, turbo state not controlled. See `raw/env.txt`.

## Results (laptop smoke, generated by `summarize.py`)

All figures are per call. "median per run" lists the median of each repetition; "worst p99" is the largest p99 of the repetitions.

| harness | case | runs | median per run | median of runs | worst p99 |
|---|---|---|---|---|---|
| corretto-25-hotspot | nanotime_pair | 3 | 29.0 ns, 29.0 ns, 29.0 ns | 29.0 ns | 67.0 ns |
| ubuntu-openjdk-25-hotspot | nanotime_pair | 1 | 29.0 ns | 29.0 ns | 66.0 ns |
| graalvm-ce-25.4.4.1.1-native-image | nanotime_pair | 3 | 29.0 ns, 29.0 ns, 28.0 ns | 29.0 ns | 31.0 ns |
| corretto-25-hotspot | empty | 3 | 13.2 ns, 13.2 ns, 13.2 ns | 13.2 ns | 19.2 ns |
| ubuntu-openjdk-25-hotspot | empty | 1 | 9.9 ns | 9.9 ns | 19.1 ns |
| graalvm-ce-25.4.4.1.1-native-image | empty | 3 | 2.37 us, 2.37 us, 2.38 us | 2.37 us | 2.87 us |
| rust-inproc | empty | 3 | 1.1 ns, 1.1 ns, 1.1 ns | 1.1 ns | 1.3 ns |
| corretto-25-hotspot | empty_addr_arg | 3 | 10.8 ns, 10.8 ns, 10.8 ns | 10.8 ns | 40.8 ns |
| ubuntu-openjdk-25-hotspot | empty_addr_arg | 1 | 10.8 ns | 10.8 ns | 41.4 ns |
| graalvm-ce-25.4.4.1.1-native-image | empty_addr_arg | 3 | 15.1 ns, 12.6 ns, 17.0 ns | 15.1 ns | 19.9 ns |
| corretto-25-hotspot | empty_critical | 3 | 87.4 ns, 87.4 ns, 87.4 ns | 87.4 ns | 129.9 ns |
| ubuntu-openjdk-25-hotspot | empty_critical | 1 | 86.4 ns | 86.4 ns | 125.7 ns |
| graalvm-ce-25.4.4.1.1-native-image | empty_critical | 3 | 2.36 us, 2.36 us, 2.37 us | 2.36 us | 2.84 us |
| corretto-25-hotspot | search_flat_sq8 | 3 | 390.54 ms, 386.46 ms, 389.00 ms | 389.00 ms | 406.12 ms |
| ubuntu-openjdk-25-hotspot | search_flat_sq8 | 1 | 388.35 ms | 388.35 ms | 390.43 ms |
| graalvm-ce-25.4.4.1.1-native-image | search_flat_sq8 | 3 | 389.42 ms, 386.06 ms, 387.44 ms | 387.44 ms | 391.70 ms |
| rust-inproc | search_flat_sq8 | 3 | 388.26 ms, 385.72 ms, 385.20 ms | 385.72 ms | 413.41 ms |
| corretto-25-hotspot | rerank_100x768 | 3 | 9.45 us, 9.55 us, 9.51 us | 9.51 us | 11.62 us |
| ubuntu-openjdk-25-hotspot | rerank_100x768 | 1 | 9.54 us | 9.54 us | 11.59 us |
| graalvm-ce-25.4.4.1.1-native-image | rerank_100x768 | 3 | 9.43 us, 9.53 us, 9.43 us | 9.43 us | 10.07 us |
| rust-inproc | rerank_100x768 | 3 | 9.35 us, 9.34 us, 9.37 us | 9.35 us | 15.85 us |

| harness | case | median of runs | in-process Rust | difference | share of the call |
|---|---|---|---|---|---|
| corretto-25-hotspot | empty | 13.2 ns | 1.1 ns | 12.1 ns | 91.6667 % |
| ubuntu-openjdk-25-hotspot | empty | 9.9 ns | 1.1 ns | 8.8 ns | 88.8889 % |
| graalvm-ce-25.4.4.1.1-native-image | empty | 2.37 us | 1.1 ns | 2.37 us | 99.9536 % |
| corretto-25-hotspot | search_flat_sq8 | 389.00 ms | 385.72 ms | 3.28 ms | 0.8445 % |
| ubuntu-openjdk-25-hotspot | search_flat_sq8 | 388.35 ms | 385.72 ms | 2.64 ms | 0.6788 % |
| graalvm-ce-25.4.4.1.1-native-image | search_flat_sq8 | 387.44 ms | 385.72 ms | 1.73 ms | 0.4453 % |
| corretto-25-hotspot | rerank_100x768 | 9.51 us | 9.35 us | 160.0 ns | 1.6817 % |
| ubuntu-openjdk-25-hotspot | rerank_100x768 | 9.54 us | 9.35 us | 182.0 ns | 1.9086 % |
| graalvm-ce-25.4.4.1.1-native-image | rerank_100x768 | 9.43 us | 9.35 us | 80.0 ns | 0.8480 % |

## Reading

- On HotSpot an empty downcall costs about 10 to 13 ns, and the call cost of a 768-float search or a 100-vector batch is 0.7 to 1.9 percent of the call (0.4 to 0.8 percent in the native image), within the spread of the runs (the Rust in-process search and the downcall search differ by less than their own run-to-run spread). The boundary is not the problem there.
- In the native image, a handle created at run time (`SymbolLookup` then `downcallHandle(address, ...)`, the usual way) costs about 2.4 us per call, whether `critical` or not. A handle built when the image is built, with the address passed as an argument, costs about 15 ns, like HotSpot. The cause of the 2.4 us was not isolated (the `USE_SPEC` property made no difference). That is 0.0006 percent of a 1M-row flat search but about 25 percent of a 100-vector rerank (9.4 us), so the rule for the adapter is: build handles at image build time and pass addresses.
- `empty_critical` on HotSpot is a noisy side case here (6.7 to 87 ns over builds of the harness); it does not decide anything.
- Not part of the cases: building the 1M-row index through 1M `tv_flat_add` calls took 7.4 s on HotSpot and 40 s in the native image (see the `.err` files); the extra time is in the add loop (row generation plus the call) and was not separated.
- `search_flat_sq8` takes about 390 ms for 1M rows of 768 floats on one thread of this laptop (the exact scan; an IVF or graph search is far faster). The 1M-row figure is a flat scan, not the graph search ArcadeDB will use; the downcall cost does not depend on it.
