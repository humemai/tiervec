# REMOVE WHEN: the exact-scan-microbench-20261106 study (README.md in the folder above) is reported or dropped.
# numpy_scan.py KIND N THREADS DIM BASE_NPY Q_NPY IDS_OUT: ONE process = one cell of the numpy arm. KIND = numpyb<B> (B = query batch size 1, 8 or 32). THREADS = BLAS threads (the shell sets
# OPENBLAS_NUM_THREADS, OMP_NUM_THREADS and MKL_NUM_THREADS to it BEFORE python starts, and this script fails the cell if threadpoolctl reports another count).
# REFERENCE YARDSTICK, NOT AN ArcadeDB PATH: it times only the brute-force scan over an array that is already in RAM. Getting the vectors out of ArcadeDB into numpy (the transfer) is NOT included.
# Same data as ScanBench.java: rows [0, N) of base.npy (first 768 coordinates renormalised in float64, then float32), queries = first 200 rows of q.npy treated the same way, top-10.
# Per timed step: scores = Q_batch @ X.T into a preallocated float32 (B, N) buffer (B = 1: matrix-vector product X @ q), then np.argpartition(scores, N - 10) and a sort of the 10 survivors.
#   cos: the base inverse norms (float32, N values) and the query norms are computed ONCE outside the timed loop; the timed step multiplies the (B, N) scores by the inverse norms in place (counted in the "score" part).
#   dot: no scaling.
# Latency per query for a batch cell = (time of the whole batch) / B, a per-batch figure divided by B (it is NOT the latency one caller would see: that is the batch time). Percentiles are over batches; B = 8 and 32 have at least 5 timed batches.
# Output lines on stdout: INFO / PHASE / RESULT / CHECK, same shape as ScanBench (RESULT <metric>_lat_p50_us etc.), plus RESULT <metric>_score_us_per_query, _topk_us_per_query, _batch_p50_us, _score_gbps, _ref_overlap10.
# Float64 reference check: the first 10 queries are also scored in float64 over all N rows (chunked) BEFORE timing; the top-10 ids of the timed run must overlap them at 0.95 or more (mean), else CHECK FAIL.
# WRITTEN 2026-11-07, run only through MEASURE-QUEUE.txt (quiet_build). Env: SB_MAXQ (default 1000 queries), SB_WARM_S (3), SB_BUDGET_S (8), the names ScanBench uses.
import gc
import json
import math
import os
import sys
import time

import numpy as np

K = 10
NQ = 200


def status(key):
    try:
        for line in open("/proc/self/status"):
            if line.startswith(key + ":"):
                return line.split(":", 1)[1].split()[0] if key != "Cpus_allowed_list" else line.split(":", 1)[1].strip()
    except OSError:
        pass
    return "NA"


def phase(name, do_gc=False):
    if do_gc:
        gc.collect()
    print(f"PHASE {name} epoch_ms {int(time.time() * 1000)} vmrss_kb {status('VmRSS')} rssanon_kb {status('RssAnon')} rssfile_kb {status('RssFile')} vmhwm_kb {status('VmHWM')} after_gc {1 if do_gc else 0}", flush=True)


def hwm_reset():
    try:
        with open("/proc/self/clear_refs", "w") as f:
            f.write("5")
    except OSError:
        pass


