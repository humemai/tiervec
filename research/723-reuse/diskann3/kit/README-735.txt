Kit tv-search-20261219a (humemai/tiervec#735): does tiervec's SQLite adapter keep a search p99 of 100 ms and no operation above 1 second in the mix of mostly searches, at 200 operations per second, 100,000 vectors of 768 floats, recall@10 at least 0.95?

Two kit folders, one per build, the same claims in both:
  tv-search-20261219a-A   A = origin/main (rust/src/sqlite.rs of origin/main)
  tv-search-20261219a-B   B = the branch fix/sqlite-search-tail (the same sources, except rust/src/sqlite.rs); B also has the claim cache-tests
The harness, the data, the stream (seed 1), the limits, the recall target (0.95), the page cache rule and the physical-core rule are those of kit c of #723 (README of
research/723-reuse/diskann3). Only the tiervec arm runs: `tvt` (maintenance on its own thread and connection, each publish under the write gate; this is
the arm of the table in #723). `tv` (maintenance inline) is in the smoke only. The kit changes nothing else of kit c: the arm tvt of A is the arm tvt of kit c.

What B changes (the fix, see the PR): a search no longer reads the whole tail from the host table, decodes it and builds a flat index, and no longer reads the
marks that hide rows of the segments, at every search. It keeps them, with the tag of the snapshot they were read in (the manifest's instance and stamp, and the
schema cookie). Every change of the host table, every add and delete, and every publish of a seal or a merge gives the manifest a new random stamp in the same
transaction, so a rollback takes the stamp back with the change. The tail is kept only while it holds at most tail_limit rows.

Claims (claims.tsv has cpu, memory, disk, hours; "after" lists what must have finished). Queue order: build, smoke, cache-tests (B only), the four truth-* and four
truth-max-*, then the timed claims one after another (each needs 3 physical P cores; both kits share one lock folder, so a claim of A and a claim of B never
share a core):
  build                      cargo build of the program from src.tar (cargo --locked)
  smoke                      tv and tvt, cosine and L2, 3,000 rows: check_smoke.py fails unless every option has scored rows (sweep, 10 checkpoints, all four operation
                             kinds, no deleted row returned, recall >= 0.80 against its own distance)
  cache-tests (B)            the tests of rust/tests/sqlite_search_cache.rs, release build on the sources of the kit
  truth-<mix>-100k-<metric>, truth-max-<mix>-100k-<metric>   exact answers (once per kit)
  tvt-<mix>-100k-<metric>    the paced stream: mix read (80% search, 625,000 operations) or write (11% search, 150,000), metric cos or l2
  max-tvt-<mix>-100k-<metric>  the same stream unpaced, 20,000 operations: the rate it sustains (achieved_ops_s)
  summary                    analyze.py tables of the kit
Three runs of one claim are three queueings of the same name, one after another (they share a work folder, never side by side).

Reading the result: result.jsonl has, per claim, search.sched_p99_us (time counted from the moment the operation was due), search.sched_max_us and
add/update/delete.sched_max_us (the slowest operation of any kind), over_1s, checkpoints[].recall, bg.holds and the hold times of the publishes, and
mem_end (tiervec_heap_bytes). The goal: search p99 at most 100,000 us, no operation above 1,000,000 us, lowest checkpoint recall at least 0.95, in three of
three runs, for tvt-read and tvt-write, cosine and L2 (L2 recall is the question of #736: B changes nothing in the choice of the search effort).
