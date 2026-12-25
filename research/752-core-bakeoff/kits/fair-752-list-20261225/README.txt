fair-752-list-20261225 (humemai/tiervec#752): FAISS and DiskANN3 inside our newest-list wrapper, to set beside the plain libraries that
fair-752-final-20261225 runs, at 100,000 vectors, write stream and aging stream, on EX63.

What runs
  faisslist      the main kit's picked faiss setting + "list_limit":500, inside the wrapper
  diskann3list   the same for diskann3 (adapter diskann3-store)
  vsaglist       the same for vsag (optional third: build and smoke cover it; its runs are queued only if wanted)
The wrapper (research/752-core-bakeoff/adapters/newest-list, config.env WRAPPER_SHA) keeps the newest rows, at most 500, as exact float32 in
front of the library: a write returns at once, and bk_maintain moves the rows into the graph.

Where things come from
  The driver and the libraries inside are the main kit's files: build copies them from the main work folder (/bulk/tk/fair-752-clean-work),
  checks each against the checksums of the main kit's results/build-pack/programs.tar.gz, and never builds them. Only the wrapper is built,
  against src/ffi.rs, the header, and adapters/rust-shim of DRIVER_SHA. Truth files, aging pools, pool rows, queries, the picked settings, and summary.py, warm.py,
  and heat.py are the main kit's, read in place. This kit writes to its own results/ and to /bulk/tk/fair-752-list-work only; a main run records
  that the files it read did not change. The main kit's folder must be beside this one (else KIT_MAIN_KIT), with results/build-pack, data,
  and pick. Set no KIT_ variable for a counted run: summary marks a run made with one as not to be compared, KIT_MAIN_KIT too.
  Every size, row range, limit, driver argument, and claim of a run comes from the main kit's config.env, which config.env here reads.

Labels and claims (core_type: performance or efficiency; EX63)
  label                                cpu  core_type    memory_gb  expect_gb  timed
  build                                4    any          8          4          no
  warm-100k                            1    any          5          3          no
  keep-100k                            1    any          5          3          no
  smoke                                6    any          12         5          no
  faisslist-100k-write-p-r1..r5        2    performance  6          1.5        yes
  diskann3list-100k-write-p-r1..r5     2    performance  6          1.5        yes
  faisslist-100k-aging-e-r1..r5        2    efficiency   6          1.5        yes
  diskann3list-100k-aging-e-r1..r5     2    efficiency   6          1.5        yes
  vsaglist-100k-write-p-r1..r5         2    performance  6          1.5        yes
  vsaglist-100k-aging-e-r1..r5         2    efficiency   6          1.5        yes
  summary                              1    any          1          1          no

Order: build, smoke, then keep-100k (or warm-100k) beside the runs: a run refuses (exit 4) when its rows are not in memory. Then the runs (20, or 30
with vsaglist), then summary. The main kit ran its 100k write runs 5 side by side and its aging runs 10 side by side: queue these the same way
(write runs 5 at a time, aging runs 10 at a time), or their timings had less beside them than the main kit's.

summary writes results/summary/table.md: the main kit's columns and those of the wrapped libraries that have a run, computed by the main kit's summary.py from a folder of links. In that folder the path of this kit's work folder reads as the main one in env.txt
(the device number stays), so that summary.py does not call the same disk unequal resources. Its keep, drop, and order sections count the wrapped
columns as candidates: the main kit's decision is in its own summary.

What is not equal
  - The wrapper is our code, not part of FAISS or DiskANN3.
  - The merge compares exact float32 distances of the list with the library's own. diskann3-store's cosine distances are about 0.0016 low on
    average, so its own rows go before the list's: this costs recall among the newest rows (adapters/newest-list/README.md).
  - These runs are made after the main kit's, not mixed with them in one order, and beside other neighbours. load.tsv records what ran beside each.
  - rabitqlist passes conformance on a laptop build but is left out: the wrapper keeps its own copy of every vector it moved into a library that
    borrows vectors, beside the copy the driver holds, so its memory would not compare.
  - The settings are those picked for the plain libraries; none was chosen for the wrapped form.
