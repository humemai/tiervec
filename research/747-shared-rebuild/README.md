# 747-shared-rebuild: a rebuild in SQLite that shares the codes (humemai/tiervec#747)

A merge that builds from all rows over a host column shares the codes of its largest input instead of making them a second time. This folder asks what that saves and what keeping the old mean of centered codes costs. Setting: codes only (`graph.sq8Only`, so centered under cosine), `tailLimit` 500, `efConstruction` 140, Cohere Wikipedia embeddings of 768 floats, 4 build threads, Rust 1.101.0, one Intel i9-12900HK. MB is 10^6 bytes. Recall@10 is against an exact scan.

| rows |  | peak RSS MB | heap held after MB | recall@10, ef 40 | ef 80 | ef 160 |
|---|---|---|---|---|---|---|
| 300,000 | rebuild, main | 528.8 | 252.4 | 0.8914 | 0.9501 | 0.9752 |
| 300,000 | rebuild, shared codes | 314.2 | 253.6 | 0.8940 | 0.9514 | 0.9756 |
| 1,000,000 | rebuild, main | 1833.8 | 841.3 | 0.8836 | 0.9377 | 0.9685 |
| 1,000,000 | rebuild, shared codes | 1107.6 | 845.2 | 0.8861 | 0.9385 | 0.9677 |

| 100,000 rows | mean | largest share | recall@10, ef 40 | ef 80 | ef 160 |
|---|---|---|---|---|---|
| stream of new topics | kept | 0.0761 | 0.9864 | 0.9912 | 0.9930 |
| stream of new topics | kept | 0.0761 | 0.9864 | 0.9916 | 0.9934 |
| stream of new topics | kept | 0.0761 | 0.9870 | 0.9920 | 0.9934 |
| stream of new topics | recomputed | 0.0256 | 0.9836 | 0.9912 | 0.9928 |
| stream of new topics | recomputed | 0.0256 | 0.9846 | 0.9906 | 0.9926 |
| stream of new topics | recomputed | 0.0256 | 0.9846 | 0.9912 | 0.9928 |
| strong shift | kept | 0.1750 | 0.9206 | 0.9220 | 0.9224 |
| strong shift | recomputed | 0.1750 | 0.9532 | 0.9540 | 0.9546 |

- **Memory** (one run a row): 1 row in 20 is deleted and one forced merge rebuilds the index. The peak falls from 1,834 to 1,108 MB at 1,000,000 rows. The heap held afterwards does not change.
- **Stream of new topics** (three runs a mode): kept or recomputed, recall differs by 0.0023 at most between the means of the runs. The share stayed under the default limit of 0.1, so the default keeps the mean.
- **Strong shift** (one run a mode): the share is 0.175. Keeping the mean there loses recall, 0.922 against 0.954 at `ef` 80. The default limit is 0.1, so by default such a merge does not share: it reads every row again and takes a new mean. The first lines of `results.txt` show this at the default (share 0.185, `SHARED_CODES false`).
- **Not measured:** shares between 0.076 and 0.175, search time, other data, and a merge of several large inputs.

## Files

`results.txt` has one line a case and `night.log` the output of the run (the kit folder is written `<kit-dir>`). `kit/` holds the entry point, the cases, and the checksums as they ran. The kit's `src.tar` is `rust/` of the branch (git tree `06c634b8f1f1e51eec9beb16c5d82a44277d94b9`, commit `cabd5292` before the branch was rebased), and `main-sqlite.rs` is `rust/src/sqlite.rs` of main at `38a2def2`. Neither is copied here. One change to `rust/` came after the kit and is not in these figures: the drift estimate leaves out a row that has no finite values. `kit/README.txt` is the note that went with the kit. `tables.py` prints the two tables.
