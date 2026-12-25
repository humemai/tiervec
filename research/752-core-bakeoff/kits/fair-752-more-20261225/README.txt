fair-752-more-20261225 (humemai/tiervec#752): the eight older adapters brought up to the present rules, and one check of the default setting of all thirteen libraries.

Every library has one setting (settings.tsv, with the source of each value). Build values are the library defaults. Vector codes are 8 bit where the library has them and they reach the recall target, else 16 bit, else 32 bit. The driver picks the search effort as the lowest of the grid that reaches the target.

Labels: see run_ab.sh. Claims: build 4 cpu and 12 GB; runs 2 cpu and 6 GB (8 GB for Lucene and JVector), untimed. The driver, the five ready adapters, and the write stream truth are read from the final kit work folder and never written.
