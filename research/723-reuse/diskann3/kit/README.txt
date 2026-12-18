Kit reuse-723-20261218a: the update test of humemai/tiervec#723 (can DiskANN3 replace tiervec's index core?). Written on the laptop, never run at full size:
the laptop figures in the PR are only a check that the program works.

What is measured: the agent-memory stream (single-row transactions: add, update, delete, search) on 768-d Wikipedia Cohere vectors, paced at 200
operations per second, both #632 mixes (read: 80% search; write: 11% search), recall@10 at 10 checkpoints against exact answers, per-operation p50,
p99 and slowest, bytes written per changed row, CPU per 1,000 operations over all threads, peak memory, file size, deleted rows never returned, a new
row found right after its add. Distances: cosine (main) and L2 (every claim exists for both; each is scored against the exact answers of its own distance).

Options (the arm in the claim name): dk (DiskANN3 on SQLite, vectors read from the host table, stored once), dk2 (the same with its own vector table:
a second copy on disk), tv (tiervec SQLite adapter, maintain inline after each commit), tvt (the same, maintain on its own thread and connection: the main
tiervec arm), vec1 (SQLite vec1, IVF, nprobe the least with recall 0.95 after load), vec1a and vec1b (two fixed higher nprobe), vec1x (vec1 untrained: exact
scan), scan (exact scan of the host table in Rust). vec1 is the SQLite extension on the same on-disk database; there is no in-memory vec1 arm.

Claims (claims.tsv has cpu, memory, disk, hours and the timed flag of each; "after" lists what must have finished):
  build                         builds the program from src.tar (cargo --locked)
  smoke                         every option, both distances, 3,000 rows: check_smoke.py fails unless every option has scored rows (sweep, 10 checkpoints,
                                all four operation kinds, no deleted row returned, recall >= 0.80 against its own distance) and the L2 and cosine top-10 differ
  tests                         rollback, savepoint rollback, reopen without rebuild, 12 SIGKILL rounds; cosine and L2
  truth-<mix>-<size>-<metric>   exact answers of the stream; the arm claims of the same mix, size and metric read them
  tpl-<arm>-<size>-<metric>     the load of DiskANN3 (about 19 ms per insert, serial): dk and dk2 only, then copied by the stream claims
  <arm>-<mix>-<size>-<metric>   one stream run. The first question of #723: dk-write-100k-cos and dk-read-100k-cos (after truth-* and tpl-dk-100k-cos)
  sweep-exact-<metric>          p50 and p99 of scan and vec1x from 10,000 to 800,000 rows: where an exact scan stops meeting 100 ms
  summary                       tables of every result folder next to the script (analyze.py)
Sizes: 100k and 1m. The 1m claims need a pool of at least 1,500,000 rows (KIT_POOL_1M, default the 10M prefix of tiervec#338, read by position under the vectors root);
the program refuses with a message when the pool is too short. A claim of the 1m size and dk or dk2 needs the template: about 12 hours of serial load.

Every claim has its own work folder KIT_WORK/claims/<claim> (removed at the end); shared inputs (truth, templates) are in KIT_WORK/shared/<size>-<metric>.
Results are in <claim>/ next to this script: result.jsonl, console.txt, env.txt. A claim whose "stream done" is short of the operations fell behind 200/s and
stopped (aborted_at_op); that is a result, not a failure. Background work (tvt maintain, the DiskANN3 sweep of dangling edges) runs on its own thread with its
own connection and its CPU is counted. Nothing in the kit is timed against other jobs: give the claims of the stream the cores of claims.tsv.
