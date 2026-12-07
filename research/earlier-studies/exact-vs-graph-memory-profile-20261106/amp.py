#!/usr/bin/env python3
"""REMOVE WHEN: the exact-vs-graph-memory-profile-20261106 study (README.md here) is reported or dropped.
amp.py build|query ...: ONE process = one phase-kind of one cell of the UNTIMED paired memory profile (information study, no verdict). Code reused by COPY from ../exact-vs-graph-agent-memory-20261101/am_exact.py (build, SQL, engine start-up);
nothing of that folder is edited. WRITTEN 2026-11-06, NOT RUN.
  amp.py build DBDIR N DIM ARM        ARM G: rows + CREATE INDEX LSM_VECTOR (engine defaults, COSINE) + build_graph_now if the graph is short; ARM X: rows only, no index. Phases: engine_up, created, load_start/load_end, index_start/index_end (G),
                                      built (settled, after idle and, on the JVM, a forced GC), closed (database closed, settled, disk of the db dir).
  amp.py query DBDIR N DIM ARM        ARM G or Z (the same G database, a second process: A/A) or X: open an existing database in a FRESH process, (G: warm_up), untimed warm-up queries, NQ timed queries (SELECT ... vectorNeighbors / SELECT ... vectorCosineSimilarity ... ORDER BY LIMIT 10).
                                      Phases: engine_up, opened, warmed, query_start/query_end, queried (settled), closed.
Every PHASE line: epoch_ms, VmRSS, RssAnon, RssFile, VmHWM (reset by clear_refs at the *_start phases), disk apparent and allocated MiB of the db dir, and on the JVM the heap used after System.gc() (phases named settled). `inproc` figures; the sidecar (with_sidecar.sh) gives PSS, IO, CPU over time.
Env: AMP_PKG (jvm|native, must equal the package that imports), AMP_HEAP (default 4g: JVM -Xmx through start_jvm, native isolate -Xmx), AMP_DATA (dir with base.npy and q.npy of the 1536-d 1M cell), AMP_NQ (timed queries, default 100), AMP_IDS (file for the top-10 ids), AMP_SETTLE_S (idle seconds before a settled reading, default 3), AMP_WHEEL, AMP_ENGINE_BUILD."""
import json, os, re, sys, time
import numpy as np
P = time.perf_counter
mode, DBDIR, N, DIM, ARM = sys.argv[1], sys.argv[2], int(sys.argv[3]), int(sys.argv[4]), sys.argv[5]
SETTLE = float(os.environ.get("AMP_SETTLE_S", "3")); NQ = int(os.environ.get("AMP_NQ", "100")); HEAP = os.environ.get("AMP_HEAP", "4g")
DATA = os.environ["AMP_DATA"]


def status(key):
    try:
        for l in open("/proc/self/status"):
            if l.startswith(key + ":"): return int(l.split()[1])
    except OSError: pass
    return -1


def disk(path):
    app = alloc = 0
    if os.path.isdir(path):
        for r, _, fs in os.walk(path):
            for f in fs:
                try: s = os.stat(os.path.join(r, f)); app += s.st_size; alloc += s.st_blocks * 512
                except OSError: pass
    return app / 1048576.0, alloc / 1048576.0


def hwm_reset():
    try: open("/proc/self/clear_refs", "w").write("5")
    except OSError: pass


KIND = None; jpype = None


def phase(name, settle=False):
    if settle:
        time.sleep(SETTLE)
        if KIND == "jvm": jpype.JClass("java.lang.System").gc(); time.sleep(0.5)
    heap = ""
    if KIND == "jvm":
        rt = jpype.JClass("java.lang.Runtime").getRuntime(); heap = f" heap_used_mb {(int(rt.totalMemory()) - int(rt.freeMemory())) // 1048576} heap_committed_mb {int(rt.totalMemory()) // 1048576}"
    da, dl = disk(DBDIR)
    print(f"PHASE {name} epoch_ms {int(time.time() * 1000)} vmrss_kb {status('VmRSS')} rssanon_kb {status('RssAnon')} rssfile_kb {status('RssFile')} vmhwm_kb {status('VmHWM')} disk_apparent_mb {da:.1f} disk_alloc_mb {dl:.1f}{heap}", flush=True)


