# Adding a library

A library is a folder under `adapters/` and one line in `kit/settings.tsv`.

## The adapter

The adapter is a shared library that exports the C functions of `include/bakeoff.h`, where every rule is written down. The driver loads it with `dlopen`; the adapter never sees the stream, the answers, or the clock.

| Function | What it does |
| --- | --- |
| `bk_capabilities` | A JSON text: name, version, license, vector forms, what the library can do |
| `bk_open`, `bk_close` | An empty index with a JSON parameter text |
| `bk_build` | Load the first rows |
| `bk_add`, `bk_update`, `bk_remove` | One change |
| `bk_search` | The ids and distances of the nearest rows |
| `bk_maintain` | One slice of clean-up work, if the library needs calls |
| `bk_save`, `bk_load`, `bk_stats` | Persistence and counters |

`driver/tests/fake_adapter.c` is a small complete example, `adapters/hnswlib` a real one in C++, and `adapters/rust-shim` helps in Rust.

## The folder

- C or C++: a `Makefile` that writes `build/libbk_<name>.so`, and, if needed, `fetch.sh` and `build-deps.sh`, which put the library's sources under `<NAME>_ROOT` (or `<NAME>_DIR`) at the commit in `PIN`.
- Rust: a crate that builds `libbk_<name>.so`.
- Optional `conformance.json`: parameters for the conformance check.

## Check it

```sh
cd driver && cargo build --release
./target/release/streaming-bench conformance --adapter /path/to/libbk_name.so --work /path/to/scratch
```

Then add the line to `kit/settings.tsv` with the library's own default values and their source, and run `bash kit/sums.sh`. The kit builds the pinned `COMMIT`, which does not have your adapter yet, so point it at your checkout: set `KIT_SRC=<checkout>`, run `OUT=build` and `OUT=data`, then `OUT=smoke`. A library whose effort is not a search beam width needs its own `grid=` flag.
