#!/usr/bin/env python3
"""REMOVE WHEN: the exact-vs-graph-agent-memory-20261101 study (README.md here) is reported or dropped.
am_exact.py data|build|run: the agent-memory workload of ../agent-memory-20261028/am.py (same data, same plan seed, same turn structure) with three arms: G (LSM_VECTOR graph, explicit build_graph_now() at idle every AM_M turns), X (exact scan, no vector index),
Z (= G, A/A). Works on both packages (`import arcadedb`: arcadedb-jvm or native arcadedb, engine e353330c5c, bindings dd45b53947). ONE fresh process per call. WRITTEN 2026-11-01, NOT RUN.
  am_exact.py data OUTDIR N0LIST TMAX QS   UNTIMED. insert stream (rows 100000.. of the 1536-d 1M cell, first 768 coordinates, L2-renormalised in float64, stored float32), query set (first QS rows of q.npy), plan (seed 20261028, as the old study),
                                           exact truth pieces (top-10 of every set query over base[:N0] for each N0, similarity of every insert to every set query). Identical to am.py data.
  am_exact.py build DBDIR N0 MBR           UNTIMED. type Memory (id LONG, embedding ARRAY_OF_FLOATS), N0 rows; MBR >= 0: CREATE INDEX LSM_VECTOR METADATA {dimensions 768, similarity COSINE[, mutationsBeforeRebuild MBR]} (graph built by CREATE INDEX);
                                           MBR = -1: no index at all (the X arm's database).
  am_exact.py run UNIT ARM DBDIR           the workload on a COPY of a prebuilt database: T turns, each = 1 INSERT (own transaction) + QPT queries (the first asks for the vector just inserted; the others come from the fixed set by plan.npy).
                                           G/Z query: SELECT id FROM (SELECT expand(vectorNeighbors('Memory[embedding]', ?, 10, { efSearch: EF }))).  X query: SELECT id, vectorCosineSimilarity(embedding, ?) AS s FROM Memory ORDER BY s DESC LIMIT 10
                                           (engine function vector.cosineSimilarity, alias vectorCosineSimilarity: SQLFunctionVectorCosineSimilarity.java:44-64 at e353330c5c; a scan, the type has no index). Prints INFO / RESULT / SUMMARY / CHECK lines; exit 1 unless CHECK ok.
Env (run): AM_PREP, AM_T, AM_POLL, AM_QPT, AM_EF, AM_HEAP, AM_WALLCAP, AM_WHEEL, AM_PKG (jvm|native: must equal the package that imports), AM_M (turns between explicit builds), AM_INSBASE, AM_ENGINE_BUILD."""
import json, os, sys, time
import numpy as np
P = time.perf_counter
mode = sys.argv[1]
INSBASE = int(os.environ.get("AM_INSBASE", "100000")); DIM = 768


def topk(Q, X, k=10, chunk=20000):
    bs = np.full((len(Q), k), -np.inf, np.float32); bi = np.full((len(Q), k), -1, np.int64)
    for s in range(0, len(X), chunk):
        S = Q @ np.asarray(X[s:s + chunk], dtype=np.float32).T
        ids = np.broadcast_to(np.arange(s, s + S.shape[1], dtype=np.int64)[None, :], S.shape)
        cs = np.concatenate([bs, S], 1); ci = np.concatenate([bi, ids], 1)
        o = np.argpartition(-cs, k - 1, axis=1)[:, :k]
        bs = np.take_along_axis(cs, o, 1); bi = np.take_along_axis(ci, o, 1)
    o = np.argsort(-bs, 1)
    return np.take_along_axis(bi, o, 1), np.take_along_axis(bs, o, 1)


