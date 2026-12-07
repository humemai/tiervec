"""YARDSTICK arm: C++ and Rust libraries (hnswlib, FAISS, LanceDB) driven from Python. NOT an ArcadeDB path. Same datasets, same ground truth files and same jsonl row format as the Java harness.

Run (uv only, one process, single thread where the API allows):
  uv run --no-project --with numpy --with hnswlib --with faiss-cpu --with lancedb python -I yardstick.py --dataset sift128 --n 20000 --libs hnswlib,faiss-hnsw,faiss-flat --M 16 --efc 200

Libraries (--libs, comma separated):
  hnswlib          HNSW, sweep efSearch
  faiss-hnsw       IndexHNSWFlat, sweep efSearch
  faiss-flat       IndexFlatL2 / IndexFlatIP, exact, no sweep
  faiss-ivfflat    IndexIVFFlat, nlist = round(4*sqrt(n)), sweep nprobe
  faiss-ivfpq      IndexIVFPQ, same nlist, PQ m = dim/4 (4 dimensions per sub-vector, so dim is divisible), nbits 8, sweep nprobe
  faiss-ivfsq      IndexIVFScalarQuantizer QT_8bit, same nlist, sweep nprobe
  lancedb-ivfpq    LanceDB IVF_PQ (num_partitions = nlist, num_sub_vectors = dim/4, sample_rate = n // nlist so that Lance trains the requested number of partitions), sweep nprobes x refine_factor (none, 10)
  lancedb-ivfhnswsq LanceDB IVF_HNSW_SQ (same num_partitions and sample_rate; HNSW m and ef_construction at the Lance defaults, recorded in the row)
HNSW M and efConstruction default to the graph tier's defaults (GraphIndex.Params.defaults(): M 16, efConstruction 200); --M 32 --efc 100 gives the ArcadeDB (jvector) build parameters.
Sweeps: --efs for the HNSW libs, --nprobes for the IVF libs.

Fairness fixes after the first digest (harness tag own-vector-20261107-fix1, written into every row; old rows stay in the file under the old tag):
  - FAISS IVF kept its quantizer as an attribute of the SWIG index, which SWIG refuses (AttributeError, every IVF arm was a skip). The reference now lives in a module-level list (_KEEP).
  - A skip is loud (a LOUD line on stderr) and a run in which EVERY attempt of a class skipped (faiss-ivf, lancedb, hnswlib, faiss) exits 3 after the other libs ran.
  - LanceDB trains min(requested, rows // sample_rate) IVF partitions (390 = 100000 // 256 of the 1265 requested at the default sample_rate 256). sample_rate is now n // nlist, the
    Lance log line "training X of the Y requested IVF partitions" is parsed and the requested and trained counts go into every row (partitions_requested, partitions_trained,
    partitions_source); a reduced count is a LOUD line. FAISS trains the same nlist on the same rows.
  - LanceDB prints one Rust deprecation warning per query (72000 lines per log) because select(["id"]) drops `_distance`: the query now selects id and _distance (a probe query decides;
    the row says which columns, select_cols). The Rust log goes to the OS-level stderr, so the lancedb search phase runs with fd 2 captured: the lines are counted and summarised in a note row,
    non-deprecation lines are replayed to stderr, a nonzero deprecation count is a LOUD line. The create_index call uses the unified (non-deprecated) API.
  - Every row carries the observed CPU affinity (os.sched_getaffinity(0), next to cpus = os.cpu_count()), the package versions, the cosine handling, cpu_over_wall (process CPU seconds over wall
    seconds of the timed passes; 1.0 means one core) and os_threads (OS threads of the process). A run_header row at the start of each process has the same environment fields plus the
    thread environment variables and the library read-backs (FAISS omp_get_max_threads, hnswlib num_threads; LanceDB has no read-back API, so only the environment and cpu_over_wall speak).
  - Cosine data runs as inner product in hnswlib and FAISS. The unit norm is verified (max |norm - 1| over base and queries, tolerance 1e-3); if it fails the vectors are normalized in the
    yardstick and the row says so (cosine_handling).
Thread counts: OMP_NUM_THREADS=1 is set before the imports, hnswlib set_num_threads(1), faiss omp_set_num_threads(1). LanceDB: LANCE_CPU_THREADS=1 and RAYON_NUM_THREADS=1 are set before the
import (the Rust runtime reads them); the effect is judged from cpu_over_wall and os_threads.
Latency: one call per query (batch of one) from Python, so the figures include the Python call overhead (a few microseconds; for LanceDB the query builder and Arrow conversion, tens to hundreds of
microseconds), warm (one untimed pass), 3 timed passes, p50 and p99 over all samples.
Memory: RSS (VmRSS) delta around the build, taken after gc.collect() with the dataset already loaded, as the Java side takes heap delta after a full GC with the dataset loaded. The difference:
the Java figure counts live Java heap only (not native or off-heap memory, not the JVM itself), this one counts all resident process memory, including allocator retention and page cache of mapped
files, so it can only overstate. LanceDB keeps its data on disk (a temp dir under .../own-vector-20261107/lance/, removed at the end), so its RSS delta is not comparable to an in-memory index.
Synthetic datasets are not supported here (the Java generator is not reproduced in Python). Ground truth: the file the Java harness wrote (run `Bench gt` first): top 100, big-endian int32.
"""
import argparse
import contextlib
import gc
import importlib.metadata
import json
import math
import os
import re
import shutil
import sys
import tempfile
import time
import warnings

