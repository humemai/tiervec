fair-752-1m-pair-20261224 (humemai/tiervec#752): the final of the fair round with two runs at a time. The same driver, adapters, picked settings, stream (1,000,000 vectors, 600,000 operations, seed 1), and exact answers as fair-752-1m-20261224, which it replaces after that kit's first run (tiervec-r1).
Three runs of each of the six libraries. Each run has 4 performance cores of its own, and one neighbor on the other 4. Memory bandwidth, the last-level cache, and the disk are shared. Every library has another neighbor in each round, so the median of three is what counts. When the three runs of a library differ by more than 5% from their median in a figure that decides, runs 4 and 5 follow with new neighbors.
tiervec-r1 of fair-752-1m-20261224 was alone on the host for its first 33 minutes (the load, the build, and the start of the stream). Then an untimed job took 4 efficiency cores, so by that kit's rule the run does not count. It is not one of the three. Its first part, beside tiervec's paired runs, shows what a neighbor costs.
Claims: core_type performance, 4 cpu. Labels: smoke first, then two lines of runs side by side:
  round 1: tiervec|diskann3, faiss|vsag, qdrant|rabitq
  round 2: vsag|qdrant, rabitq|tiervec, diskann3|faiss
  round 3: faiss|rabitq, diskann3|qdrant, tiervec|vsag
Every library runs once first, once second, and once third in a round, and never twice beside the same library.
The aging kit (fair-752-aging-20261224b) runs between rounds 1 and 2. Then summary.
After any change of a file: sha256sum README.txt config.env run_ab.sh picked.tsv > SHA256SUMS
