"""Test of the yardstick fixes (queue line ownvec-yardstick-test), small synthetic data, no datasets, no ground-truth files, no pytest.
Run through the queue only: uv run --no-project --with numpy --with faiss-cpu --with lancedb python -I test_yardstick.py
Checks: FAISS IVF flat, PQ and SQ8 build and search (the quantizer reference lives in a Python-side list, a gc.collect() between build and search must not break it),
the all-skip exit rule, the cosine unit-norm check and normalization, the affinity record, and that LanceDB trains the requested number of partitions and answers a search.
Every check prints PASS or FAIL; the last line carries the counts and the exit code is nonzero on any failure or on fewer than the expected number of checks.
"""
import argparse
import gc
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import numpy as np  # noqa: E402

import yardstick as ys  # noqa: E402

EXPECTED_CHECKS = 39  # 3 FAISS libs x 6, 7 skip-rule, 4 cosine, 4 affinity and env, 2 Lance libs x 3
checks, failures = 0, 0


def check(name, cond, detail=""):
    global checks, failures
    checks += 1
    if cond:
        print("PASS %s" % name, flush=True)
    else:
        failures += 1
        print("FAIL %s %s" % (name, detail), flush=True)


def exact_top10(base, queries):
    d = (queries ** 2).sum(1)[:, None] - 2.0 * queries @ base.T + (base ** 2).sum(1)[None, :]
    return np.argsort(d, axis=1)[:, :10]


def recall(found, truth):
    return sum(len(set(f.tolist()) & set(t.tolist())) for f, t in zip(found, truth)) / (10.0 * len(truth))


rng = np.random.default_rng(7)
N, DIM, NQ = 4000, 32, 60
base = rng.standard_normal((N, DIM)).astype(np.float32)
queries = rng.standard_normal((NQ, DIM)).astype(np.float32)
truth = exact_top10(base, queries)
args = argparse.Namespace(dataset="synthetic", efs="10", nprobes="1:4:16", M=16, efc=50)
nlist = int(round(4 * np.sqrt(N)))

# 1. FAISS IVF arms: build, drop garbage, search; nprobe = nlist must reach the exact answer for IVF flat
for lib in ("faiss-ivfflat", "faiss-ivfpq", "faiss-ivfsq"):
    try:
        arm = ys.build_arm(lib, args, base, "L2", DIM, N)
        built = True
    except Exception as e:  # noqa: BLE001
        built = False
        print("build error %s: %s: %s" % (lib, type(e).__name__, e))
    check("%s builds (no AttributeError on the SWIG object)" % lib, built)
    if not built:
        continue
    check("%s keeps the quantizer in the Python-side list" % lib, len(ys._KEEP) >= 1, "len=%d" % len(ys._KEEP))
    gc.collect()
    arm.setp(nlist)
    res = np.array([np.asarray(arm.search(q))[:10] for q in queries])
    check("%s search returns 10 ids per query after gc" % lib, res.shape == (NQ, 10) and res.min() >= 0, str(res.shape))
    rc = recall(res, truth)
    floor = {"faiss-ivfflat": 0.99, "faiss-ivfsq": 0.9, "faiss-ivfpq": 0.15}[lib]  # PQ without rerank on random gaussian data is a sanity floor only
    check("%s recall at nprobe=nlist reaches its floor %.2f (%.3f)" % (lib, floor, rc), rc >= floor, "recall=%.3f" % rc)
    check("%s version recorded" % lib, bool(arm.version) and arm.version != "?", str(arm.version))
    check("%s thread read-back recorded" % lib, "omp_get_max_threads" in arm.extra.get("f_threads_readback", ""), str(arm.extra))
    arm = None
    gc.collect()
    ys._KEEP.clear()