os.environ.setdefault("OMP_NUM_THREADS", "1")
os.environ.setdefault("OPENBLAS_NUM_THREADS", "1")
os.environ.setdefault("LANCE_CPU_THREADS", "1")
os.environ.setdefault("RAYON_NUM_THREADS", "1")
# LanceDB's own create_index deprecation text and any Python-side deprecation from the lancedb package: not part of the measurement
warnings.filterwarnings("ignore", message=r".*create_index\(\) API.*deprecated.*", category=DeprecationWarning)
warnings.filterwarnings("ignore", category=DeprecationWarning, module=r"lancedb(\..*)?$")
import numpy as np  # noqa: E402

HARNESS_TAG = "own-vector-20261107-fix1"
THREAD_ENV = ("OMP_NUM_THREADS", "OPENBLAS_NUM_THREADS", "LANCE_CPU_THREADS", "RAYON_NUM_THREADS")
DATA_ROOT = os.environ.get("OWNVEC_DATA", "~/build-scratch/vector-quant-screen/data")
GT_DIR = os.environ.get("OWNVEC_GT", "~/build-scratch/own-vector-20261107/gt")
RESULTS = os.environ.get("OWNVEC_RESULTS", "~/build-scratch/own-vector-20261107/results")
LANCE_DIR = os.environ.get("OWNVEC_LANCE", "~/build-scratch/own-vector-20261107/lance")
DIRS = {"sift128": "sift128-100000", "dbpedia768": "dbpedia-openai3-768-100000", "dbpedia1536": "dbpedia-openai3-1536-100000"}
LABEL = "C++ or Rust library via Python, not an ArcadeDB path"
_KEEP = []  # Python-side references that must outlive their FAISS index (the IVF quantizer): SWIG refuses an attribute on the index object


def rss_mb():
    with open("/proc/self/status") as f:
        for line in f:
            if line.startswith("VmRSS"):
                return int(line.split()[1]) / 1024.0


def os_threads():
    with open("/proc/self/status") as f:
        for line in f:
            if line.startswith("Threads:"):
                return int(line.split()[1])
    return -1


def affinity():
    """the CPU set this process may run on (os.sched_getaffinity), as '8-11' style ranges, and its size"""
    try:
        cpus = sorted(os.sched_getaffinity(0))
    except AttributeError:
        return "unavailable", 0
    ranges = []
    for c in cpus:
        if ranges and c == ranges[-1][1] + 1:
            ranges[-1][1] = c
        else:
            ranges.append([c, c])
    return ",".join(str(a) if a == b else "%d-%d" % (a, b) for a, b in ranges), len(cpus)


def pkg_version(*names):
    for nm in names:
        try:
            return importlib.metadata.version(nm)
        except importlib.metadata.PackageNotFoundError:
            continue
    return "not installed"


def env_info():
    aff, naff = affinity()
    return {"python": sys.version.split()[0], "numpy": np.__version__, "hnswlib": pkg_version("hnswlib"), "faiss": pkg_version("faiss-cpu", "faiss"),
            "lancedb": pkg_version("lancedb"), "pyarrow": pkg_version("pyarrow"), "cpus": os.cpu_count(), "affinity": aff, "affinity_n": naff,
            "thread_env": " ".join("%s=%s" % (k, os.environ.get(k, "unset")) for k in THREAD_ENV)}


