db-data-752-10m-20261225 (humemai/tiervec#752): the files of the database test at 10,000,000 rows, made early. Nothing here is timed.
Labels, one after the other: build, join, pool, truth. Each may be stopped and started again: join and pool start over (about 5 and 45
minutes), truth goes on after its last finished set of answers (about 6 minutes each, 14 of them).
Before join: DATA holds the two files of data.sha256 (rows 9,999,000 to 10,599,999 of big-ann's wikipedia_base.bin). build.sh, copy.py, and
data.sha256 are those of the kit fair-752-10m-20261224.
Claims (4 cpu each): build 8 GB, join 4 GB, pool 20 GB, truth 16 GB. Writes are held to 150 MB/s and only the writer's own file is synced.
Disk under WORK: joined file 32.6 GB, aging pool 33.8 GB, build about 3 GB. The joined file is not read after pool.

THE STREAM (the aging mix; the database test has no write mix at this size): 10,000,000 rows loaded, 9,720,000 operations (9 hours at 300 a
second): 3,683,116 adds and as many deletes (36.8% of the loaded rows replaced), 408,683 updates (4.1%), 1,945,085 searches. New vectors
come from 10,421,632 pool rows: 3,303,752 of them (31.7%) are used twice, by a row added again at least 1,000,000 operations after their
delete, under a new id. That is 89.7% of the added rows.

THE FILES, for the database test: WORK/data/aging-pool.bin, WORK/data/queries.bin, WORK/data/aging/{truth.bin,tune.json,key.json}. Read them
in place with --n 10000000 --ops 9720000 --settle-ops 180000 --seed 3 --mix aging --reuse-after 1000000 (metric, scored, and tune queries at
their defaults); `run` refuses them for other arguments. Sums: WORK/data/pool.sha256 and WORK/data/aging/truth.sha256.