if mode == "data":
    out, n0s, tmax, qs = sys.argv[2], [int(x) for x in sys.argv[3].split(",")], int(sys.argv[4]), int(sys.argv[5])
    d768, d1536 = os.environ["AM_DATA768"], os.environ["AM_DATA1536M"]; qpt = int(os.environ.get("AM_QPT", "4"))
    os.makedirs(out, exist_ok=True)
    B = np.load(os.path.join(d768, "base.npy"), mmap_mode="r"); Q = np.ascontiguousarray(np.load(os.path.join(d768, "q.npy"), mmap_mode="r")[:qs], dtype=np.float32)
    W = np.load(os.path.join(d1536, "base.npy"), mmap_mode="r")
    def trunc(rows):
        x = np.asarray(rows[:, :DIM], dtype=np.float64); return (x / np.linalg.norm(x, axis=1, keepdims=True)).astype(np.float32)
    chk = trunc(W[:200]); dev = float(np.abs(chk - np.asarray(B[:200], dtype=np.float32)).max())
    print(f"INFO truncation check: max |truncated 1536-d row - 768-d prep row| over rows 0..199 = {dev:.2e}")
    if dev > 1e-5: print("CHECK FAIL data: the truncation does not reproduce the 768-d prep"); sys.exit(1)
    if INSBASE + tmax > len(W): print("CHECK FAIL data: not enough source rows"); sys.exit(1)
    ins = trunc(W[INSBASE:INSBASE + tmax]); np.save(f"{out}/ins768.npy", ins); np.save(f"{out}/qset.npy", Q)
    plan = np.random.default_rng(20261028).integers(0, qs, size=(tmax, qpt - 1)).astype(np.int32); np.save(f"{out}/plan.npy", plan)
    np.save(f"{out}/ins_sims.npy", (Q @ ins.T).astype(np.float32))
    for n0 in n0s:
        if n0 > len(B) or n0 > INSBASE: print("CHECK FAIL data: N0 > preload source"); sys.exit(1)
        ti, ts = topk(Q, B[:n0]); np.savez(f"{out}/pre_top_{n0}.npz", ids=ti, sims=ts)
        print(f"INFO pre_top_{n0}: top-10 of {qs} set queries over rows 0..{n0 - 1}, mean best similarity {float(ts[:, 0].mean()):.4f}")
    json.dump({"qs": qs, "tmax": tmax, "qpt": qpt, "insbase": INSBASE, "n0s": n0s, "plan_seed": 20261028}, open(f"{out}/data.json", "w"))
    print(f"DATA DONE {out} tmax {tmax} qs {qs} qpt {qpt}"); sys.exit(0)

import importlib.metadata as md, re
import arcadedb as adb
# ONE code path for both packages (as am.py of the old study): `import arcadedb` is the JVM package (arcadedb-jvm, JPype) or the native one (arcadedb, GraalVM native image); adb.__backend__ says which engine runs.
KIND = adb.__backend__
HEAP = os.environ.get("AM_HEAP", "4g")
if os.environ.get("AM_PKG") and os.environ["AM_PKG"] != KIND: print(f"CHECK FAIL PKG imported package kind {KIND} != {os.environ['AM_PKG']}"); sys.exit(1)
DIST = "arcadedb-jvm" if KIND == "jvm" else "arcadedb"
if KIND == "jvm":
    from arcadedb.jvm import start_jvm
    start_jvm(heap_size=HEAP)
else:
    os.environ["ARCADEDB_NATIVE_ISOLATE_ARGS"] = f"-Xmx{HEAP}"    # the native bindings' heap knob (lib.py reads it when the isolate is created): the same 4 GB as the JVM
VER = md.version(DIST)
KEYS = {"par": "arcadedb.vectorIndex.graphBuildParallelism", "ratio": "arcadedb.vectorIndex.rebuildGraphRatio", "delta": "arcadedb.vectorIndex.maxDeltaScanRatio", "maxp": "arcadedb.vectorIndex.maxPendingMutations"}   # all SCOPE.DATABASE at e353330c5c


def engine_stamp(db):
    """(version string, build number) of the engine behind db, through SQL version(): '<version> (build <buildNumber>/<timestamp>/<branch>)'. Same call on both packages."""
    v = str(db.query("sql", "SELECT version() AS v").to_list()[0]["v"]); m = re.search(r"\(build ([^/)]*)/", v)
    return v, (m.group(1).strip() if m else "")


def settings_in_force(db):
    """The four vector-index settings as the open database reads them (SELECT settings FROM schema:database): {short name: value}."""
    row = db.query("sql", "SELECT settings FROM schema:database").to_list()[0]
    by = {s["key"]: s["value"] for s in row["settings"]}
    return {k: by[full] for k, full in KEYS.items()}


def die(msg):
    print(msg); sys.stdout.flush(); os._exit(1)

