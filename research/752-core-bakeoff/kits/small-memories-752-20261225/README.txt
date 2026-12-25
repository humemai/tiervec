small-memories-752-20261225 (humemai/tiervec#752, #331): MANY SMALL INDEXES on one machine. The engine that is chosen goes into HumemDB, whose main use is
small databases and agent memory (for example 1,000 agents with 1,000 to 10,000 vectors each). The running comparison only covers one index of 100k or 1M.
Candidates: tiervec, faiss, diskann3 (as diskann3-store, the form that can be saved), qdrant, vsag, rabitq, and exact (a scan of float32 rows, the
baseline). All at 768 dimensions, cosine, 8-bit codes, x86-64-v3, 2 threads, cpu 2 of one core type, one driver (`bakeoff small`, src/small.rs), the
adapters of fair-752-final-20261225 as they are (loaded from its work folder, hashes written down by build), and their settings from its settings.tsv and
versions.tsv (copied here). The names are input: queue the labels of whatever settings the final kit picks.

DATA. Rows of wikipedia_base_prefix10M.bin from row 0: index i has its own contiguous slice. Queries of wikipedia_query.bin: scored from 2000, effort
choice from 4000. Exact answers by brute force in the driver. These rows choose nothing.

SEARCH AT EQUAL RECALL. For each library and state, the smallest effort of EFFORT_GRID that reaches recall@10 0.97 on the tuning queries; then the
scored queries at that effort. In the many-index tests one effort for all indexes, tuned on the first 50. The recall reached is printed beside every
time: at 1,000 rows most libraries reach it at the lowest effort and overshoot, and "target_met": false means the grid ended first.

ONE INDEX (one1k, one10k): create empty 50 times; adds one by one from empty; adds one by one after a bulk build of the first 10 percent (a path every
library has); a bulk build of all rows; search on each of the three; save; bytes on disk (allocated); 20 cold reopens (every file synced and dropped from
the page cache) with the first search, and recall after open.
MANY (n100, n1000): first one process builds, saves, and closes each index of 1,000 rows. Then a fresh process drops the files from the page cache and
opens all of them: own memory per index, threads and open files, time to open all, searches going round (two passes; the first pass figure is the first search of each index that the effort choice did not touch), then adds going round (100 to each
of 100 indexes, 10 to each of 1,000), and an added row must be found by its own vector.

WHAT EACH FIGURE COUNTS. Own memory: anonymous memory of the process plus resident pages of the files under the run's work folder (the indexes' own
mapped files) plus shared memory, less what the driver held before the first index (queries, answers, the rows of the adds). "trimmed": after glibc
malloc_trim. Code pages of the libraries and the page cache of files read with read() are not in it. RaBitQ-Library borrows the caller's float32 rows for
its rebuild; a loaded index has no such pointers, so those floats are in no figure here (a host that wants rebuilds has to hold them). Threads and open
files: what the process has beyond the driver with the library loaded. Maintenance (bk_maintain until it has nothing to do) runs every 100 adds of one
index and after the last add, from a second thread, and is not in the add times; in the many tests only after all adds.

FINDINGS ARE RESULTS. A step that a library refuses is recorded with its message and the run goes on; summary lists them. Expected from the adapters'
capabilities ("add_before_build": false): FAISS (HNSW SQ), diskann3-store, VSAG, and RaBitQ-Library cannot add to an index that was never built (their
codes train on data).
Seen at smoke scale on the laptop (sizes and behaviour only, no times):
- An index built on 30 rows (10 percent of 300) and then filled to 300 reached only 0.65 recall with FAISS and VSAG ("target_met": false). Built on 1,000
  rows and filled to 10,000, every library reached 0.94 or more. FAISS built on 100 rows and filled to 1,000 reached 0.82.
- qdrant-s1 built no graph at 10,000 rows ("indexed_vectors": 0, under its indexing threshold): its searches scan the codes.
- A loaded index of 1,000 rows held about 0.9 to 1.1 MB (tiervec-base, FAISS, diskann3-store, RaBitQ-Library), 3 MB (exact, float32), 4.4 MB (VSAG), 34 MB (Qdrant, resident
  pages of its mapped files).
- Threads kept: Qdrant 1 for each open index, VSAG 2; the others none. tiervec holds 1 open file for each index.

LABELS. build, data, smoke (in this order), then <name>-<test>-<p|e>-r1..r3 in any order, then summary. <name>: a setting of settings.tsv without "1bit",
tiervec-<version of versions.tsv>, or exact. Claims: cpu 2, one core type, memory_gb as MEM_<test> in config.env (a qdrant name: MEM_<test>_qdrant for n100 and n1000). The final kit's work folder must stay
until the last run here (nothing in it is written).

FILES. run_ab.sh, config.env, summary.py, settings.tsv, README.txt (in SHA256SUMS), and versions.tsv (not in it: a new version may be added before its
first run; OUT=build again records its adapter; a changed line needs a new name).
