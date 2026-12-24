fairfix-752-100k-20261224 (humemai/tiervec#752): four places where our adapter handicapped a library, old against repaired, at 100,000 vectors, 768 dimensions: the write stream (100,000 operations) with seed 2.
100,000 operations, not the 60,000 of the earlier kits at this size: a rabitq rebuild starts at 20% dead rows, which 60,000 operations do not reach.
summary shows the rebuilds of each arm: an old against new difference of the rebuild threads means nothing without one.
The settings are those of fair-752-1m-four-20261224/picked.tsv. Nothing is tuned. One driver (FROZEN_SHA) for every arm; arms.tsv names the commit of each adapter.
  faiss-new   the library's arrays and the adapter's maps are reserved from capacity_hint, at the load and in the rebuild; the rebuild uses 2 threads
              and adds 1,024 rows at a time (FAISS uses one thread for 100 rows or fewer)
  rabitq-new  the background rebuild uses 2 threads
  qdrant-tq   TurboQuant with 8 bits in place of int8 scalar codes, no rescore. In memory 768 bytes and one f32 scale a vector (772 for cosine)
              against 768 bytes and one f32 offset (FAISS 8-bit: 768 bytes). The crate does not export the types: the config goes through Deserialize.
  vsag-new    under cosine the adapter normalizes and uses L2, as the FAISS adapter does. Measured on the aging stream (810,000 operations,
              seed 2) only: the write mix does not show it. The load of a cosine index takes a second copy of the rows while it builds.
Each new arm also holds the other adapter changes of its commit (none beside the lines above).

Third-party code is read from the work folder of fair-752-1m-20261224 (EX63: /bulk/tk/fair-752-work2), read only: the FAISS install, the vsag build, and the
RaBitQ-Library sources, which are copied and built here. On a host without it, set KIT_FAISS_ROOT, KIT_VSAG_ROOT, and KIT_RABITQ_SRC. KIT_ overrides are written to env.txt.

Claims. build: 4 cpu, 8 GB. truth, smoke: 2 cpu, 5 GB. Timed runs: 2 cpu, 5 GB, core_type as the label says (-p- performance, -e- efficiency). summary: 1 cpu, 1 GB.
vsag's aging runs: truth-aging first (2 cpu, 8 GB), then vsag-old-aging-<c>-rN beside vsag-new-aging-<c>-rN for r1, r2, r3 (2 cpu, 5 GB).
Order: build, truth, smoke, then the groups below, four at a time, then summary. In a group the old and the new arm of a library run at the same time.
Labels are <arm>-write-<p or e>-rN, the same core type for every label of a host:
  group 1: faiss-old-r1 faiss-new-r1 rabitq-old-r1 rabitq-new-r1
  group 2: qdrant-old-r1 qdrant-tq-r1 faiss-new-r2 faiss-old-r2
  group 3: rabitq-new-r2 rabitq-old-r2 qdrant-tq-r2 qdrant-old-r2
  group 4: faiss-old-r3 faiss-new-r3 rabitq-old-r3 rabitq-new-r3
  group 5: qdrant-tq-r3 qdrant-old-r3

SHA256SUMS holds README.txt, config.env, run_ab.sh, summary.py, and arms.tsv. They change only before the first run.