if mode == "build":
    dbdir, n0, mbr = sys.argv[2], int(sys.argv[3]), int(sys.argv[4])
    B = np.load(os.path.join(os.environ["AM_DATA768"], "base.npy"), mmap_mode="r")
    import shutil
    shutil.rmtree(dbdir, ignore_errors=True)
    db = adb.create_database(dbdir)
    VSTR, ENGBUILD = engine_stamp(db)
    if os.environ.get("AM_ENGINE_BUILD") and not ENGBUILD.startswith(os.environ["AM_ENGINE_BUILD"]): die(f"CHECK FAIL ENGINE build {ENGBUILD!r} != {os.environ['AM_ENGINE_BUILD']} (version() = {VSTR})")
    db.command("sql", "CREATE DOCUMENT TYPE Memory"); db.command("sql", "CREATE PROPERTY Memory.id LONG"); db.command("sql", "CREATE PROPERTY Memory.embedding ARRAY_OF_FLOATS")
    t = P()
    for s in range(0, n0, 20000):
        blk = np.asarray(B[s:min(n0, s + 20000)], dtype=np.float32)
        db.insert_many("Memory", ({"id": s + i, "embedding": blk[i].tolist()} for i in range(len(blk))))
    load_s = P() - t; create_s = 0.0; extra = 0.0; st = {}
    if mbr >= 0:
        meta = {"dimensions": DIM, "similarity": "COSINE"}
        if mbr: meta["mutationsBeforeRebuild"] = mbr
        t = P(); db.command("sql", "CREATE INDEX ON Memory (embedding) LSM_VECTOR METADATA " + json.dumps(meta)); create_s = P() - t
        idx = db.schema.get_vector_index("Memory", "embedding"); st = idx.get_stats()
        if st.get("graphNodeCount", 0) < n0:
            t = P(); idx.build_graph_now(); extra = P() - t; st = idx.get_stats()
    print(f"\nINFO build n0 {n0} mbr {mbr} wheel {DIST} {VER} pkg {KIND} engine_build {ENGBUILD} load_s {load_s:.1f} create_index_s {create_s:.1f} extra_build_s {extra:.1f} count {db.count_type('Memory')}")
    print("INFO stats " + json.dumps({k: st[k] for k in ("graphNodeCount", "graphState", "graphRebuildCount", "asyncRebuildInProgress", "effectiveMutationsThreshold", "deltaVectorsCount", "mutationsSinceRebuild") if k in st}))
    if db.count_type("Memory") != n0 or (mbr >= 0 and st.get("graphNodeCount", 0) < n0): print("CHECK FAIL build: count or graph size wrong"); sys.exit(1)
    db.close(); print(f"CHECK ok build {n0} {mbr}"); sys.stdout.flush(); os._exit(0)

# ---------------------------------------------------------------- run
UNIT, ARM, DBDIR = sys.argv[2], sys.argv[3], sys.argv[4]; N0 = int(UNIT[1:])
ARMS = {"G": {"delta": 0.0, "explicit": True}, "Z": {"delta": 0.0, "explicit": True}, "X": {"exact": True}}
cfg = ARMS[ARM]; EXACT = bool(cfg.get("exact")); PREP = os.environ["AM_PREP"]; T = int(os.environ["AM_T"]); POLL = int(os.environ.get("AM_POLL", "10"))
QPT = int(os.environ.get("AM_QPT", "4")); EF = int(os.environ.get("AM_EF", "100")); WALLCAP = float(os.environ.get("AM_WALLCAP", "10800")); M = int(os.environ.get("AM_M", "1000"))
if os.environ.get("AM_WHEEL") and VER != os.environ["AM_WHEEL"]: print(f"CHECK FAIL WHEEL {VER} != {os.environ['AM_WHEEL']}"); sys.exit(1)
db = adb.open_database(DBDIR)
VSTR, ENGBUILD = engine_stamp(db)
if os.environ.get("AM_ENGINE_BUILD") and not ENGBUILD.startswith(os.environ["AM_ENGINE_BUILD"]): die(f"CHECK FAIL ENGINE build {ENGBUILD!r} != {os.environ['AM_ENGINE_BUILD']} (version() = {VSTR})")
# G / Z: automatic rebuilds off. The database variant carries mutationsBeforeRebuild = 1e9 (the floor wins) and maxDeltaScanRatio = 0 (ALTER DATABASE, DATABASE scope) switches off the second trigger: the old study's `explicit` arm, same read-back.
for k, full in KEYS.items():
    if k in cfg:
        rs = db.command("sql", f"ALTER DATABASE `{full}` {cfg[k]}"); r = rs.to_list() if rs is not None else []
        print(f"INFO ALTER DATABASE {full} {cfg[k]} -> newValue {r[0].get('newValue') if r else None}")