import importlib.metadata as md
import arcadedb as adb
KIND = adb.__backend__
if os.environ.get("AMP_PKG") and os.environ["AMP_PKG"] != KIND: print(f"CHECK FAIL PKG imported {KIND} != {os.environ['AMP_PKG']}"); sys.exit(1)
DIST = "arcadedb-jvm" if KIND == "jvm" else "arcadedb"
if KIND == "jvm":
    import jpype
    from arcadedb.jvm import start_jvm
    start_jvm(heap_size=HEAP)
else:
    os.environ["ARCADEDB_NATIVE_ISOLATE_ARGS"] = f"-Xmx{HEAP}"
VER = md.version(DIST)
hwm_reset(); phase("start")


def engine_stamp(db):
    v = str(db.query("sql", "SELECT version() AS v").to_list()[0]["v"]); m = re.search(r"\(build ([^/)]*)/", v)
    return v, (m.group(1).strip() if m else "")


def die(msg): print(msg, flush=True); os._exit(1)


if os.environ.get("AMP_WHEEL") and VER != os.environ["AMP_WHEEL"]: die(f"CHECK FAIL WHEEL {VER} != {os.environ['AMP_WHEEL']}")
heap_seen = f"heap_max_mb {int(jpype.JClass('java.lang.Runtime').getRuntime().maxMemory()) // 1048576}" if KIND == "jvm" else f"heap_requested -Xmx{HEAP} (native isolate arg)"
print(f"INFO cell mode {mode} pkg {KIND} wheel {DIST} {VER} n {N} dim {DIM} arm {ARM} raw_mib {N * DIM * 4 / 1048576.0:.2f} {heap_seen} cpus_seen {len(os.sched_getaffinity(0))} affinity {sorted(os.sched_getaffinity(0))} nq {NQ} settle_s {SETTLE} file {adb.__file__}")
phase("engine_up", settle=True)

if mode == "build":
    import shutil
    shutil.rmtree(DBDIR, ignore_errors=True)
    db = adb.create_database(DBDIR); VSTR, ENGBUILD = engine_stamp(db)
    if os.environ.get("AMP_ENGINE_BUILD") and not ENGBUILD.startswith(os.environ["AMP_ENGINE_BUILD"]): die(f"CHECK FAIL ENGINE build {ENGBUILD!r} (version() = {VSTR})")
    print(f"INFO engine_version {VSTR}")
    db.command("sql", "CREATE DOCUMENT TYPE Memory"); db.command("sql", "CREATE PROPERTY Memory.id LONG"); db.command("sql", "CREATE PROPERTY Memory.embedding ARRAY_OF_FLOATS")
    phase("created", settle=True)
    hwm_reset(); phase("load_start"); t = P()
    # one 20000-row block at a time, plain file reads (never mmap: a mapping would count file pages into RssFile); the header is parsed per block (at most 50 times)
    def block(s, c):
        with open(os.path.join(DATA, "base.npy"), "rb") as f:
            ver = np.lib.format.read_magic(f); shape, fo, dt = np.lib.format.read_array_header_1_0(f) if ver == (1, 0) else np.lib.format.read_array_header_2_0(f)
            off = f.tell(); w = shape[1]; f.seek(off + s * w * 4); b = np.fromfile(f, dtype=np.float32, count=c * w).reshape(c, w)
        if DIM == w: return b
        x = b[:, :DIM].astype(np.float64); return (x / np.linalg.norm(x, axis=1, keepdims=True)).astype(np.float32)
    for s in range(0, N, 20000):
        c = min(20000, N - s); blk = block(s, c)
        db.insert_many("Memory", ({"id": s + i, "embedding": blk[i].tolist()} for i in range(c)))
    load_s = P() - t; phase("load_end"); print(f"RESULT load_s {load_s:.3f} s")
    if int(db.count_type("Memory")) != N: die("CHECK FAIL build: row count")
    if ARM == "G":
        hwm_reset(); phase("index_start"); t = P()
        db.command("sql", "CREATE INDEX ON Memory (embedding) LSM_VECTOR METADATA " + json.dumps({"dimensions": DIM, "similarity": "COSINE"}))
        create_s = P() - t; idx = db.schema.get_vector_index("Memory", "embedding"); st = idx.get_stats(); extra = 0.0
        if st.get("graphNodeCount", 0) < N: t2 = P(); idx.build_graph_now(); extra = P() - t2; st = idx.get_stats()
        phase("index_end"); print(f"RESULT index_create_s {create_s:.3f} s"); print(f"RESULT index_extra_build_s {extra:.3f} s"); print(f"RESULT build_s {create_s + extra:.3f} s")
        print("INFO stats " + json.dumps({k: st[k] for k in ("graphNodeCount", "graphState", "totalVectors", "graphRebuildCount") if k in st})); print("INFO metadata " + json.dumps(idx.get_metadata(), default=str)[:600])
        if st.get("graphNodeCount", 0) < N: die("CHECK FAIL build: graph smaller than N")
    phase("built", settle=True)
    db.close(); phase("closed", settle=True); print(f"CHECK ok build {N} {DIM} {ARM}", flush=True); os._exit(0)

