# The graph build

The graph that a seal or a merge builds, as a specification: what a second implementation has to do to build the graph that the Java build builds ([`GraphIndex`](../java/src/main/java/ai/humem/tiervec/GraphIndex.java) and `TieredIndex.build`). The file that results is described in [SEGMENT-FORMAT.md](SEGMENT-FORMAT.md). The Rust build ([`rust/src/build.rs`](../rust/src/build.rs)) was written from this page, and the points that the page did not settle before ([#431](https://github.com/humemai/tiervec/issues/431)) were read in the Java source and are written here.

## What is deterministic

A build with one thread is a function of its input: the rows in the order in which they are added (id and vector), the parameters, and the order in which the float kernels add. Two implementations that follow this page give the same arrays, so the same segment file, byte for byte. The conformance set checks that in CI ([CONFORMANCE.md](CONFORMANCE.md#graphs-that-no-build-reproduces)).

A build with more than one thread is not: `buildThreads` threads each insert a range of the rows into one graph at the same time, and which row sees which links depends on the schedule. Java uses `min(buildThreads, rows / 256 + 1)` threads, so a build of fewer than 256 rows is sequential whatever the setting. Only recall and structure can be checked for a graph of several threads.

## Input

- `dim`, `metric` and the parameters `M`, `efConstruction`, `alpha`, `seed`, `sq8` ([DESIGN.md](DESIGN.md#graph-index), and the `GraphIndex.Params` defaults in [Config](DESIGN.md)). `outsideDraws` is 0 (off) in this page; the outside slot is not specified here yet.
- The rows, in the order of the build. A seal takes the live rows of the frozen tail in the order of their versions, which is the order in which they arrived. A merge takes the live rows of its inputs in the order that `TieredIndex.merge` gives. Each id occurs once.
- The float kernels `dot` and `l2` (squared) in the summation order of the process (the scalar twins, or the lanes of the JVM: [DESIGN.md](DESIGN.md)). The build and the search of one segment use the same order. The files of the conformance set are built with the scalar twins.

## Row form

A row is stored once, in the form the graph uses.

- Under cosine the vector is normalized: the sum of `v[i] * v[i]` in `double`, `inv = (float) (1.0 / sqrt(sum))`, every component multiplied by `inv` in `float`; a vector of norm 0 stays as it is. The tail has normalized the vector already, so a sealed row is normalized twice, and the file holds the result of the second normalization. A reader that compares the vectors of a file with the vectors it fed in has to apply both.
- With `sq8` the row also gets its codes and three numbers (`quantize`): `lo` and `hi`, the smallest and the largest component; `delta = (hi - lo) / 255f`, or `1f` when that is not above 0; `base = lo + 128f * delta`; each code is `round((x - lo) / delta)` clamped to 0 to 255, minus 128, stored as a signed byte, where `round` is `Math.round(float)` (halves go up); `norm` is the `float` of the `double` sum of `xr * xr` with `xr = base + delta * (code - 128)` in `float`. The numbers go into the three arrays of the file in the order `base`, `delta`, `norm`.

## Level of a row

The `n`-th row added, counting from 0, gets the level that a hash of the seed and `n` gives:

1. `z = seed + n * 0x9E3779B97F4A7C15`, in 64-bit wrap-around arithmetic.
2. `z = (z ^ (z >>> 30)) * 0xBF58476D1CE4E5B9`, `z = (z ^ (z >>> 27)) * 0x94D049BB133111EB`, `z = z ^ (z >>> 31)`, with unsigned shifts.
3. `u = ((z >>> 11) + 1) * 2^-53`, a double in (0, 1].
4. `level = min(15, (int) (-ln(u) * mL))` with `mL = 1 / ln(max(2, M))`.

The natural logarithm is the one place where two math libraries can differ by a unit in the last place. The conformance set found no case where they differ (the Java and Rust builds agree on every level of every segment of the set).

## Insert

Row `o` with level `L` is inserted into a graph that holds rows `0 .. o - 1`. A graph keeps, per row and per layer `0 .. level`, an ordered list of neighbor rows, and for layer 0 a count of how many lists hold the row (`indeg`).

1. The first row has no links. It becomes the entry point with its level.
2. Otherwise, `cur` is the entry point and `curD` its distance to the new row. For each layer from the level of the entry point down to `L + 1`, `cur = greedy(cur, curD, layer)`; `curD` is not updated between layers.
3. For each layer `l` from `min(L, level of the entry point)` down to 0: take the distance `d0` from the new row to `cur`, run `beam(cur, d0, efConstruction, l)`, drop the new row itself from the result (it is not in the graph yet, so this removes nothing here), which leaves the candidates in ascending order of distance; if there is a candidate, the nearest becomes `cur` for the next layer; `select(candidates, M, fill = false)` gives the neighbors of the new row at layer `l`. At layer 0 the first 8 candidates are remembered as `first0`.
4. The lists of the new row are set, layer 0 with its `indeg` update (below).
5. For each layer `l` from 0 up, and for each neighbor `x` of the new row at that layer, in the order of the list: `addReverse(x, l, o)`.
6. If no layer 0 list holds the new row (`indeg` is 0), the first row of `first0` gets a forced link to it (`forceInto`).
7. If `L` is above the level of the entry point, the new row is the entry point.

**greedy(cur, curD, layer).** Repeat until a pass moves nothing: walk the list of `cur` at `layer` as it was at the start of the pass; for each neighbor, compute its distance to the query; when it is strictly less than `curD`, remember it and set `curD`, and go on with the same list. At the end of the pass `cur` is the last row remembered. A pass compares with the `curD` that earlier neighbors of the same pass have lowered.

**beam(entry, entryD, ef, layer).** The beam search of one layer. Two heaps of (distance, row) with the order of equal keys of the heap that is described below: `cand`, a min-heap on distance, and `res`, a max-heap on distance (keys negated). Both hold the entry point. While `cand` is not empty: pop the nearest `c`; stop when `res` holds `ef` rows and the distance of `c` is above the worst distance in `res`; for each neighbor `x` of `c` at `layer` that has not been seen: compute the distance `d`; when `res` holds fewer than `ef` rows or `d` is below the worst, push `x` to both heaps, and when `res` is above `ef` rows pop its worst. The result is `res` in ascending order of distance: pop the worst until empty and fill the output from the back.

**The heap.** A binary heap in an array. Push puts the key at the end and moves it up while the parent key is strictly greater (`parent <= key` stops it). Pop moves the last entry to the root and moves it down: of the two children take the right one only when its key is strictly less than the left, and stop when the chosen child key is greater than or equal to the entry. These rules decide the order of rows that have the same distance, and so the graph; a heap with another rule for ties gives another graph.

**select(candidates, maxM, fill).** Candidates `c[0..n)` in ascending order of distance `cd[i]` to the base row. `alphaEff` is `alpha`, squared under L2 (whose distances are squared). Pass 1: for `i` in order while fewer than `maxM` are chosen, the candidate is kept when for every chosen `j` the distance `d(c[i], j)` satisfies `(d >= 0 ? d * alphaEff : d) > cd[i]`. With `alphaEff` above 1 a candidate that is dropped only because it fails at alpha 1 (`d <= cd[i]`) while passing at `alphaEff` is marked for pass 2; one that fails at `alphaEff` is dropped for good. Pass 2 (only with `alphaEff` above 1): in order, while there is room, a marked candidate is kept when it passes at `alphaEff` against the chosen rows of pass 2 only. With `fill`, the rest of the room goes to the candidates that were not chosen, in order. `select` returns the chosen rows in the order in which they were chosen.

**setList(row, layer, new).** Replaces a list. At layer 0, for each row in the old list that is not in the new one `indeg` goes down by 1, and for each row in the new list that was not in the old one it goes up by 1.

**addReverse(x, l, o).** The link from `x` to the new row `o` at layer `l`; the limit is `2 * M` at layer 0 and `M` above. If `x` has no layer `l`, or its list holds `o`, nothing happens. If the list is shorter than the limit, `o` is appended. Otherwise the candidates are the list of `x` and `o`, each with its distance to `x`, ordered by insertion sort that puts an entry after those with an equal or smaller distance. `select(candidates, limit, fill = true)` gives the new list. At layer 0, `protect` runs on it first: for each row `d` of the old list, in order, that the selection does not hold and whose `indeg` is 1 or less, the last selected row with `indeg` above 1 is replaced by `d`.

**forceInto(x, o).** If the layer 0 list of `x` holds `o`, nothing. If it has fewer than `2 * M` rows, append `o`. Otherwise replace the last row whose `indeg` is above 1 by `o`, and when there is none append `o` (the list is then `2 * M + 1` long).

## End of the build

Before the arrays are read, one repair runs (`repairOrphans`): a breadth-first walk over the layer 0 lists from the entry point marks the reached rows. For each row `o` in ascending order that was not reached: `cur = greedy` from the entry point down to layer 1 with the distance `d0` of the entry point at every layer (as in the insert), then `beam(cur, d(cur), min(efConstruction, 64), 0)`, and the first two result rows that are not `o` and were reached in the walk get a forced link to `o`. The marks are those of the walk before the repair; a row linked by the repair does not count as reached for the next one.

## Arrays

Rows are numbered in the order of the build, so the row number is the position. `IDS` is the id of each row. `LEVEL` the level. `L0_OFF`, `L0_EDGES` hold the layer 0 lists in row order. `UP_IDX[r]` is -1 for a row of level 0; otherwise it is the position in `UP_OFF` where the row starts, which holds the start in `UP_EDGES` of layer 1, then the end of layer 1 (the start of layer 2), and so on to the end of layer `level`, so a row of level `L` takes `L + 1` entries. The entry row is the entry point; `maxLevel` its level. `BYID` is the rows sorted by id. The footer records `M`, `efConstruction`, `efSearch`, `alpha`, `seed` and the `sq8` flag of the parameters, and the smallest and largest version of the rows.

## Points that earlier text left open

The page was written from the Java source, and the Rust build that follows it matches the Java files byte for byte (every segment of the conformance set). Three points that decide the graph are easy to get wrong and are not in [DESIGN.md](DESIGN.md): the order of equal keys in the heap, `greedy` using one `curD` for all upper layers (and the repair using the distance of the entry point at every layer), and the first pass of `select` marking candidates for the second only when they fail at alpha 1 but not at `alphaEff`. The source is the reference when this page and it differ, and then the page is fixed first ([RUST-WRITE-PATH-DESIGN.md](RUST-WRITE-PATH-DESIGN.md#method)).
