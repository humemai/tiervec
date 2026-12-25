fair-752-vamana-20261225 (humemai/tiervec#752): a new form of tiervec (tiervec-vamana, one flat graph) gets the same test as the candidates of
fair-752-final-20261225, with new runs of DiskANN3 beside it, at 100,000 and 1,000,000 vectors, write stream and aging stream, on EX63.

What runs
  tiervec-vamana   tiervec commit 0b6425f3c2b06ff0621ece6054fe90a22eab762d (config.env VAMANA_SHA) with config.env VAMANA_PARAMS, the same at both sizes
  diskann3         the main kit's picked diskann3 setting (adapter diskann3-store), the same bytes, params, and line as its main runs; at 1m the base
                   setting, not diskann3b200
The search effort is chosen by the driver's rule, as for every candidate. The one-graph tiervec gets no new run: summary shows the main kit's runs of it.

Where things come from
  The driver and DiskANN3's adapter are the main kit's files: build copies them from the main work folder (/bulk/tk/fair-752-clean-work), checks them
  against the checksums that a main run of diskann3 recorded (results/diskann3-100k-write-p-r1/env.txt), and never builds them. The driver's KEY and
  check-cpu.sh are checked against results/build-pack/programs.tar.gz. Only tiervec-vamana is built: rust/ of its commit beside the adapter and header
  of DRIVER_SHA, with `cargo build --release --locked` from the adapter's folder, as the main kit builds a line of versions.tsv. Conformance runs on it
  with the default params and with VAMANA_PARAMS, then the CPU level check. Truth files, aging pools, pool rows, queries, the picked settings, and
  summary.py, warm.py, and heat.py are the main kit's, read in place. This kit writes to its own results/ and to /bulk/tk/fair-752-vamana-work only; a
  main run records that the files it read did not change. The main kit's folder must be beside this one (counted runs need that layout), with results/build,
  build-pack, data, pick, and pick-1m. Set no KIT_ variable for a counted run: summary marks a run made with one as not to be compared.
  Every size, row range, limit, driver argument, and claim of a run comes from the main kit's config.env, which config.env here reads.

Labels and claims (core_type: performance or efficiency; EX63)
  label                                  cpu  core_type    memory_gb  expect_gb  timed
  build                                  4    any          8          4          no
  smoke                                  4    any          12         5          no
  warm-100k, keep-100k                   1    any          5          3          no
  warm-1m, keep-1m                       1    any          32         28         no
  diskann3-100k-write-p-r1..r5           2    performance  6          1.5        yes
  tiervec-vamana-100k-write-p-r1..r5     2    performance  6          1.5        yes
  diskann3-100k-aging-e-r1..r5           2    efficiency   6          1.5        yes
  tiervec-vamana-100k-aging-e-r1..r5     2    efficiency   6          1.5        yes
  diskann3-1m-write-p-r1..r3             2    performance  15         5          yes
  tiervec-vamana-1m-write-p-r1..r3       2    performance  15         5          yes
  diskann3-1m-aging-e-r1..r3             2    efficiency   15         3          yes
  tiervec-vamana-1m-aging-e-r1..r3       2    efficiency   15         3          yes
  diskann3-1m-aginglong-e-r1             2    efficiency   15         3          yes
  tiervec-vamana-1m-aginglong-e-r1       2    efficiency   15         3          yes
  summary                                1    any          1          1          no

Order: build, smoke, then the runs, then summary. A run refuses (exit 4) when its rows are not in memory. The main kit's keep-100k and keep-1m hold
those rows, so they must be running beside these runs (keep-1m beside the 1m runs); only if one is not, run this kit's keep or warm label of that size.
Runs: r1 to r3 of each name, size, and test. At 100k, r4 and r5 only if the three differ by more than 5% (summary's repeat section says by which
measure); at 1m the same if the main kit's repeat rule asks. The main kit ran all five at 100k whatever the spread, and its summary.py still applies
that rule, so with three runs it lists these columns as having runs due. The aginglong labels are only for a name that summary says needs the long run
(the main kit's safety rule); they need the main kit's truth-aginglong-1m first.

summary writes results/summary/table.md: the main kit's summary.py on a folder of links with the main kit's runs of diskann3 and tiervec and this kit's
runs. This kit's diskann3 is the column diskann3-new, so the two waves are never in one median. A table at the top says when the runs of each column
started. In that folder the path of this kit's work folder reads as the main one in env.txt (the device number stays), so that summary.py does not call
the same disk unequal resources. Its keep, drop, and order sections, and the "dropped at 100k" marks and repeat advice of the 1m tables, count only these four columns: the main
kit's decision is in its own summary.

What is not equal
  - These runs are made after the main kit's, not mixed with them in one order, and beside other neighbours. load.tsv records what ran beside each.
    The main kit ran its 100k write runs 5 side by side and its aging runs 10 side by side, and its 1m blocks 7 and 10 side by side; with fewer runs
    beside them, the new runs have an easier neighbourhood. diskann3-new beside diskann3 shows how much the wave changes.
  - The one setting of tiervec-vamana did not go through the main kit's settings step or pick.