def header():
    model, isa = "unknown", []
    with open("/proc/cpuinfo") as f:
        for line in f:
            if line.startswith("model name") and model == "unknown":
                model = line.split(":", 1)[1].strip()
            if line.startswith("flags"):
                isa = [x for x in line.split(":", 1)[1].split() if x in ("avx2", "fma") or x.startswith("avx512")]
                break
    return dict({"cmd": "header", "harness": HARNESS_TAG, "cpu": model, "isa": " ".join(isa) or "no avx2/avx512/fma", "kernel": os.uname().release,
                 "yardstick": True, "ts": time.strftime("%Y-%m-%dT%H:%M:%S%z")}, **env_info())


def emit(path, row):
    row.setdefault("harness", HARNESS_TAG)
    print(json.dumps(row), flush=True)
    new = not os.path.exists(path)
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "a") as f:
        if new:
            f.write(json.dumps(header()) + "\n")
        f.write(json.dumps(row) + "\n")


class capture_stderr:
    """Redirect the OS-level stderr (fd 2: the Rust log lines of LanceDB bypass sys.stderr) into a temp file; .text holds what was written. The caller replays what it wants to keep."""

    def __enter__(self):
        sys.stderr.flush()
        self.tmp = tempfile.TemporaryFile(mode="w+b")
        self.saved = os.dup(2)
        os.dup2(self.tmp.fileno(), 2)
        self.text = ""
        return self

    def __exit__(self, *exc):
        sys.stderr.flush()
        os.dup2(self.saved, 2)
        os.close(self.saved)
        self.tmp.seek(0)
        self.text = self.tmp.read().decode("utf-8", "replace")
        self.tmp.close()
        return False


def load(name, n):
    d = os.path.join(DATA_ROOT, DIRS[name])
    meta = json.load(open(os.path.join(d, "meta.json")))
    metric = {"EUCLIDEAN": "L2", "COSINE": "COSINE", "DOT_PRODUCT": "DOT"}[meta["similarity"]]
    base = np.ascontiguousarray(np.load(os.path.join(d, "base.npy"), mmap_mode="r")[:n], dtype=np.float32)
    q = np.ascontiguousarray(np.load(os.path.join(d, "q.npy")), dtype=np.float32)
    return base, q, metric


def prepare_vectors(base, queries, metric):
    """Cosine data runs as inner product in hnswlib and FAISS, which ranks like cosine only for unit-norm vectors: verify the norm (tolerance 1e-3), else normalize and say so.
    Returns (base, queries, handling text). The loaded base may be a read-only memmap, so a normalization works on a copy."""
    if metric != "COSINE":
        return base, queries, "%s: raw vectors, no normalization" % metric.lower()
    dev = 0.0
    for x in (base, queries):
        ss = np.einsum("ij,ij->i", x, x, dtype=np.float64)
        dev = max(dev, float(np.max(np.abs(np.sqrt(ss) - 1.0))))
    if dev <= 1e-3:
        return base, queries, "cosine: unit norm verified (max |norm-1| = %.2e over base and queries, tolerance 1e-3), run as inner product" % dev
    out = []
    for x in (base, queries):
        y = np.array(x, dtype=np.float32)
        y /= np.sqrt(np.einsum("ij,ij->i", y, y, dtype=np.float64)).astype(np.float32)[:, None]
        out.append(y)
    return out[0], out[1], "cosine: NOT unit norm (max |norm-1| = %.2e): normalized in the yardstick, then run as inner product" % dev


def load_gt(name, n, nq, metric):
    p = os.path.join(GT_DIR, "%s-n%d-nq%d-%s-k100.gt" % (name, n, nq, metric.lower()))
    if not os.path.exists(p):
        sys.exit("missing ground truth %s: run Bench gt for this dataset and n first" % p)
    a = np.fromfile(p, dtype=">i4")
    assert a[0] == 0x47543031 and a[1] == nq and a[2] == 100, "bad gt header"
    return a[3:].reshape(nq, 100)


def percentile_us(ns_sorted, p):
    return ns_sorted[max(0, int(math.ceil(p * len(ns_sorted))) - 1)] / 1e3


