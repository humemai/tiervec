fair-752-aging-20261224 (humemai/tiervec#752): how the picked settings of the fair round age. One run of each of the six libraries on the driver's aging stream: 100,000 rows, 810,000 operations at 300 per second, about three renewals of the collection, one burst of deletes.
The same TIERVEC_SHA, driver, adapters, effort grid, and picked settings as fair-752-1m-20261224. picked.tsv is a copy of that kit's results/pick/picked.tsv. Nothing is built: the step link copies that kit's built programs, and reads the libraries they load from its work folder.
Claims: core_type performance, 4 cpu for the runs, two runs at a time at most (EX63 has 8 performance cores). Labels: link, truth, smoke, then in any order tiervec-aging, diskann3-aging, faiss-aging, rabitq-aging, vsag-aging, qdrant-aging, then summary.
link needs that kit to have built. truth, smoke, and the runs refuse until the last run of fair-752-1m-20261224 (faiss-r3) has counted: its timed runs are alone on the host.
Runs may share the host, so recall, memory, and whether the limits are met are the findings here. Latencies and CPU time are only comparable between runs that had the same neighbors, and never with the final's.
Searches from 2 and 4 threads beside writes are not in this kit: `bakeoff beside` searches from one thread only.
A run that missed a time limit or stopped behind the stream may be the neighbors' doing: run <library>-aging-r2 alone on the host, and report both.
After any change of a file: sha256sum README.txt config.env run_ab.sh picked.tsv > SHA256SUMS