# ---------------------------------------------------------------- query
EXACT = ARM == "X"
db = adb.open_database(DBDIR); VSTR, ENGBUILD = engine_stamp(db)
if os.environ.get("AMP_ENGINE_BUILD") and not ENGBUILD.startswith(os.environ["AMP_ENGINE_BUILD"]): die(f"CHECK FAIL ENGINE build {ENGBUILD!r} (version() = {VSTR})")
print(f"INFO engine_version {VSTR}")
bad = []
if int(db.count_type("Memory")) != N: bad.append("row count != N")
phase("opened", settle=True)
idx = None
if EXACT:
    mine = [r for r in db.query("sql", "SELECT FROM schema:indexes").to_list() if "Memory" in json.dumps(r, default=str)]
    print(f"INFO indexes on Memory: {len(mine)}")
    if mine: bad.append("the exact arm's database has an index")
else:
    idx = db.schema.get_vector_index("Memory", "embedding"); idx.warm_up(); st = idx.get_stats()
    print("INFO stats at open " + json.dumps({k: st[k] for k in ("graphNodeCount", "graphState", "totalVectors") if k in st}))
    if int(st.get("graphNodeCount", 0)) < N: bad.append("graph smaller than N at open")
if bad:
    for b in bad: print("CHECK FAIL SETTING " + b)
    os._exit(1)
phase("warmed", settle=True)
with open(os.path.join(DATA, "q.npy"), "rb") as f:
    ver = np.lib.format.read_magic(f); shape, fo, dt = np.lib.format.read_array_header_1_0(f) if ver == (1, 0) else np.lib.format.read_array_header_2_0(f)
    off = f.tell(); w = shape[1]; q = np.fromfile(f, dtype=np.float32, count=200 * w).reshape(200, w)
if DIM != w: x = q[:, :DIM].astype(np.float64); q = (x / np.linalg.norm(x, axis=1, keepdims=True)).astype(np.float32)
f32 = adb.to_java_float_array
QSQL = ("SELECT id, vectorCosineSimilarity(embedding, ?) AS s FROM Memory ORDER BY s DESC LIMIT 10" if EXACT else "SELECT id FROM (SELECT expand(vectorNeighbors('Memory[embedding]', ?, 10, { efSearch: 100 })))")
print("INFO query sql: " + QSQL)
def ask(qi): return [int(r["id"]) for r in db.query("sql", QSQL, f32(q[qi])).to_list()]
WARM = 100 if not EXACT else max(3, min(20, 2_000_000 // N))
for i in range(WARM): ask(100 + i % 100)          # untimed warm-up on queries 100..199; the timed queries are 0..NQ-1
hwm_reset(); phase("query_start"); lat = []; out = []; short = 0; c0 = time.process_time(); w0 = P()
for i in range(NQ):
    a = P(); ids = ask(i % 100); lat.append((P() - a) * 1e3); out.append(ids); short += len(ids) < 10
wall = P() - w0; cpu = time.process_time() - c0; phase("query_end")
lat = np.array(lat); print(f"RESULT q_p50_ms {np.percentile(lat, 50):.4g} ms"); print(f"RESULT q_p95_ms {np.percentile(lat, 95):.4g} ms"); print(f"RESULT q_mean_ms {lat.mean():.4g} ms"); print(f"RESULT queries {NQ} n")
print(f"RESULT cpu_cores_in_loop {cpu / wall:.3f} cores"); print(f"RESULT short_reads {short} queries")
with open(os.environ.get("AMP_IDS", DBDIR + ".ids.txt"), "w") as fo_: fo_.write("\n".join(",".join(map(str, r)) for r in out) + "\n")
phase("queried", settle=True)
db.close(); phase("closed", settle=True)
ok = short == 0 and len(out) == NQ
print(f"CHECK ok query {N} {DIM} {ARM}" if ok else f"CHECK FAIL query short_reads {short}", flush=True); os._exit(0 if ok else 1)