def family(lib):
    """the class of a lib for the all-attempts-skipped rule"""
    return "faiss-ivf" if lib.startswith("faiss-ivf") else lib.split("-")[0]


def skip_verdict(status, skipped):
    """status: class -> [ok count, skip count]; skipped: [(lib, text)]. Returns (LOUD lines, exit code): every skip is loud, a class whose every attempt skipped fails the run (exit 3)."""
    lines, code = [], 0
    for lib, text in skipped:
        lines.append("LOUD: yardstick skipped %s: %s" % (lib, text))
    for fam in sorted(status):
        ok, sk = status[fam]
        if sk > 0 and ok == 0:
            lines.append("LOUD: EVERY attempt of class %s skipped (%d of %d): no rows for it, exit code 3" % (fam, sk, sk))
            code = 3
    return lines, code


def summarize_stderr(text):
    """(all lines, deprecation lines, other lines, up to 5 distinct other kinds) of captured stderr"""
    lines = [x for x in text.splitlines() if x.strip()]
    dep = [x for x in lines if "Deprecation warning" in x]
    other = [x for x in lines if "Deprecation warning" not in x]
    return len(lines), len(dep), other, sorted(set(x[:200] for x in other))[:5]


class Arm:
    """one built index: params string, version, the sweep (key, list of (label, setter-arg)), a search(q) -> ids function, cleanup.
    extra keys starting with f_ are copied into every recall row without the prefix."""

    def __init__(self, params, version, sweep_key, sweep, setp, search, extra=None, cleanup=None):
        self.params, self.version, self.sweep_key, self.sweep, self.setp, self.search, self.extra, self.cleanup = params, version, sweep_key, sweep, setp, search, extra or {}, cleanup


