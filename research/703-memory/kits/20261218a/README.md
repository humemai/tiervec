# tiervec-memory-20261218a (humemai/tiervec#703)

Does a seal keep memory that it should give back, and how much does the peak of a 1M-row build fall with the changes of the peak branch? Three builds of tiervec, each on 1,000,000 generated unit vectors of 768 floats, `Config::defaults()` with 4 build threads, a checkpoint of the empty tier (the segments of a seal are files), rows added one after another, one `seal_now`, settled with `await_idle`: the setting of the arm of the kit `tiervec-compare-628-20261218a` (claim `d768-1m-r1`: peak 12.1 GiB, 6.09 GiB after the build).

Builds: `before` is main before #717 (`d25cc967`), `with717` is main with it (`17d9bf4a`), `new` is the branch of the peak (rows of a seal read where they lie in the frozen tail; the chunks of a tail stop doubling at 16 MiB of vectors). The program is `rust/examples/mem703.rs`; it prints one `MEM703` line: `peakAnonMiB` (largest `RssAnon`, sampled every 20 ms), `settledAnonMiB`, `peakLiveMiB` and `settledLiveMiB` (bytes allocated and not freed, by a counting allocator), `settledFreeMiB` (bytes that glibc keeps free in its arenas, `mallinfo2`), `buildSeconds`.

Cut with `bash research/703-memory/make_kit.sh 20261218a d25cc967 17d9bf4a <head of the peak branch> <folder>`.

Untimed: nothing here is a timing claim (build seconds are read as a size, not as a result). Run as `OUT=<claim> bash ./run_ab.sh` in this folder, in this order:

| out | cpu | memory_gb | est. hours | after | where the estimate comes from |
|---|---|---|---|---|---|
| `build` | 4 | 6 | 0.1 | none | three `cargo build --release --example mem703` of the crate; the claim `build` of `tiervec-churn-20261218b` had 4 cores and 5 GB for the same crate |
| `smoke` | 4 | 6 | 0.1 | `build` | 20,000 rows each: 8 s of build per arm on the laptop, with a segment file of 60 MB |
| `mem-1m-r1` | 6 | 24 | 1.0 | `smoke` | memory: the arm of #628 peaked at 12.1 GiB, 1M x 768 is 2.9 GiB of vectors, `before` is the largest build; with `RssAnon` plus the page cache of the segment file (3 GB) it stays below 24 GB. Time: that claim settled in 284 s with 4 build threads; three builds, each with its own start-up, 0.3 h; the estimate is 1 h |
| `mem-1m-r2`, `mem-1m-r3` | as `r1` | as `r1` | as `r1` | `r1` | only when the three builds differ by less than the spread of `r1`, or the order may matter (the order of the builds is rotated by the run number) |
| `summary` | 1 | 1 | 0.01 | the memory claims | `summary.tsv` from the `MEM703` lines |

The estimates are not measurements: the Worker's own timing replaces them after the first claim of each kind.

## Output

`$OUT/<build>.txt` (the `MEM703` line), `$OUT/<build>.err` (the log of the program), `$OUT/order.txt`. `summary.tsv` in the folder.
