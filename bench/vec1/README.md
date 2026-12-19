# tiervec against SQLite vec1

The harness of [#502](https://github.com/humemai/tiervec/issues/502): tiervec's SQLite adapter and SQLite's `vec1` extension on one SQLite build, one data set, one machine. How `vec1` works inside is in [docs/VEC1-INTERNALS.md](../../docs/VEC1-INTERNALS.md). This folder holds the code and the way to run it; the numbers of a run go to `results/502/` when it has run.

## What runs

One process is one cell (an arm on a data set and size, load to sweep), so the peak resident memory of a cell is its own.

| arm | what it is |
|---|---|
| `vec1-opq` | `CREATE VIRTUAL TABLE v USING vec1(vector)`, trained with `{nbucket: round(sqrt(N)), codesize: 64 (1536 dimensions) or 48 (768), quantizer: "opq"}` on `100 * nbucket` rows (in practice every `stride`th row, `stride = max(1, N / (100 * nbucket))`, so 33,333 rows at N = 100,000 and all 20,000 at smoke), `rebuild`, queried as `SELECT rowid FROM v(:q, '{K:100, nprobe:P}') ORDER BY vec1_l2_distance(:q, vector) LIMIT 10` (the rerank of the vec1 manual; `vec1_cos_distance` replaces `vec1_l2_distance` on wiki, whose metric is cosine, and `vec1_l2_distance` stays on Caselaw) |
| `vec1-ivf` | the same, with `codesize: 0, quantizer: "none"`: IVF over full vectors, exact distances, no rerank (`K:10`) |
| `tv-over` | a plain table `base(id INTEGER PRIMARY KEY, v BLOB)` and `SqliteIndex::create_over` (`graph.sq8`): the segment holds links and SQ8 codes, a search walks on the codes and rescores from the host column |
| `tv-codes` | the same with `graph.sq8Only`: codes only, no rescore |

The vector is stored once in the host table in the tiervec arms and once in `vec1`'s own table in the `vec1` arms, so the database file of each arm is the whole cost of holding the data and its index. Both are opened with `journal_mode=WAL`, `synchronous=NORMAL`, the same `cache_size` (256 MiB by default), `mmap_size=0`, and one SQLite: the one that rusqlite 0.44 bundles (3.55.0), with `vec1.c` of the same release compiled into the binary (`vec1/PIN`, checked by `build.rs`).

Data sets (the vectors of `mmdb-data/vectors`, as in the release gates of #321):

| label | rows used | dimensions | metric | truth |
|---|---|---|---|---|
| `caselaw` | first 100,000 and 1,000,000 of the Caselaw vectors | 1536 | squared L2 | exact, by `truth`; checked against the published `caselaw_gt_100K.bin` and `caselaw_gt_1M.bin` |
| `wiki` | first 100,000 and 1,000,000 of the Wikipedia Cohere vectors | 768 | cosine | exact, by `truth` (`vec1` has no inner product: the published truth is for inner product and does not apply) |

The first 1,000 queries of the query file are used.

## What is measured

Per cell: load time (rows into the table, one transaction per 5,000), build time (`vec1_train` plus `rebuild`, or `create_over` plus seal), the database file size after a WAL checkpoint, the peak resident set of load and build, the resident set after a restart (a new connection and the first query), the peak during the query sweep, and for each search setting the recall at 10 against the exact truth with p50, p99 and mean latency of one query thread (`nprobe` for `vec1`, the beam `ef` for tiervec, after 100 untimed queries). `analyze.py` turns the result lines into tables and picks the setting of least p50 that reaches a recall of 0.95 and of 0.99.

## Run

```
cargo build --release --locked          # in this folder
H2H_BIN=target/release/vec1-head-to-head H2H_DATA=<vectors> H2H_WORK=<scratch> H2H_OUT=<results> bash cell.sh truth caselaw smoke
... bash cell.sh arm caselaw smoke 1 tv-over
uv run python -I analyze.py <results>
```

`cell.sh` documents its arguments. The size `smoke` is 20,000 rows and 50 queries. The cells of the study are queued from a kit that archives this folder and `rust/` at one commit, with the order of arms rotated per run.

## Store-once kit (warm and cold)

The question of the second kit: is tiervec still fast when the database holds the only full copy of the vectors? It adds the arm `tv-own` (`SqliteIndex::create`: the index keeps its own copy of every vector, the arm to set `tv-over` against) and splits a cell into two steps that the kit interleaves in rounds:

```
bash cell.sh build wiki 100k tv-own                 # load and build, keep the database in $H2H_WORK/cells/wiki-100k-tv-own
bash cell.sh search wiki 100k 1 tv-own warm         # round 1, the file read through first: every page cached
bash cell.sh search wiki 100k 1 tv-own cold         # round 1, before every query the file's pages and SQLite's cache are dropped
bash cell.sh evict wiki 100k tv-own                 # untimed, between arms
uv run python -I analyze_store_once.py <results>    # latency at equal recall, per round and paired, and the cache state proof
```

Cold needs no root: `fsync` and `posix_fadvise(DONTNEED)` on the database file, `PRAGMA shrink_memory` on the connection, before each query and untimed. The proof is `io_read_bytes` of every grid point (`read_bytes` of `/proc/self/io`, what the block layer fetched); a cold sweep that read 0 bytes exits 2. The kit that queues it (README, rounds, decision rule) is `tiervec-store-once-20261218`.

## Churn study (#632, #640)

Two more subcommands of the same binary serve the timed churn study of [research/632-churn](../../research/632-churn/README.md):

```
vec1-head-to-head write-runbook --out FILE --rows N --dim 768 --mix read|write --seed 1 --turnover 0.1 (--pool DIR | --latent 48)
vec1-head-to-head churn --arm tv-sqlite --runbook FILE --runbook-sha256 HEX --work DIR --out DIR --rate 200 --window-ops 40000 --score-queries 200 --threads 6
```

`write-runbook` is the generator of the removed Java `Runbook` (Java's `SplittableRandom`, fdlibm `log` and `cos`, format 2), and writes the same bytes as it: `cargo test` pins one file written by the Java program, and the kit's `PREREG.md` lists the larger comparisons. `churn` replays a runbook into `SqliteIndex::create_over` on a plain table (store-once) with the timing rules of `churn_sqlite.py` (the load unpaced and not measured, operation i of the window at start + i / rate, latency from the scheduled start, one autocommit statement per write, `maintain` after each write operation (`--maintain thread` runs it on its own thread and connection instead, so a build of seconds is in no operation's latency, #632), recall at 10 against exact search after the window) and prints the same `ARM`, `LOAD`, `RUNG` and `SUMMARY` lines, so `summarize.py` reads it beside the Python arms. The search beam is the library default (`ef` 200, compact `ef` 70), and `--ef` and `--compact-ef` change it for a calibration, not for the study.