sif = settings_in_force(db)
rb_par, rb_ratio, rb_delta, rb_maxp = int(float(sif["par"])), float(sif["ratio"]), float(sif["delta"]), int(float(sif["maxp"]))
if KIND == "jvm":
    import jpype
    rt = jpype.JClass("java.lang.Runtime").getRuntime(); heap_seen = f"heap_max_mb {int(rt.maxMemory()) // 1048576} cpus_seen {int(rt.availableProcessors())}"
else:
    heap_seen = f"heap_requested -Xmx{HEAP} (native: the isolate reports no max, set through ARCADEDB_NATIVE_ISOLATE_ARGS) cpus_seen {len(os.sched_getaffinity(0))}"
print(f"\nINFO wheel {DIST} {VER} pkg {KIND} engine_build {ENGBUILD} engine_version {VSTR} backend {adb.__backend__} file {adb.__file__} unit {UNIT} arm {ARM} cfg {json.dumps(cfg)} {heap_seen} T {T} poll {POLL} qpt {QPT} ef {EF} M {M}")
print(f"INFO config in force ({KIND}, read back through SQL): graphBuildParallelism {rb_par} (0 = auto = cores - 1) rebuildGraphRatio {rb_ratio:.3f} maxDeltaScanRatio {rb_delta:.2f} maxPendingMutations {rb_maxp}")
bad = []
if "delta" in cfg and abs(rb_delta - cfg["delta"]) > 1e-6: bad.append(f"maxDeltaScanRatio {rb_delta} != {cfg['delta']}")
ins = np.load(f"{PREP}/ins768.npy"); plan = np.load(f"{PREP}/plan.npy"); qset = np.load(f"{PREP}/qset.npy"); pre = np.load(f"{PREP}/pre_top_{N0}.npz"); isims = np.load(f"{PREP}/ins_sims.npy")
if len(ins) < T or len(plan) < T: print("CHECK FAIL data shorter than T"); sys.exit(1)
if int(db.count_type("Memory")) != N0: bad.append(f"Memory holds {db.count_type('Memory')} rows != {N0}")
idx = None; base_cnt = 0
if EXACT:
    # the exact arm must scan: the type must carry no index at all (nothing for the planner to pick), and the plan is printed once (untimed)
    rows = db.query("sql", "SELECT FROM schema:indexes").to_list()
    mine = [r for r in rows if "Memory" in json.dumps(r, default=str)]
    print(f"INFO indexes on Memory: {len(mine)}")
    if mine: bad.append(f"the exact arm's database has {len(mine)} index(es) on Memory")
else:
    idx = db.schema.get_vector_index("Memory", "embedding"); idx.warm_up()
    m0 = idx.get_metadata(); s0 = idx.get_stats(); base_cnt = int(s0.get("graphRebuildCount", 0)); floor = int(m0["mutations_before_rebuild"])
    print("INFO metadata " + json.dumps({k: m0[k] for k in ("quantization", "max_connections", "beam_width", "mutations_before_rebuild", "ef_search") if k in m0}))
    print("INFO stats at open " + json.dumps({k: s0[k] for k in ("graphNodeCount", "graphState", "graphRebuildCount", "asyncRebuildInProgress", "effectiveMutationsThreshold", "mutationsSinceRebuild", "deltaVectorsCount", "totalVectors") if k in s0}))
    if floor < 10 ** 9: bad.append(f"mutations_before_rebuild {floor} < 1e9: the database is not the `inf` variant")
    if int(s0.get("totalVectors", 0)) < N0: bad.append(f"index holds {s0.get('totalVectors')} < {N0} vectors")
    if int(s0.get("graphNodeCount", 0)) < N0: bad.append(f"graph holds {s0.get('graphNodeCount')} < {N0} nodes at open")
if bad:
    for b in bad: print("CHECK FAIL SETTING " + b)
    sys.stdout.flush(); os._exit(1)