def load(path, n, dim):
    """rows [0, n) of a C-order little-endian float32 .npy, first dim coordinates, renormalised in float64 when dim != srcDim (as ScanBench.load). Plain reads, no mmap (page cache must not count as RssFile)."""
    with open(path, "rb", buffering=0) as f:
        ver = np.lib.format.read_magic(f)
        shape, fortran, dtype = (np.lib.format.read_array_header_1_0(f) if ver == (1, 0) else np.lib.format.read_array_header_2_0(f))
        if fortran or dtype != np.dtype("<f4") or len(shape) != 2:
            raise SystemExit(f"need little-endian float32 C order 2-D, got {shape} {dtype} fortran={fortran}")
        rows, src = shape
        if n > rows or dim > src:
            raise SystemExit(f"need {n} x {dim}, file has {rows} x {src}")
        off = f.tell()
        out = np.empty((n, dim), dtype=np.float32)
        chunk = 8192
        for s in range(0, n, chunk):
            c = min(chunk, n - s)
            buf = np.empty((c, src), dtype=np.float32)
            mv = memoryview(buf).cast("B")
            f.seek(off + s * src * 4)
            got = 0
            while got < len(mv):
                r = f.readinto(mv[got:])
                if not r:
                    raise SystemExit("short read")
                got += r
            if dim == src:
                out[s:s + c] = buf
            else:
                v = buf[:, :dim].astype(np.float64)
                nr = np.sqrt((v * v).sum(axis=1))
                out[s:s + c] = (v / nr[:, None]).astype(np.float32)
        return out


def info(kind, n, threads, dim, batch):
    print(f"INFO cell kind {kind} n {n} threads {threads} dim {dim} batch {batch} raw_mb {n * dim * 4 / 1048576.0}")
    print(f"INFO python {sys.version.split()[0]} executable {sys.executable}")
    print(f"INFO numpy {np.__version__}")
    try:
        cfg = np.show_config(mode="dicts")
        bl = cfg.get("Build Dependencies", {}).get("blas", {})
        print("INFO numpy_blas_build " + json.dumps({k: bl.get(k) for k in ("name", "version", "openblas configuration", "pc file directory")}))
        print("INFO numpy_simd " + json.dumps(cfg.get("SIMD Extensions", {})))
    except Exception as e:
        print(f"INFO numpy_config UNAVAILABLE {e!r}")
    print("INFO blas_env " + " ".join(f"{k}={os.environ.get(k)}" for k in ("OPENBLAS_NUM_THREADS", "OMP_NUM_THREADS", "MKL_NUM_THREADS", "OPENBLAS_CORETYPE")))
    print(f"INFO cpus_seen {os.cpu_count()} affinity {status('Cpus_allowed_list')} threads_in_process {status('Threads')}")
    try:
        for line in open("/proc/cpuinfo"):
            if line.startswith("model name"):
                print("INFO cpu_" + line.replace("\t", "").replace(": ", " ").strip())
                break
        for line in open("/proc/cpuinfo"):
            if line.startswith("flags") or line.startswith("Features"):
                import re
                print("INFO cpu_isa " + " ".join(x for x in line.split() if re.fullmatch(r"avx.*|fma|sse4.*|asimd|neon|sve.*|amx.*", x)) + " ")
                break
    except OSError:
        pass
    print("INFO scan_note reference yardstick over an array already in RAM; transfer out of ArcadeDB not included; preallocated float32 score buffer; cos = base inverse norms precomputed outside the timed loop")
    sys.stdout.flush()


def blas_threads_ok(threads):
    from threadpoolctl import threadpool_info
    infos = [d for d in threadpool_info() if d.get("user_api") == "blas"]
    print("INFO threadpool " + json.dumps([{k: d.get(k) for k in ("internal_api", "num_threads", "version", "architecture", "threading_layer")} for d in threadpool_info()]))
    if not infos:
        return None   # threadpoolctl found no BLAS library: recorded as -1, not a failure
    return all(d.get("num_threads") == threads for d in infos)


def topk(S, n):
    """S (B, N) float32 -> (B, K) row ids, best first."""
    part = np.argpartition(S, n - K, axis=1)[:, n - K:]
    sc = np.take_along_axis(S, part, axis=1)
    order = np.argsort(-sc, axis=1)
    return np.take_along_axis(part, order, axis=1)


