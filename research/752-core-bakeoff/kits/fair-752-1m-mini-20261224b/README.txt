fair-752-1m-mini-20261224b (humemai/tiervec#752): the fair round on the mini with three runs at a time, 2 cores each, as a second machine's view. Its times are never averaged with those of EX63. It replaces the steps truth, smoke, and the six runs of fair-752-1m-mini-20261224, whose step build it uses.
The same TIERVEC_SHA, driver, adapters, data (1,000,000 vectors), 600,000 operations, seed 1, effort grid, and picked settings as the EX63 kits. Nothing is built: the programs are read in the work folder of fair-752-1m-mini-20261224, which must be built first.
Each run has a claim of 2 cpu, core_type performance: a quota of 2 cores' worth on performance cpus 0-11 (6 physical cores, two threads each), with no core of its own. The scheduler may put a run's two busy threads on the two threads of one core, which EX63 (one thread per core) cannot. Every adapter gets 2 threads for builds and maintenance. A library that sizes its pools from the CPUs that it sees finds 12 here and 8 on EX63.
Nothing is refused for other programs, no order is built in, and the runs take no common lock. env.txt has how often and how long the quota held a run back, load.tsv what ran beside it.
Labels: truth, smoke, then in groups of three:
  group 1: tiervec-r1 diskann3-r1 faiss-r1
  group 2: vsag-r1 qdrant-r1 rabitq-r1
and, if time allows, runs 2 and 3:
  group 3: tiervec-r2 diskann3-r2 vsag-r2
  group 4: faiss-r2 qdrant-r2 rabitq-r2
  group 5: tiervec-r3 faiss-r3 qdrant-r3
  group 6: diskann3-r3 vsag-r3 rabitq-r3
Then summary. Run 1 of all six is one round. With three runs the median counts.
After any change of a file: sha256sum README.txt config.env run_ab.sh picked.tsv > SHA256SUMS
