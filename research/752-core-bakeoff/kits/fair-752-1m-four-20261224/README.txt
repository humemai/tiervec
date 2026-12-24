fair-752-1m-four-20261224 (humemai/tiervec#752): the final of the fair round with four runs at a time, 2 cores each. The same driver, adapters, picked settings, stream (1,000,000 vectors, 600,000 operations, seed 1), and exact answers as fair-752-1m-20261224, which it replaces.
Three runs of each of the six libraries. Each run has a claim of 2 cores: a quota on the 8 performance cores, which the four runs share. Every adapter gets 2 threads for builds and maintenance (3 in the tuning runs, which had 4 cores). A library that builds with 2 threads while the driver searches or writes can want more than 2 cores for a moment, and then the quota holds it back: env.txt has how often and how long. Memory bandwidth, the last-level cache, and the disk are shared too.
The groups change from round to round, so that no two libraries always share the machine. The median of the three runs counts. When the three differ by more than 5% from their median in a figure that decides, runs 4 and 5 follow in new groups.
Claims: core_type performance, 2 cpu. Labels: smoke first, then groups of four (aging: the kit fair-752-aging-20261224c):
  group 1: tiervec-r1 diskann3-r1 faiss-r1 vsag-r1
  group 2: qdrant-r1 rabitq-r1 tiervec-aging diskann3-aging
  group 3: faiss-aging vsag-aging qdrant-aging rabitq-aging
  group 4: tiervec-r2 qdrant-r2 diskann3-r2 rabitq-r2
  group 5: diskann3-r3 rabitq-r3 faiss-r2 vsag-r2
  group 6: tiervec-r3 qdrant-r3 faiss-r3 vsag-r3
Then summary. The four lines are not synchronized: a line goes on when its run ends, so groups can overlap a little.
tiervec-r1 of fair-752-1m-20261224 ran with 4 cores and 3 threads, alone for its first 33 minutes and beside untimed jobs on efficiency cores after that. By that kit's rule it does not count. It is reported apart, as a hint of what 2 cores and three neighbors cost.
After any change of a file: sha256sum README.txt config.env run_ab.sh picked.tsv > SHA256SUMS