def ref_ids(X, Q, n, nref=10, chunk=16384):
    """float64 brute force top-10 (cosine and dot, one pass) for the first nref queries, chunked so no float64 copy of X is held. Returns {"cos": [set], "dot": [set]}."""
    Qd = Q[:nref].astype(np.float64)
    Qc = Qd / np.sqrt(np.einsum("ij,ij->i", Qd, Qd))[:, None]
    best = {m: (np.zeros((nref, 0)), np.zeros((nref, 0), dtype=np.int64)) for m in ("cos", "dot")}
    for s in range(0, n, chunk):
        c = min(chunk, n - s)
        x = X[s:s + c].astype(np.float64)
        xn = np.sqrt(np.einsum("ij,ij->i", x, x))
        scores = {"dot": Qd @ x.T, "cos": (Qc @ x.T) / xn[None, :]}
        for m in ("cos", "dot"):
            sc = scores[m]
            cs = np.concatenate([best[m][0], sc], axis=1)
            ci = np.concatenate([best[m][1], np.broadcast_to(np.arange(s, s + c), sc.shape)], axis=1)
            kk = min(K, cs.shape[1])
            p = np.argpartition(-cs, kk - 1, axis=1)[:, :kk]
            best[m] = (np.take_along_axis(cs, p, axis=1), np.take_along_axis(ci, p, axis=1))
    return {m: [set(int(v) for v in best[m][1][i]) for i in range(nref)] for m in best}


def run(prefix, step, B, n, nq, ids_f, warm_s, budget_s, maxq, nbuf_note=None):
    """warm-up for warm_s seconds (at least 2 steps), then timed steps until ceil(maxq / B) batches or budget_s seconds (at least max(5, ceil(20 / B)) batches). step(j) -> (ids (B, K), score_ns, topk_ns)."""
    w0 = time.perf_counter_ns()
    w = 0
    while w < 2 or (time.perf_counter_ns() - w0) / 1e9 < warm_s:
        step(w)
        w += 1
    hwm_reset()
    phase(prefix + "_timed_start")
    maxb = max(1, math.ceil(maxq / B))
    minb = max(5, math.ceil(20 / B))
    tot, sc_t, tk_t = [], [], []
    first = {}
    cpu0 = time.process_time()
    s0 = time.perf_counter_ns()
    j = 0
    while j < maxb and ((time.perf_counter_ns() - s0) / 1e9 < budget_s or j < minb):
        a = time.perf_counter_ns()
        idsb, sn, tn = step(j)
        tot.append(time.perf_counter_ns() - a)
        sc_t.append(sn)
        tk_t.append(tn)
        for r in range(B):
            qi = (j * B + r) % nq
            if qi < 50 and qi not in first:
                first[qi] = [int(v) for v in idsb[r]]
        j += 1
    wall = time.perf_counter_ns() - s0
    cpu = time.process_time() - cpu0
    phase(prefix + "_timed_end")
    cnt = j
    queries = cnt * B
    lat = sorted(t / B for t in tot)
    def pct(v, p):
        return v[min(cnt - 1, int(math.floor(cnt * p)))]
    ssc = sorted(sc_t)
    stk = sorted(tk_t)
    btot = sorted(tot)
    print(f"RESULT {prefix}_queries {queries} n")
    print(f"RESULT {prefix}_batches {cnt} n")
    print(f"RESULT {prefix}_lat_p50_us {lat[cnt // 2] / 1e3} us")
    print(f"RESULT {prefix}_lat_p95_us {pct(lat, 0.95) / 1e3} us")
    print(f"RESULT {prefix}_lat_p99_us {pct(lat, 0.99) / 1e3} us")
    print(f"RESULT {prefix}_qps {queries / (wall / 1e9)} q/s")
    print(f"RESULT {prefix}_us_per_row_p50 {lat[cnt // 2] / 1e3 / n} us")
    print(f"RESULT {prefix}_cpu_s_per_query {cpu / queries} s")
    print(f"RESULT {prefix}_batch_p50_us {btot[cnt // 2] / 1e3} us")
    print(f"RESULT {prefix}_score_us_per_query {ssc[cnt // 2] / B / 1e3} us")
    print(f"RESULT {prefix}_topk_us_per_query {stk[cnt // 2] / B / 1e3} us")
    print(f"RESULT {prefix}_score_gbps {n * DIM * 4 / (ssc[cnt // 2] / 1e9) / 1e9} GB/s")
    print(f"RESULT {prefix}_threads {THREADS} n")
    for qi in sorted(first):
        ids_f.write(f"{prefix} {qi} {','.join(str(v) for v in first[qi])}\n")
    sys.stdout.flush()
    return queries >= 20, first


