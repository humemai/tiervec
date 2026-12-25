fair-752-vamana-20261225 (humemai/tiervec#752): a new form of tiervec (tiervec-vamana, one flat graph) beside DiskANN3, the one-graph tiervec, and
(at 1,000,000 vectors) Qdrant, with the streams, rows, settings, limits, and claims of fair-752-final-20261225, and one difference: every timed run
holds the host's cores in light sleep. Sizes 100,000 and 1,000,000, write stream and aging stream, on EX63.

What runs
  diskann3         the main kit's picked diskann3 setting (adapter diskann3-store), the same bytes; at 1m the base setting, not diskann3b200
  tiervec          the main kit's one-graph tiervec, the same bytes, commit, and params
  tiervec-vamana   tiervec commit config.env VAMANA_SHA with VAMANA_PARAMS, the same at both sizes
  qdrant           1m only: the main kit's picked qdrant setting (the one pick-1m chose), the same bytes, 1 thread as there
A run of the three copied names refuses when its line (params, pins, threads) is not the one that the main kit's write run records.
The search effort is chosen by the driver's rule, as for every candidate.

Light sleep
  In the main kit no job asked for it, so a run's speed depended on the other jobs of the host (on EX63 the wake-up between two operations took about
  65 or 130 us, and the search work differed by 20 to 30%). Every timed run here writes 10 us to /dev/cpu_dma_latency (MMDBBench's value) and keeps the
  file open to its end. It refuses (exit 4) when the file cannot be opened or the limit reads above 10 us. The limit is read every 5 s and at the end
  (limit.tsv): a run where it was ever above 10 us or unreadable gets no RAN and is run again. env.txt holds the limit at start and end and the C-state
  counters of two cpus of the claim before and after. KIT_LATENCY_FILE (a plain file, for a trial on a laptop) makes a run not counted. The smoke,
  build, and warm labels hold nothing.
  The limit holds for the whole host: a run of another kit that goes beside these runs is in light sleep for that time too. This kit does not refuse
  for it (a host-wide hold by another job or by the Worker may be in place); whoever queues the runs decides what goes beside them.
  The main kit's runs were made without the hold. They are never put in one median or one ratio with these: summary shows this kit's runs only.

Where things come from
  The driver and the three copied adapters are the main kit's files: build copies them from the main work folder (/bulk/tk/fair-752-clean-work),
  checks each against the checksum that a main run of it recorded (env.txt), and never builds them. The driver's KEY and check-cpu.sh are checked
  against results/build-pack/programs.tar.gz. Only tiervec-vamana is built: rust/ of its commit beside the adapter and header of DRIVER_SHA, with
  `cargo build --release --locked` from the adapter's folder, as the main kit builds a line of versions.tsv. Conformance runs on it with the default
  params and with VAMANA_PARAMS, then the CPU level check of every program. Truth files, aging pools, pool rows, queries, the picked settings, and
  summary.py, warm.py, and heat.py are the main kit's, read in place. This kit writes to its own results/ and to /bulk/tk/fair-752-vamana-work only; a
  main run records that the files it read did not change. The main kit's folder must be beside this one (counted runs need that layout), with
  results/build, build-pack, data, pick, and pick-1m. Set no KIT_ variable for a counted run: summary marks a run made with one as not to be compared.
  Every size, row range, limit, driver argument, and claim of a run comes from the main kit's config.env, which config.env here reads.

A newer tiervec-vamana
  Change VAMANA_SHA in config.env (one line), write SHA256SUMS again (sha256sum README.txt config.env run_ab.sh > SHA256SUMS), then build and smoke.
  Only its adapter is built anew. The runs of the other names stay valid; runs of the older commit are left out by summary, and a new run of a label
  moves the older one to results/old/.

Labels and claims (core_type: performance or efficiency; EX63). est_hours of one run: from the main kit's runs; 1m aging from its 13,500 s stream
  label                                                          cpu  core_type    memory_gb  expect_gb  est_hours  timed
  build                                                          4    any          8          4          0.3        no
  smoke                                                          4    any          12         5          0.3        no
  warm-100k, keep-100k                                           1    any          5          3          -          no
  warm-1m, keep-1m                                               1    any          32         28         -          no
  {diskann3,tiervec,tiervec-vamana}-100k-write-p-r1..r5          2    performance  6          1.5        0.15       yes
  {diskann3,tiervec,tiervec-vamana}-100k-aging-e-r1..r5          2    efficiency   6          1.5        0.8        yes
  {diskann3,tiervec,tiervec-vamana,qdrant}-1m-write-p-r1..r5     2    performance  15         5          1.4        yes
  {diskann3,tiervec,tiervec-vamana,qdrant}-1m-aging-e-r1..r5     2    efficiency   15         3          4.2        yes
  {diskann3,tiervec,tiervec-vamana,qdrant}-1m-aginglong-e-r1     2    efficiency   15         3          8          yes
  summary                                                        1    any          1          1          0.1        no
The aginglong labels are only for a name that summary says needs the long run (the main kit's safety rule); they need the main kit's
truth-aginglong-1m first.

Order: build, smoke, then the runs, then summary. A run refuses (exit 4) when its rows are not in memory. The main kit's keep-100k and keep-1m hold
those rows, so they must be running beside these runs; only if one is not, run this kit's keep or warm label of that size.

summary writes results/summary/table.md: the wake-up delay of each counted run (add p50 from the schedule less add p50 of the work, so a wrong sleep
state is visible), then the main kit's summary.py on this kit's runs alone, with its rules applied among these names only.

What is not equal
  - These runs have other neighbours than each other. load.tsv records what ran beside each.
  - The one setting of tiervec-vamana did not go through the main kit's settings step or pick.
