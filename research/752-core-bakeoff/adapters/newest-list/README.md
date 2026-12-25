# newest-list: a list of the newest rows in front of another adapter

A database wants a write to return at once. A library that links every row into its graph inside `bk_add` does not do that by itself, and
tiervec does (its tail). `newest-list` adds that part in front of any adapter of this bake-off, once, so that the library driver and the
database test use it as one more engine. It exports the functions of [../../include/bakeoff.h](../../include/bakeoff.h) and loads the inner
adapter's `.so` with the driver's own loader (`../../src/ffi.rs`).

## Which libraries need it

| library | a new row | `bk_remove` of a row in the library (the writer pays it) | search beside a write |
|---|---|---|---|
| FAISS `hnswflat`, `hnswsq`, `hnswrabitq` | linked into the graph | a mark; the graph is rebuilt in `bk_maintain` at 10 % dead | no: a search waits for a running move |
| FAISS `ivf*` | put into its list | removed from the inverted list at once (`ivfpqfs`, `ivfrabitqfs` scan every list) | no |
| diskann3-store | linked into the graph | a graph repair, in place; the slot returns after `bk_maintain` | yes |
| VSAG | linked into the graph | a mark; `bk_maintain` force removes | yes |
| RaBitQ-Library | linked into the graph | a mark; `bk_maintain` rebuilds at 10 % dead | no |

Qdrant has a segment without a graph for new points, and tiervec has its tail: neither is wrapped.

## What it does

- `bk_add` writes the row into the list (exact float32) and returns. It does not wait for a running move.
- `bk_update` (when the inner library has one) and `bk_remove` wait for a running move, at most one row. A delete removes the row from the
  list or calls the inner `bk_remove`; an update of a row in the library puts the new vector into the list and then removes the old one. So the
  library never holds a deleted or replaced row. Beside an update a search can miss the row being replaced, as between a `bk_remove` and a
  `bk_add`. When the inner library has no update, the wrapper has none either.
- `bk_search` scans the list, then asks the inner library for `k`, drops the ids the list holds, and returns the `k` nearest of both.
- A row is moved by `bk_maintain`, the oldest first, one row for each hold of the writers' lock, until `list_keep` rows are left (default 0).
  It stays in the list until the inner `bk_add` has returned, so a search during a move finds it, once.
- The limit: the list holds at most `list_limit` rows (default 500, as tiervec's `tailLimit`). A writer that needs a slot and finds none moves
  the oldest row itself, ONE row, and then takes the slot.
- A move that the library refuses (full, or an error) leaves the row in the list and no copy in the library; the write that needed the slot
  gets the error. A full library first gets its own `bk_maintain`, which is where deleted slots come back. `bk_maintain` leaves half of its
  budget to the library's maintenance.
- A redo log of the library (`log: true` of diskann3-store) is refused: after a reopen it would run ahead of the list.
- Owner tags need not survive save and load ([bakeoff.h](../../include/bakeoff.h)). The list keeps those of its own rows, and the rows that
  are in the library have what the library kept: FAISS keeps none, with or without the list.
- Save writes a directory: `inner` (the inner library's save) and `list` (the rows in the list, and which ids and tags the library holds).
- No threads of its own. Moves run on the caller's `bk_maintain` thread (or the writer's), so their CPU is in the process's counters.

**The merge compares two kinds of distance**: exact float32 distances of the list with the inner library's own distances (8-bit codes for
diskann3-store and `hnswsq`), as tiervec's list does. The stats say so (`merge`), with `list_rows`, `list_bytes`, `list_moved_by_maintain`,
`list_moved_by_writer`, `results_from_list` and `results_from_inner`. The test `recall_with_a_full_list_and_an_empty_one` measures recall on
real vectors with 500 rows in the list and with the same rows moved into the library.

What that test showed (20,000 wiki vectors built, 500 added, 1,000 queries, cosine, efforts 16 to 128): recall over all rows with a full list
is within 0.006 of the empty one for both libraries. For the 500 new rows themselves it differs. FAISS `hnswsq` returns distances that match the
exact ones (mean error 0.00001), and its new rows are found at least as often from the list. diskann3-store returns cosine distances that are
too low on average (mean -0.0016, root mean square 0.0024), so its rows go before the list's: at effort 48 and 128, 0.88 of the new rows in
the true top 10 are returned with a full list, against 0.99 to 1.00 once they are in the library. Anything that scores the newest rows alone
sees this.

## Threads: what it assumes of the inner adapter

Only what the inner capabilities say. All inner writes (`bk_add`, `bk_remove`) run one at a time under one lock. Without
`search_beside_write` a search takes that lock too; with it the inner search runs outside, and the wrapper claims the same capability. The
inner `bk_maintain` runs outside the lock only with `maintain_concurrent`. The wrapper itself is always `maintain_concurrent`.

## Use

The inner adapter is named by a file beside the wrapper: `<wrapper>.so.inner`. `bk_capabilities` takes no argument, so there is one wrapper
file for each inner library:

```bash
cargo build --release --locked                                    # for diskann3-store
cargo build --release --locked --features filtered,by-source      # for FAISS
bash wrap.sh target/release/libbk_newest_list.so ../faiss/build/libbk_faiss.so /some/dir/libbk_faiss_list.so
```

The features must match the functions the inner adapter exports (an exported symbol cannot depend on a file); a mismatch is written to
stderr when the library is loaded. Params: `list_limit`, `list_keep`; all other keys go to the inner adapter. `effort` reaches it as a whole number.

`test.sh` builds everything and runs the tests of this folder and the driver's conformance checks over FAISS and diskann3-store inside.
