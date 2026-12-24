fair-752-10m-20261224 (humemai/tiervec#752): the fair round at 10,000,000 vectors. The same driver, adapters, picked settings and effort grid as fair-752-1m-pair-20261224; 600,000 operations of the write stream, seed 1.
Labels: pool, truth (both untimed, efficiency cores), smoke, then <library>-r1 to -r5 (timed, core_type performance, 4 cpu), summary.
Before pool: copy the two files of data.sha256 to DATA (they are rows 9,999,000 to 10,599,999 of big-ann's wikipedia_base.bin, raw float32).
The stream needs 10,426,283 rows (only adds and updates take new ones); the pool has 10,600,000.
Memory. Every run first computes its tuning answers with a copy of all 10M rows in memory (about 29 GiB, in the driver), and truth does the same. A memory limit of less than about 34 GB stops them. The kit lets one run at a time do this (WORK/answers.lock); the waiting run has started nothing. Two runs fit on 59 GB only if the other one's peak is small (estimates, not measured: tiervec, vsag, FAISS, and Qdrant may pair; DiskANN3 and RaBitQ should be alone).
Time. No time limit on load or build in the driver. The limits are those of the 1M runs and equal for all six: recall@10 at least 0.95 at every checkpoint, search p99 at most 100 ms, no operation over 1 s, and a stream more than 30 s behind stops. The stream itself takes 50 minutes; it changes under 3% of the rows.
Order of the runs: as in the pair kit where memory allows it.
After any change of a file: sha256sum README.txt config.env run_ab.sh build.sh copy.py data.sha256 picked.tsv > SHA256SUMS
