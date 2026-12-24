fair-752-data2-20261224 (humemai/tiervec#752): the write mix at 100,000 vectors (60,000 operations, seed 1) on a second data set, with the settings the fair round already picked, for all six libraries. No new tuning; the driver chooses the effort by the same rule.
Data: BGE-base-en-v1.5 (MIT) vectors, 768 dimensions, of the BEIR Natural Questions passages (the first 200,000 of 2,681,468) and its 3,452 real queries, converted for humemai/mmdbbench#887. tiervec's defaults were not chosen on them and it has no earlier measurement on them. The text is Wikipedia, like the first data set: another model and other queries, not another domain.
The queries are repeated from the start to make the 5,000 the driver reads: the 1,000 tuning queries and the scored ones are different queries.
The same TIERVEC_SHA, driver, adapters, effort grid, and picked settings as the fair round. Nothing is built: the step link copies what fair-752-1m-mini-20261224 built on the same host.
Claims: core_type performance, 4 cpu for the runs, two at a time at most. Labels: link, data, truth, smoke, then in any order tiervec-data2, diskann3-data2, faiss-data2, rabitq-data2, vsag-data2, qdrant-data2, then summary.
data, truth, smoke, and the runs refuse until the last timed run of fair-752-1m-mini-20261224 (faiss-r1) has counted: its timed runs are alone on the host.
Runs may share the host, so recall, effort, memory, and whether the limits are met are the findings. Latencies and CPU time are not compared with the fair round's.
A run that missed a time limit or stopped behind the stream may be the neighbors' doing: run <library>-data2-r2 alone on the host, and report both.
After any change of a file: sha256sum README.txt config.env run_ab.sh picked.tsv > SHA256SUMS