# 2. the all-skip rule
lines, code = ys.skip_verdict({"faiss-ivf": [0, 3]}, [("faiss-ivfflat", "boom"), ("faiss-ivfpq", "boom"), ("faiss-ivfsq", "boom")])
check("all attempts of a class skipped exits 3", code == 3, str(code))
check("all-skip prints a LOUD line per skip and one for the class", len(lines) == 4 and all(x.startswith("LOUD") for x in lines), str(lines))
lines, code = ys.skip_verdict({"faiss-ivf": [2, 1]}, [("faiss-ivfsq", "boom")])
check("one skip among oks is loud but exits 0", code == 0 and len(lines) == 1, "%s %s" % (code, lines))
lines, code = ys.skip_verdict({"hnswlib": [1, 0]}, [])
check("no skip is silent and exits 0", code == 0 and lines == [], "%s %s" % (code, lines))
check("family of faiss-ivfpq is faiss-ivf", ys.family("faiss-ivfpq") == "faiss-ivf")
check("family of faiss-hnsw is faiss", ys.family("faiss-hnsw") == "faiss")
check("family of lancedb-ivfhnswsq is lancedb", ys.family("lancedb-ivfhnswsq") == "lancedb")

# 3. cosine handling
unit = rng.standard_normal((500, DIM)).astype(np.float32)
unit /= np.linalg.norm(unit, axis=1, keepdims=True)
b2, q2, txt = ys.prepare_vectors(unit, unit[:10].copy(), "COSINE")
check("unit-norm data is verified and not copied", b2 is unit and "unit norm verified" in txt, txt)
scaled = (unit * 3.0).astype(np.float32)
scaled.setflags(write=False)  # the real loader can hand over a read-only memmap
b3, q3, txt = ys.prepare_vectors(scaled, scaled[:10].copy(), "COSINE")
check("non-unit data is normalized on a copy", abs(float(np.linalg.norm(b3[0])) - 1.0) < 1e-5 and abs(float(np.linalg.norm(q3[0])) - 1.0) < 1e-5 and "NOT unit norm" in txt, txt)
check("the read-only input is untouched", abs(float(np.linalg.norm(scaled[0])) - 3.0) < 1e-4)
b4, q4, txt = ys.prepare_vectors(base, queries, "L2")
check("L2 data is left alone", b4 is base and q4 is queries and "no normalization" in txt, txt)

# 4. affinity
aff, naff = ys.affinity()
check("affinity count equals os.sched_getaffinity", naff == len(os.sched_getaffinity(0)), "%s %d" % (aff, naff))
check("affinity string is non-empty", bool(aff) and aff != "unavailable", aff)
info = ys.env_info()
check("env_info has versions, affinity and thread env", all(k in info for k in ("python", "numpy", "faiss", "lancedb", "affinity", "affinity_n", "cpus", "thread_env")), str(sorted(info)))
check("thread env says OMP_NUM_THREADS=1", "OMP_NUM_THREADS=1" in info["thread_env"], info["thread_env"])

# 5. LanceDB: the requested partition count is honored, the search works
for lib in ("lancedb-ivfpq", "lancedb-ivfhnswsq"):
    try:
        arm = ys.build_arm(lib, args, base, "L2", DIM, N)
        built = True
    except Exception as e:  # noqa: BLE001
        built = False
        print("build error %s: %s: %s" % (lib, type(e).__name__, e))
    check("%s builds" % lib, built)
    if not built:
        continue
    check("%s trained the requested partition count (%s of %s)" % (lib, arm.extra["f_partitions_trained"], arm.extra["f_partitions_requested"]),
          arm.extra["f_partitions_trained"] == arm.extra["f_partitions_requested"] == nlist, str(arm.extra))
    arm.setp(arm.sweep[-1][1])
    res = np.array([np.asarray(arm.search(q))[:10] for q in queries[:20]])
    check("%s search returns 10 ids per query" % lib, res.shape == (20, 10) and res.min() >= 0, str(res.shape))
    arm.cleanup()
    arm = None
    gc.collect()

print("YARDSTICK TESTS DONE checks=%d failures=%d expected_checks=%d" % (checks, failures, EXPECTED_CHECKS), flush=True)
sys.exit(0 if failures == 0 and checks >= EXPECTED_CHECKS else 1)