f32 = adb.to_java_float_array
INS = "INSERT INTO Memory SET id = ?, embedding = ?"
QSQL = ("SELECT id, vectorCosineSimilarity(embedding, ?) AS s FROM Memory ORDER BY s DESC LIMIT 10" if EXACT
        else f"SELECT id FROM (SELECT expand(vectorNeighbors('Memory[embedding]', ?, 10, {{ efSearch: {EF} }})))")
print("INFO query sql: " + QSQL)
def ask(jv): return [int(r["id"]) for r in db.query("sql", QSQL, jv).to_list()]
if EXACT:
    try:
        pl = db.query("sql", "EXPLAIN " + QSQL, f32(qset[0])).to_list()
        print("INFO plan: " + json.dumps(pl[0].get("executionPlanAsString", pl[0]) if pl else None, default=str)[:1800])
    except Exception as e:   # the plan text is information only; a failure to print it is not a failure of the arm
        print(f"INFO plan unavailable: {type(e).__name__}: {str(e)[:200]}")
WARM = 200 if not EXACT else max(5, min(200, 2_000_000 // N0))   # untimed JIT warm-up of the query path; the exact scan is costly per query, so fewer at large N0 (200 / 66 / 20)
for i in range(WARM): ask(f32(qset[i % len(qset)]))
qlat = np.full((T, QPT), np.nan); inslat = np.full(T, np.nan); ret = {}; miss = 0; short = 0
builds = []; polls_ms = []; stall = 0.0; capped = False; auto_seen = 0; t = 0
cpu0, w0 = time.process_time(), P()
while t < T:
    if P() - w0 > WALLCAP: capped = True; break
    if not EXACT and t > 0 and t % M == 0:           # idle point: the agent is between turns, the build blocks it (outside the query timers, inside loop_wall_s)
        b0, c0 = P(), time.process_time(); idx.build_graph_now(); bd = P() - b0; stall += bd
        builds.append({"turn": t, "s": round(bd, 3), "cpu_cores": round((time.process_time() - c0) / bd, 2)})
    if not EXACT and t % POLL == 0:                  # stats poll outside the timers: an automatic rebuild in progress is a protocol failure of G / Z
        p0 = P(); st = idx.get_stats(); polls_ms.append((P() - p0) * 1e3); auto_seen += int(st.get("asyncRebuildInProgress", 0))
    jv = f32(ins[t]); jq = [f32(qset[int(plan[t, j])]) for j in range(QPT - 1)]; gid = INSBASE + t
    a = P()
    with db.transaction(): db.command("sql", INS, gid, jv)
    inslat[t] = (P() - a) * 1e3
    a = P(); ids = ask(jv); qlat[t, 0] = (P() - a) * 1e3
    if gid not in ids: miss += 1
    if len(ids) < 10: short += 1
    for j in range(QPT - 1):
        a = P(); ids = ask(jq[j]); qlat[t, j + 1] = (P() - a) * 1e3; ret[(t, j)] = ids
        if len(ids) < 10: short += 1
    t += 1
loop_wall = P() - w0; cpu = time.process_time() - cpu0; nturn = t
fin = idx.get_stats() if idx is not None else {}
rss = __import__("resource").getrusage(__import__("resource").RUSAGE_SELF).ru_maxrss / 1024.0
final_cnt = int(fin.get("graphRebuildCount", 0))
# ---- after the loop (untimed): recall against the exact top-10 of the LIVE set (numpy truth, the same for every arm)
rec = np.full((nturn, QPT - 1), np.nan)
for (tt, j), ids in ret.items():
    qi = int(plan[tt, j]); s = isims[qi, :tt + 1]; kk = min(10, len(s)); o = np.argpartition(-s, kk - 1)[:kk] if len(s) > kk else np.arange(len(s))
    cs = np.concatenate((pre["sims"][qi], s[o])); ci = np.concatenate((pre["ids"][qi], INSBASE + o)); truth = set(int(x) for x in ci[np.argsort(-cs)[:10]])
    rec[tt, j] = len(truth & set(ids)) / 10.0
def pc(a, q): a = a[~np.isnan(a)]; return float(np.percentile(a, q)) if len(a) else float("nan")
qa = qlat[:nturn].ravel(); turn = inslat[:nturn] + np.nansum(qlat[:nturn], 1)
rows_end = N0 + nturn; rows_avg = N0 + nturn / 2.0
R = [("q_p50_ms", pc(qa, 50), "ms"), ("q_p95_ms", pc(qa, 95), "ms"), ("q_p99_ms", pc(qa, 99), "ms"), ("q_mean_ms", float(np.nanmean(qa)), "ms"),
     ("ins_p50_ms", pc(inslat[:nturn], 50), "ms"), ("ins_p99_ms", pc(inslat[:nturn], 99), "ms"), ("turn_p50_ms", pc(turn, 50), "ms"), ("turn_p99_ms", pc(turn, 99), "ms"),
     ("recall10", float(np.nanmean(rec)), "frac"), ("ryw_miss", float(miss), "turns"), ("short_reads", float(short), "queries"), ("rebuilds", float(final_cnt - base_cnt), "count"),
     ("explicit_builds", float(len(builds)), "count"), ("stall_s", stall, "s"), ("loop_wall_s", loop_wall, "s"), ("cpu_s", cpu, "s"), ("cpu_cores", cpu / loop_wall, "cores"), ("rss_mb", rss, "MB"),
     ("turns", float(nturn), "turns"), ("rows_end", float(rows_end), "rows"), ("capped", float(capped), "flag")]
if EXACT: R.append(("x_us_per_row", pc(qa, 50) * 1e3 / rows_avg, "us"))   # median query time over the mean row count of the loop: the per-row cost of the SQL scan
if polls_ms: R.append(("poll_ms_median", float(np.median(polls_ms)), "ms"))
for k, v, u in R: print(f"RESULT {k} {v:.6g} {u}")
print("INFO explicit builds " + json.dumps(builds)); print("INFO stats at end " + json.dumps({k: fin[k] for k in ("graphNodeCount", "graphState", "graphRebuildCount", "asyncRebuildInProgress", "mutationsSinceRebuild", "deltaVectorsCount", "totalVectors") if k in fin}))
d = dict((k, v) for k, v, _ in R)
print(f"SUMMARY {UNIT} {ARM} q_p50 {d['q_p50_ms']:.2f} q_p99 {d['q_p99_ms']:.2f} ins_p99 {d['ins_p99_ms']:.2f} recall {d['recall10']:.4f} ryw_miss {miss} short {short} builds {len(builds)} stall_s {stall:.1f} cpu_cores {d['cpu_cores']:.2f} wall_s {loop_wall:.0f} rss_mb {rss:.0f}")
ok = True
if capped: print("CHECK FAIL CAPPED: the wall cap was hit before turn T"); ok = False
if nturn < T: print("CHECK FAIL fewer turns than T"); ok = False
if not ret or sum(len(v) for v in ret.values()) == 0: print("CHECK FAIL EMPTY: no query returned a row"); ok = False
if EXACT:
    if miss or short: print(f"CHECK FAIL EXACT: the exact scan missed its own vector in {miss} turn(s) or returned short reads in {short} queries"); ok = False
    if d["recall10"] < 0.99: print(f"CHECK FAIL EXACT: recall10 {d['recall10']:.4f} < 0.99 against the numpy truth (an exact scan must be 1.0 up to float32 ties)"); ok = False
else:
    want = (T - 1) // M
    if len(builds) != want: print(f"CHECK FAIL EXPLICIT: {len(builds)} explicit builds, expected {want} (T {T}, M {M})"); ok = False
    if auto_seen: print(f"CHECK FAIL EXPLICIT: an automatic rebuild was in progress at {auto_seen} poll(s)"); ok = False
    if final_cnt - base_cnt < len(builds): print(f"CHECK FAIL EXPLICIT: graphRebuildCount rose by {final_cnt - base_cnt} for {len(builds)} build_graph_now() calls (the call did not rebuild)"); ok = False
    if builds and int(fin.get("graphNodeCount", 0)) < N0 + builds[-1]["turn"]: print(f"CHECK FAIL EXPLICIT: graphNodeCount {fin.get('graphNodeCount')} < {N0 + builds[-1]['turn']} after the last build (the graph did not grow)"); ok = False
if ok: print(f"CHECK ok {UNIT}.{ARM}")
sys.stdout.flush(); os._exit(0 if ok else 1)