def main():
    global DIM, THREADS
    kind, n, THREADS, DIM = sys.argv[1], int(sys.argv[2]), int(sys.argv[3]), int(sys.argv[4])
    base_path, q_path, ids_out = sys.argv[5], sys.argv[6], sys.argv[7]
    if not kind.startswith("numpyb"):
        raise SystemExit(f"bad kind {kind}")
    B = int(kind[len("numpyb"):])
    maxq = int(os.environ.get("SB_MAXQ", "1000"))
    warm_s = float(os.environ.get("SB_WARM_S", "3"))
    budget_s = float(os.environ.get("SB_BUDGET_S", "8"))
    info(kind, n, THREADS, DIM, B)
    bt = blas_threads_ok(THREADS)
    ok = bt is not False
    print(f"INFO blas_threads_in_force_ok {-1 if bt is None else (1 if bt else 0)}")
    hwm_reset()
    phase("start")
    t0 = time.perf_counter()
    X = load(base_path, n, DIM)
    Q = load(q_path, NQ, DIM)
    print(f"INFO load_s {time.perf_counter() - t0}")
    phase("loaded_gc", True)
    # references and one-off preparation, all outside the timed loops
    refs = ref_ids(X, Q, n)
    phase("reference_gc", True)
    invn = (1.0 / np.sqrt(np.einsum("ij,ij->i", X, X, dtype=np.float64))).astype(np.float32)   # base inverse norms, once (cos arm)
    qn = np.sqrt(np.einsum("ij,ij->i", Q, Q, dtype=np.float64))
    Qcos = (Q / qn[:, None].astype(np.float32)).astype(np.float32)
    ar = np.arange(B)
    batches = {"dot": [np.ascontiguousarray(Q[(j * B + ar) % NQ]) for j in range(NQ)], "cos": [np.ascontiguousarray(Qcos[(j * B + ar) % NQ]) for j in range(NQ)]}
    S = np.empty((B, n), dtype=np.float32)
    XT = X.T
    phase("prepared_gc", True)
    ids_f = open(ids_out, "w")
    for metric in ("cos", "dot"):
        cos = metric == "cos"
        bl = batches[metric]
        def step(j, bl=bl, cos=cos):
            Qb = bl[j % NQ]
            a = time.perf_counter_ns()
            if B == 1:
                np.matmul(X, Qb[0], out=S[0])
            else:
                np.matmul(Qb, XT, out=S)
            if cos:
                S.__imul__(invn)
            b = time.perf_counter_ns()
            ids = topk(S, n)
            c = time.perf_counter_ns()
            return ids, b - a, c - b
        good, first = run(metric, step, B, n, NQ, ids_f, warm_s, budget_s, maxq)
        ok &= good
        ov = [len(set(first[i]) & refs[metric][i]) / K for i in range(10) if i in first]
        mean_ov = sum(ov) / len(ov) if ov else 0.0
        print(f"RESULT {metric}_ref_overlap10 {mean_ov} n")
        if mean_ov < 0.95:
            print(f"INFO ref_overlap_below_0.95 {metric} {mean_ov}")
            ok = False
    ids_f.close()
    phase("end_gc", True)
    print(f"CHECK ok {kind} n {n} t {THREADS} dim {DIM}" if ok else f"CHECK FAIL {kind}")
    sys.stdout.flush()
    sys.exit(0 if ok else 1)


if __name__ == "__main__":
    main()
