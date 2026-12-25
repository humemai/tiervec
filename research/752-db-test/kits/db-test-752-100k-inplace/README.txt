db-test-752-100k-inplace (humemai/tiervec#752): the 100,000-row database test for the in-place form of tiervec (one flat graph with DiskANN3's link rule, edited in place). Everything not said here is as in db-test-752-100k (its README.txt).

Engines of the order, one line of three per round: tiervec-common-vamana (the in-place form, built from VAMANA_SHA), diskann3-store and tiervec-common-grow (the older one graph). All three use the common way: the same harness code, the same moments of saving.
The in-place form has no way of its own in SQLite: tiervec-own-vamana refuses it.
OUT=summary reads the counted runs of this folder only.
bash prepare.sh DEST (from a checkout) installs this folder at DEST and prints the claim of every label; it builds and runs nothing.
Light sleep: smoke and every timed run need write access to /dev/cpu_dma_latency (held at 10 us, else exit 4); a timed run during which the limit was above 10 is not counted (exit 5, latency.tsv).
