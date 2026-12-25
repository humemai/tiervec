db-test-752-100k-native (humemai/tiervec#752): the third folder of the 100,000-row database test, the libraries' own ways of saving inside SQLite beside the common ways. Everything not said here is as in db-test-752-100k (its README.txt): data, streams, limits, claims, labels, three rounds.

Engines: qdrant (the common way) and qdrant-own (Qdrant's folder form), diskann3-store (the common way) and diskann3-own (DiskANN3 with a native store in SQLite), tiervec-own-vamana (one flat graph, VAMANA_SHA and VAMANA_SETTING in config.env) and tiervec-own-grow (one graph that grows). The smoke runs these engines only. ../../README.md says what each own form keeps and how.
diskann3-store and diskann3-own train their quantizer on the same rows (25,000 spread over the table) with the same settings.
The harness has other sources than that of the first folder, so this is a table of its own, with its own runs of the engines that the first folder also has: summary refuses a mix of the two. It has no baseline without an index.
bash prepare.sh DEST (from a checkout) installs this folder at DEST and prints the claim of every label; it builds and runs nothing.
