# A merge that keeps the graph, in the SQLite adapter

A merge of the SQLite adapter can copy the graph of the largest segment, take the hidden rows out, and insert the rows of the other segments, instead of building a graph from all rows (`Config::merge_mode` `Insert`, off by default). This folder compares the two ([#773](https://github.com/humemai/tiervec/issues/773)).

**Result: a merge that keeps the graph needs 0.19 times the distance calculations, and after 12 large merges the recall is that of new builds within 0.005.** It does not lower the peak memory.

| | merge | distance calculations | memory added at the peak | written | lowest recall@10 at beam 100 |
|---|---|---:|---:|---:|---:|
| 8-bit codes, vectors in the host table | builds anew | 371 M | 206 MB | 178 MB | 0.9685 |
| 8-bit codes, vectors in the host table | keeps the graph | 69 M | 238 MB | 188 MB | 0.9665 |
| 4-bit codes, vectors in the index | builds anew | 371 M | 754 MB | 1554 MB | 0.9635 |
| 4-bit codes, vectors in the index | keeps the graph | 69 M | 790 MB | 1564 MB | 0.9645 |

Means over the 36 large merges of three seeds; the recall is the lowest of any seed at any of the 12 checkpoints. At equal effort (beam 100 and 400) the recall of a seed, averaged over its 12 checkpoints, differs from that of new builds by -0.0045 to +0.0008. No live row was unreachable in the graph at any checkpoint.

## What was run

- 100,000 rows of the Wikipedia embeddings of Cohere (768 dimensions, cosine), then adds, updates, and deletes, until 12 merges had taken the largest segment (180,000 changes); 200 queries against an exact scan after each.
- Two forms: 8-bit codes over a host table, and 4-bit codes in an index that holds its own vectors, which is why its images and what it writes are larger. The two forms are not to be compared with each other.
- Seeds 1, 2, and 3. The limit on the changes that a kept graph may collect was off in these runs (`run.sh` passes `inf`; the default of the adapter is 1.0 times the rows of the graph). `limit0.5` is one seed with that limit at 0.5; above it, the merge builds anew.
- The program is `rust/examples/insert_merge.rs`, started by `run.sh` on a laptop in normal use, up to three at a time. Counts, bytes, and recall do not depend on that; the CPU seconds in the raw files do, so they are not a result.

The raw files are in `raw/`, and `summarize.py raw` prints every table (`tables.md`).

## Limits

- 12 merges at 100,000 rows. The bake-off ([#752](https://github.com/humemai/tiervec/issues/752)) runs the same kind of merge in the core at 1,000,000 rows.
- A merge still writes the whole segment and still reads every row once to measure the search effort.
- The copy of the graph is held beside the old segment. The build from codes alone ([#642](https://github.com/humemai/tiervec/issues/642)) is what lowers the peak.
- An index with its own vectors and `graph.fp16` takes the copied rows from the fp16 copy; this is not measured here.