def build_arm(lib, a, base, metric, dim, n):
    efs = [int(x) for x in a.efs.split(":")]
    nprobes = [int(x) for x in a.nprobes.split(":")]
    nlist = int(round(4 * math.sqrt(n)))
    pq_m = max(1, dim // 4)
    if lib == "hnswlib":
        import hnswlib
        idx = hnswlib.Index(space="l2" if metric == "L2" else "ip", dim=dim)  # cosine data is verified unit norm (or normalized) in prepare_vectors: inner product ranks the same
        idx.init_index(max_elements=n, ef_construction=a.efc, M=a.M, random_seed=42)
        idx.set_num_threads(1)
        idx.add_items(base, np.arange(n))
        return Arm("M=%d,efConstruction=%d" % (a.M, a.efc), getattr(hnswlib, "__version__", None) or pkg_version("hnswlib"), "efSearch", [(str(e), e) for e in efs], idx.set_ef,
                   lambda q: idx.knn_query(q[None, :], k=10)[0][0], extra={"f_threads_readback": "hnswlib num_threads=%s" % getattr(idx, "num_threads", "n/a")})
    if lib.startswith("faiss"):
        import faiss
        faiss.omp_set_num_threads(1)
        mt = faiss.METRIC_L2 if metric == "L2" else faiss.METRIC_INNER_PRODUCT
        search = None
        if lib == "faiss-hnsw":
            idx = faiss.IndexHNSWFlat(dim, a.M, mt)
            idx.hnsw.efConstruction = a.efc
            idx.add(base)
            params, key, sweep = "M=%d,efConstruction=%d" % (a.M, a.efc), "efSearch", [(str(e), e) for e in efs]

            def setp(v):
                idx.hnsw.efSearch = v
        elif lib == "faiss-flat":
            idx = faiss.IndexFlatL2(dim) if metric == "L2" else faiss.IndexFlatIP(dim)
            idx.add(base)
            params, key, sweep, setp = "exact", "", [("", None)], (lambda v: None)
        else:
            quant = faiss.IndexFlatL2(dim) if metric == "L2" else faiss.IndexFlatIP(dim)
            if lib == "faiss-ivfflat":
                idx = faiss.IndexIVFFlat(quant, dim, nlist, mt)
                params = "nlist=%d" % nlist
            elif lib == "faiss-ivfpq":
                idx = faiss.IndexIVFPQ(quant, dim, nlist, pq_m, 8, mt)
                params = "nlist=%d,m=%d,nbits=8" % (nlist, pq_m)
            elif lib == "faiss-ivfsq":
                idx = faiss.IndexIVFScalarQuantizer(quant, dim, nlist, faiss.ScalarQuantizer.QT_8bit, mt)
                params = "nlist=%d,QT_8bit" % nlist
            else:
                raise ValueError("unknown lib " + lib)
            _KEEP.append(quant)  # the quantizer must outlive the index (SWIG ownership); a Python-side list, not an attribute of the SWIG object (that raised AttributeError in the first run)
            idx.train(base)
            idx.add(base)
            key, sweep = "nprobe", [(str(p), p) for p in nprobes if p <= nlist]

            def setp(v):
                idx.nprobe = v
        return Arm(params, faiss.__version__, key, sweep, setp, search or (lambda q: idx.search(q[None, :], 10)[1][0]),
                   extra={"f_threads_readback": "faiss omp_get_max_threads=%s" % faiss.omp_get_max_threads()})
    if lib.startswith("lancedb"):
        import lancedb
        import pyarrow as pa
        from lancedb.index import IvfHnswSq, IvfPq
        workdir = os.path.join(LANCE_DIR, "%s-%d-%s" % (a.dataset, os.getpid(), lib))
        os.makedirs(workdir, exist_ok=True)
        db = lancedb.connect(workdir)
        vecs = pa.FixedSizeListArray.from_arrays(pa.array(base.ravel(), type=pa.float32()), dim)
        tbl = db.create_table("t", data=pa.table({"id": pa.array(np.arange(n), type=pa.int64()), "vector": vecs}))
        lmetric = "l2" if metric == "L2" else ("cosine" if metric == "COSINE" else "dot")
        accepted, refused = [], []
        # Lance trains min(requested, rows // sample_rate) partitions (first digest: 390 = 100000 // 256 of 1265 requested at the default sample_rate 256).
        # sample_rate = n // nlist makes the requested count reachable; FAISS trains the same nlist on the same rows.
        sample_rate = max(2, n // nlist)
        if lib == "lancedb-ivfpq":
            cfg, itype = IvfPq(distance_type=lmetric, num_partitions=nlist, num_sub_vectors=pq_m, sample_rate=sample_rate), "IVF_PQ"
            params = "IVF_PQ,num_partitions=%d,num_sub_vectors=%d,sample_rate=%d" % (nlist, pq_m, sample_rate)
        elif lib == "lancedb-ivfhnswsq":
            cfg, itype = IvfHnswSq(distance_type=lmetric, num_partitions=nlist, sample_rate=sample_rate), "IVF_HNSW_SQ"
            params = "IVF_HNSW_SQ,num_partitions=%d,sample_rate=%d,m=%d,ef_construction=%d" % (nlist, sample_rate, cfg.m, cfg.ef_construction)
        else:
            raise ValueError("unknown lib " + lib)
        with capture_stderr() as cap:
            tbl.create_index("vector", config=cfg, replace=True)
        accepted.append(itype)
        if cap.text:
            sys.stderr.write(cap.text)
            sys.stderr.flush()
        m = re.search(r"training (\d+) of the (\d+) requested IVF partitions", cap.text)
        trained = int(m.group(1)) if m else nlist
        psource = "Lance log line" if m else "no reduction warning in the Lance log (no API reads the count)"
        if trained != nlist:
            print("LOUD: lancedb trained %d of the %d requested IVF partitions (sample_rate %d): this row is NOT the IVF the label says" % (trained, nlist, sample_rate), file=sys.stderr, flush=True)
        try:
            st = tbl.index_stats("vector_idx")
            stats_txt = "index_stats num_indices=%s num_indexed_rows=%s" % (getattr(st, "num_indices", None), getattr(st, "num_indexed_rows", None))
        except Exception as e:  # noqa: BLE001 - evidence only
            stats_txt = "index_stats unavailable (%s)" % type(e).__name__
        cols = ["id", "_distance"]  # naming _distance avoids the per-query Rust deprecation warning (select(["id"]) drops it and Lance warns); a probe decides
        select_note = ""
        try:
            tbl.search(base[0], vector_column_name="vector").metric(lmetric).nprobes(1).select(cols).limit(10).to_arrow()
        except Exception as e:  # noqa: BLE001
            cols = ["id"]
            select_note = " (select with _distance refused: %s: %s)" % (type(e).__name__, str(e)[:120])
        state = {"np": nprobes[0], "refine": None}

        def setp(v):
            state["np"], state["refine"] = v

        def search(q):
            s = tbl.search(q, vector_column_name="vector").metric(lmetric).nprobes(state["np"])
            if state["refine"]:
                s = s.refine_factor(state["refine"])
            return s.select(cols).limit(10).to_arrow()["id"].to_numpy()

        sweep = [("%d/none" % p, (p, None)) for p in nprobes if p <= nlist] + ([("%d/10" % p, (p, 10)) for p in nprobes if p <= nlist] if lib == "lancedb-ivfpq" else [])
        return Arm(params, pkg_version("lancedb") if not getattr(lancedb, "__version__", None) else lancedb.__version__, "nprobes/refine_factor", sweep, setp, search,
                   extra={"threads": "env-limited (LANCE_CPU_THREADS=%s, RAYON_NUM_THREADS=%s); effect judged from cpu_over_wall and os_threads" % (os.environ.get("LANCE_CPU_THREADS"), os.environ.get("RAYON_NUM_THREADS")),
                          "accepted_index_types": ",".join(accepted), "refused_index_types": ",".join(refused),
                          "f_threads_readback": "env only (no Lance API reads the thread settings back)", "f_partitions_requested": nlist, "f_partitions_trained": trained,
                          "f_partitions_source": psource, "f_sample_rate": sample_rate, "f_select_cols": ",".join(cols) + select_note, "f_index_stats": stats_txt},
                   cleanup=lambda: shutil.rmtree(workdir, ignore_errors=True))
    raise ValueError("unknown lib " + lib)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--dataset", default="sift128")
    ap.add_argument("--n", type=int, default=20000)
    ap.add_argument("--libs", default="hnswlib,faiss-hnsw,faiss-flat")
    ap.add_argument("--M", type=int, default=16)
    ap.add_argument("--efc", type=int, default=200)
    ap.add_argument("--efs", default="10:20:50:100:200:400")
    ap.add_argument("--nprobes", default="1:4:8:16:32:64")
    ap.add_argument("--passes", type=int, default=3)
    ap.add_argument("--results", default=os.path.join(RESULTS, "yardstick.jsonl"))
    a = ap.parse_args()
    base, queries, metric = load(a.dataset, a.n)
    base, queries, handling = prepare_vectors(base, queries, metric)
    n, dim = base.shape
    nq = queries.shape[0]
    gt = load_gt(a.dataset, n, nq, metric)[:, :10]
    gc.collect()
    fthreads = "n/a"
    if any(x.startswith("faiss") for x in a.libs.split(",")):
        try:
            import faiss
            faiss.omp_set_num_threads(1)
            fthreads = faiss.omp_get_max_threads()
        except Exception as e:  # noqa: BLE001
            fthreads = "unavailable (%s)" % type(e).__name__
    emit(a.results, dict({"cmd": "run_header", "yardstick": True, "dataset": a.dataset, "n": n, "libs": a.libs, "metric": metric, "cosine_handling": handling,
                          "faiss_omp_max_threads_after_set": fthreads, "ts": time.strftime("%Y-%m-%dT%H:%M:%S%z")}, **env_info()))
    status, skipped = {}, []

    for lib in a.libs.split(","):
        arm = None
        fam = family(lib)
        status.setdefault(fam, [0, 0])
        rss0 = rss_mb()
        t0 = time.perf_counter()
        try:
            arm = build_arm(lib, a, base, metric, dim, n)
        except Exception as e:  # missing wheel, unsupported index type in the installed version, build failure: skip and say so
            text = "%s: %s" % (type(e).__name__, str(e)[:300])
            emit(a.results, {"cmd": "skip", "yardstick": True, "index": lib, "dataset": a.dataset, "n": n, "text": text})
            status[fam][1] += 1
            skipped.append((lib, text))
            continue
        build_s = time.perf_counter() - t0
        gc.collect()
        rss_delta = rss_mb() - rss0
        note = "version %s; %s; build %.1f s; accepted index types: %s" % (arm.version, arm.params, build_s, arm.extra.get("accepted_index_types", "n/a"))
        if "f_partitions_trained" in arm.extra:
            note += "; partitions requested %s, trained %s (%s); %s" % (arm.extra["f_partitions_requested"], arm.extra["f_partitions_trained"], arm.extra["f_partitions_source"], arm.extra["f_index_stats"])
        emit(a.results, {"cmd": "note", "yardstick": True, "index": lib, "dataset": a.dataset, "n": n, "text": note})
        print("INFO built %s %s n=%d dim=%d build_s=%.2f rss_delta_mb=%.1f version=%s" % (lib, arm.params, n, dim, build_s, rss_delta, arm.version), file=sys.stderr)
        ok = True
        cap = capture_stderr() if lib.startswith("lancedb") else contextlib.nullcontext()
        try:
            with cap:
                for label, val in arm.sweep:
                    if val is not None:
                        arm.setp(val)
                    for q in queries:  # warm
                        arm.search(q)
                    lat = []
                    ret = np.full((nq, 10), -1, dtype=np.int64)
                    c0, w0 = time.process_time(), time.perf_counter()
                    for p in range(a.passes):
                        for qi in range(nq):
                            t = time.perf_counter_ns()
                            r = arm.search(queries[qi])
                            lat.append(time.perf_counter_ns() - t)
                            if p == 0:
                                r = np.asarray(r)[:10]
                                ret[qi, :len(r)] = r
                    cpu_over_wall = (time.process_time() - c0) / max(1e-9, time.perf_counter() - w0)
                    lat.sort()
                    hit = sum(len(set(ret[i].tolist()) & set(gt[i].tolist())) for i in range(nq))
                    row = {
                        "cmd": "recall", "yardstick": True, "label": LABEL, "index": lib, "ctor": arm.params, "dataset": a.dataset, "n": n, "dim": dim, "metric": metric,
                        "sweep_key": arm.sweep_key, "sweep_val": label, "set": "",
                        "recall10": round(hit / (10.0 * nq), 4), "p50_us": round(percentile_us(lat, 0.5), 3), "p99_us": round(percentile_us(lat, 0.99), 3),
                        "mean_us": round(sum(lat) / len(lat) / 1e3, 3), "nq": nq, "passes": a.passes, "warmup": 1, "build_s": round(build_s, 3), "rss_delta_mb": round(rss_delta, 3),
                        "lib_version": arm.version, "threads": arm.extra.get("threads", 1), "cpu_over_wall": round(cpu_over_wall, 3), "os_threads": os_threads(),
                        "affinity": affinity()[0], "cpus": os.cpu_count(), "cosine_handling": handling, "ts": time.strftime("%Y-%m-%dT%H:%M:%S%z"),
                    }
                    for k, v in arm.extra.items():
                        if k.startswith("f_"):
                            row[k[2:]] = v
                    emit(a.results, row)
        except Exception as e:
            ok = False
            text = "search failed: %s: %s" % (type(e).__name__, str(e)[:300])
            emit(a.results, {"cmd": "skip", "yardstick": True, "index": lib, "dataset": a.dataset, "n": n, "text": text})
            skipped.append((lib, text))
        finally:
            if arm.cleanup:
                arm.cleanup()
        status[fam][0 if ok else 1] += 1
        if lib.startswith("lancedb"):
            nl, ndep, other, kinds = summarize_stderr(cap.text)
            emit(a.results, {"cmd": "note", "yardstick": True, "index": lib, "dataset": a.dataset, "n": n,
                             "text": "lancedb search-phase stderr (fd 2 captured): %d lines, %d deprecation, %d other; other kinds: %s" % (nl, ndep, len(other), " || ".join(kinds) or "none")})
            for x in other[:20]:
                print(x, file=sys.stderr)
            if ndep:
                print("LOUD: %d Lance deprecation lines during the search phase of %s: select columns %s did not silence them" % (ndep, lib, arm.extra.get("f_select_cols")), file=sys.stderr, flush=True)
        arm = None
        gc.collect()
        _KEEP.clear()
    lines, code = skip_verdict(status, skipped)
    for x in lines:
        print(x, file=sys.stderr, flush=True)
    emit(a.results, {"cmd": "note", "yardstick": True, "index": a.libs, "dataset": a.dataset, "n": n,
                     "text": "run summary: ok/skipped per class %s; exit code %d" % (json.dumps(status, sort_keys=True), code)})
    sys.exit(code)


if __name__ == "__main__":
    main()
