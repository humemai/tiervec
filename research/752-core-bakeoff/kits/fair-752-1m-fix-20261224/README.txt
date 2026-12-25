fair-752-1m-fix-20261224 (humemai/tiervec#752): the repaired libraries once each at 1,000,000 vectors, to choose the best three for the final.
The base is fair-752-1m-four-20261224: the same driver (the binary in the final's work folder), stream (600,000 operations of the write mix, seed 1),
data, and exact answers, 2 cpu a run on performance cores, THREADS=2. The adapters are built from ADAPTER_SHA in this kit's own work folder.
/bulk/tk/fair-752-work2 is only read (driver, exact answers, FAISS, vsag, and RaBitQ-Library trees).

settings.tsv, against picked.tsv (the final's pick, unchanged):
  faiss, rabitq, vsag, diskann3   the picked rows
  qdrant                          quantization tq8 in place of int8 scalar codes; quantile is dropped, it is a setting of the int8 codes only
  faiss200, qdrant200, diskann3200  the same with a build beam of 200 (ef_construction, ef_construct, L_build). The pick at 100,000 rows took the
                                  lowest CPU, which chose 40 and 100 where the other libraries build with 200. These are rows of the first tuning round.
The repairs: faiss reserves its arrays and rebuilds on 2 threads; rabitq rebuilds on 2 threads; vsag runs cosine as L2 on unit rows; qdrant has tq8.
diskann3's adapter is unchanged.

Claims. build: 4 cpu, 8 GB. smoke: 2 cpu, 5 GB. Timed runs: 2 cpu, core_type performance, the memory of the runs of fair-752-1m-four-20261224.
summary: 1 cpu, 1 GB. Order: build, smoke, then <setting>-r1 for faiss faiss200 rabitq vsag qdrant qdrant200 diskann3200, any order, up to four at a
time; diskann3-r1 is optional (the final has that setting at the same conditions). r2 and r3 are allowed. Then summary.

After any change of a file: sha256sum README.txt config.env run_ab.sh picked.tsv settings.tsv summary.py > SHA256SUMS (before the first run only).
