fair-752-data2-20261224b (humemai/tiervec#752): the write mix at 100,000 vectors (60,000 operations, seed 1) on a second data set, with the settings the fair round already picked, for all six libraries. No new tuning; the driver chooses the effort by the same rule.
Data: BGE-base-en-v1.5 (MIT) vectors, 768 dimensions, of the BEIR Natural Questions passages (the first 200,000 of 2,681,468) and its 3,452 real queries, converted for humemai/mmdbbench#887. tiervec's defaults were not chosen on them and it has no earlier measurement on them. The text is Wikipedia, like the first data set: another model and other queries, not another domain.
The queries are repeated from the start to make the 5,000 the driver reads: the 1,000 tuning queries and the scored ones are different queries.
The same TIERVEC_SHA, driver, adapters, effort grid, and picked settings as the fair round. Nothing is built: the step link copies what fair-752-1m-mini-20261224 built on the same host (its source is on the branch research/fair-round-mini-752 until that is merged).
It replaces fair-752-data2-20261224.
Each run has a claim of 2 cpu, core_type performance: a quota of 2 cores' worth on the mini's performance cpus 0-11 (6 physical cores, two threads each), with no core of its own, and three runs go at a time. Every adapter gets 2 threads for builds and maintenance.
Nothing is refused for other programs, no order is built in, and the runs take no common lock. env.txt has how often and how long the quota held a run back, load.tsv what ran beside it.
Labels: link, data, truth, smoke, then in groups of three:
  group 1: tiervec-data2 diskann3-data2 faiss-data2
  group 2: vsag-data2 qdrant-data2 rabitq-data2
and, for more runs:
  group 3: tiervec-data2-r2 diskann3-data2-r2 vsag-data2-r2
  group 4: faiss-data2-r2 qdrant-data2-r2 rabitq-data2-r2
  group 5: tiervec-data2-r3 faiss-data2-r3 qdrant-data2-r3
  group 6: diskann3-data2-r3 vsag-data2-r3 rabitq-data2-r3
Then summary.
Recall, effort, memory, and whether the limits are met are the findings. Latencies and CPU time are not compared with those of EX63. A run that missed a time limit or stopped behind the stream may be the neighbors' doing: read it with the further runs.
After any change of a file: sha256sum README.txt config.env run_ab.sh picked.tsv > SHA256SUMS
