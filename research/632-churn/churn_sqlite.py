"""The timed churn study of humemai/tiervec#632, the arms that are not Java: sqlite-vec, SQLite vec1, and libSQL's vector index.

It replays one runbook file (written by `AgentMemoryTimed --write-runbook`, the same bytes that every Java arm reads) with the timed rules of
docs/AGENT-MEMORY-BENCHMARK.md: the load (the operations before the first checkpoint) is applied at once and is not measured; then operation i
of the window is scheduled at start + i / rate, a late operation does not move the schedule, and latency runs from the scheduled start to the
return. After the window (untimed) the recall at 10 of a sample of the queries is scored against exact search over the live rows. The result
lines have the keys of the RUNG line of AgentMemoryTimed, so one script (summarize.py) reads both.

    uv run --no-project --with numpy --with apsw --with sqlite-vec --with libsql python -I churn_sqlite.py --arm sqlite-vec --runbook X.rb \
        --work DIR --out DIR --rate 400 --window-ops 40000 --score-queries 200

Arms (all cosine; the runbook's vectors have length 1):
  sqlite-vec  vec0 virtual table, float[dim] column with distance_metric=cosine; exact scan, as the extension ships (v0.1.x has no ANN index)
  vec1        SQLite's vec1, one OPQ index trained after the load on the manual's sample, rows quantized against that model afterwards;
              queries are the rerank form of the manual: K=100 candidates, ordered by vec1_cos_distance, 10 returned
  libsql      libSQL's vector index (libsql_vector_idx, metric=cosine), created before the load and maintained by the engine
sqlite-vec and vec1 run on one SQLite (apsw's, 3.55.0, the SQLite of vec1's release, the same as the tiervec arm's rusqlite); libSQL is its own library with its own SQLite, named in its ARM line.
"""

import argparse
import gc
import math
import os
import struct
import sys
import time
from pathlib import Path

import numpy as np

KINDS = ("CREATE", "UPDATE", "DELETE", "REUSE", "BATCH", "SEARCH", "CHECKPOINT", "FILTERED", "PERSIST", "RESTART", "KILL")
MAGIC = 0x54564D52
K = 10


# ---- the runbook file (Runbook.write: big-endian, format 2 or 3) ----


class Runbook:
    """The first collection of a runbook file. ops: ('w', [(kind, id, offset or -1)]) a write or a batch, ('s', offset) a search."""

    def __init__(self, path):
        self.path = str(path)
        self.fd = os.open(self.path, os.O_RDONLY)
        with open(path, "rb", buffering=1 << 20) as f:
            magic, fmt = struct.unpack(">ii", f.read(8))
            if magic != MAGIC or fmt not in (2, 3):
                raise SystemExit(f"{path} is not a runbook of format 2 or 3")
            self.seed, self.dim, self.rows, collections = struct.unpack(">qiii", f.read(20))
            f.read(8 + 4 + 8 + 4 + 4 + 4 + 4)  # turnover, clusters, searchesPerWrite, checkpoints, queries, maxBatch, latent
            if fmt == 3:
                f.read(8 + 4 + 4)
            if collections != 1:
                raise SystemExit("this harness replays one collection")
            (n,) = struct.unpack(">i", f.read(4))
            self.vec_bytes = 4 * self.dim
            self.ops = []
            self.load_ops = -1
            for _ in range(n):
                kind = f.read(1)[0]
                if kind in (0, 1, 3):
                    (i,) = struct.unpack(">q", f.read(8))
                    self.ops.append(("w", [(kind, i, f.tell())]))
                    f.seek(self.vec_bytes, 1)
                elif kind == 2:
                    (i,) = struct.unpack(">q", f.read(8))
                    self.ops.append(("w", [(2, i, -1)]))
                elif kind == 4:
                    (m,) = struct.unpack(">i", f.read(4))
                    ws = []
                    for _ in range(m):
                        k2 = f.read(1)[0]
                        (i,) = struct.unpack(">q", f.read(8))
                        if k2 == 2:
                            ws.append((2, i, -1))
                        else:
                            ws.append((k2, i, f.tell()))
                            f.seek(self.vec_bytes, 1)
                    self.ops.append(("w", ws))
                elif kind == 5:
                    self.ops.append(("s", f.tell()))
                    f.seek(self.vec_bytes, 1)
                elif kind == 6:
                    if self.load_ops < 0:
                        self.load_ops = len(self.ops)
                    (m,) = struct.unpack(">i", f.read(4))
                    f.seek(m * self.vec_bytes, 1)
                elif kind == 7:
                    f.seek(self.vec_bytes + 1 + 8 + 8, 1)
                elif kind in (8, 9, 10):
                    pass
                else:
                    raise SystemExit(f"unknown operation {kind}")
            if f.read(1):
                raise SystemExit("bytes after the last operation")
        if self.load_ops < 0:
            self.load_ops = len(self.ops)

    def vec(self, off):
        """a vector as little-endian float32 (pread: the runbook is not mapped, so it does not count in the resident set)"""
        return np.frombuffer(os.pread(self.fd, self.vec_bytes, off), dtype=">f4").astype("<f4")


def live_until(ops, last):
    """the live rows (id -> offset) after the operations up to and including index last"""
    live = {}
    for kind, payload in ops[: last + 1]:
        if kind == "w":
            for k, i, off in payload:
                if k == 2:
                    live.pop(i, None)
                else:
                    live[i] = off
    return live


def plan(rb, window_ops):
    """the ops up to the end of the window, the live rows at its end (id -> offset), the load length"""
    ops = rb.ops
    end = len(ops) if window_ops <= 0 else min(len(ops), rb.load_ops + window_ops)
    ops = ops[:end]
    live = {}
    for kind, payload in ops:
        if kind == "w":
            for k, i, off in payload:
                if k == 2:
                    live.pop(i, None)
                else:
                    live[i] = off
    return ops, live


# ---- the arms ----


class Arm:
    name = ""

    def describe(self):
        return ""

    def begin_load(self): ...

    def end_load(self): ...

    def put(self, i, v, exists): ...

    def delete(self, i): ...

    def search(self, q): ...

    def close(self): ...


class SqliteVec(Arm):
    name = "sqlite-vec"

    def __init__(self, work, dim, a):
        import apsw
        import sqlite_vec

        self.apsw, self.dim = apsw, dim
        self.c = apsw.Connection(str(work / "sqlite-vec.db"))
        self.c.enable_load_extension(True)
        self.c.load_extension(sqlite_vec.loadable_path())
        self.c.execute("PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL; PRAGMA cache_size=-262144; PRAGMA mmap_size=0")
        self.c.execute(f"CREATE VIRTUAL TABLE v USING vec0(id INTEGER PRIMARY KEY, embedding float[{dim}] distance_metric=cosine)")
        self.version = self.c.execute("SELECT vec_version()").fetchone()[0]
        self.sqlite = apsw.sqlite_lib_version()
        self.tx = False

    def describe(self):
        return f"sqlite-vec {self.version} on SQLite {self.sqlite}; vec0 float[{self.dim}] distance_metric=cosine, exact scan, defaults"

    def begin_load(self):
        self.c.execute("BEGIN")
        self.tx, self.n = True, 0

    def end_load(self):
        self.c.execute("COMMIT")
        self.tx = False

    def _after(self):
        if self.tx:
            self.n += 1
            if self.n % 5000 == 0:
                self.c.execute("COMMIT")
                self.c.execute("BEGIN")

    def put(self, i, v, exists):
        if exists:
            self.c.execute("UPDATE v SET embedding = ? WHERE id = ?", (v.tobytes(), i))
        else:
            self.c.execute("INSERT INTO v(id, embedding) VALUES (?, ?)", (i, v.tobytes()))
        self._after()

    def delete(self, i):
        self.c.execute("DELETE FROM v WHERE id = ?", (i,))
        self._after()

    def search(self, q):
        return [r[0] for r in self.c.execute("SELECT id FROM v WHERE embedding MATCH ? AND k = 10", (q.tobytes(),))]

    def close(self):
        self.c.close()


class Vec1(SqliteVec):
    name = "vec1"

    def __init__(self, work, dim, a):
        import apsw

        self.apsw, self.dim, self.nprobe, self.threads = apsw, dim, a.nprobe, a.threads
        self.c = apsw.Connection(str(work / "vec1.db"))
        self.c.enable_load_extension(True)
        self.c.load_extension(a.vec1_so)
        self.c.execute("PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL; PRAGMA cache_size=-262144; PRAGMA mmap_size=0")
        self.c.execute("CREATE VIRTUAL TABLE v USING vec1(vector)")
        self.sqlite = apsw.sqlite_lib_version()
        self.tx = False
        self.trained = ""

    def describe(self):
        return (
            f"vec1 0.8 (ext/vec1 of SQLite 3.55.0) on SQLite {self.sqlite}; nbucket=round(sqrt(N)), OPQ codesize=48, cosine, sample 100*nbucket rows by "
            f"rowid stride, nthread={self.threads}; query K=100 nprobe={self.nprobe} reranked by vec1_cos_distance to 10 (the manual's form); "
            f"rows after the load are quantized against the trained model, no retrain. {self.trained}"
        )

    def put(self, i, v, exists):
        if exists:
            self.c.execute("UPDATE v SET vector = ? WHERE rowid = ?", (v.tobytes(), i))
        else:
            self.c.execute("INSERT INTO v(rowid, vector) VALUES (?, ?)", (i, v.tobytes()))
        self._after()

    def delete(self, i):
        self.c.execute("DELETE FROM v WHERE rowid = ?", (i,))
        self._after()

    def end_load(self):
        self.c.execute("COMMIT")
        self.tx = False
        n = self.c.execute("SELECT count(*) FROM v").fetchone()[0]
        nbucket = max(2, round(math.sqrt(n)))
        stride = max(1, n // (100 * nbucket))
        spec = f'{{nbucket:{nbucket}, codesize:48, quantizer:"opq", distance:"cos", nthread:{self.threads}}}'
        t = time.perf_counter()
        model = self.c.execute("SELECT vec1_train(vector, ?) FROM v WHERE rowid % ? = 0", (spec, stride)).fetchone()[0]
        t1 = time.perf_counter()
        self.c.execute("INSERT INTO v(cmd, arg) VALUES ('rebuild', ?)", (model,))
        self.trained = f"[trained on N={n}: nbucket={nbucket} stride={stride} train_s={t1 - t:.1f} rebuild_s={time.perf_counter() - t1:.1f}]"

    def search(self, q):
        arg = f"{{K:100, nprobe:{self.nprobe}}}"
        return [r[0] for r in self.c.execute("SELECT rowid FROM v(?1, ?2) ORDER BY vec1_cos_distance(?1, vector) LIMIT 10", (q.tobytes(), arg))]


class Libsql(Arm):
    name = "libsql"

    def __init__(self, work, dim, a):
        import libsql
        from importlib.metadata import version

        self.c = libsql.connect(str(work / "libsql.db"))
        self.version = version("libsql")
        self.sqlite = self.c.execute("SELECT sqlite_version()").fetchone()[0]  # libSQL's own SQLite (3.45.1 in libsql 0.1.11): it cannot load a newer one
        # the same file settings as the two SQLite arms (the libSQL default is a rollback journal with synchronous FULL, which syncs at every commit)
        for pragma in ("journal_mode=WAL", "synchronous=NORMAL", "cache_size=-262144", "mmap_size=0"):
            self.c.execute("PRAGMA " + pragma).fetchall()
        self.c.execute(f"CREATE TABLE t(id INTEGER PRIMARY KEY, emb F32_BLOB({dim}))")
        self.c.execute("CREATE INDEX t_idx ON t(libsql_vector_idx(emb, 'metric=cosine', 'compress_neighbors=float8'))")
        self.c.commit()
        self.n = 0
        self.loading = False

    def describe(self):
        return f"libsql python {self.version} on its own SQLite {self.sqlite}; libsql_vector_idx(emb, 'metric=cosine', 'compress_neighbors=float8') (the documented example form; uncompressed neighbors, the default, took 2.4 GB for 20,000 rows in calibration) created before the load, other index settings default (LM-DiskANN), WAL + synchronous NORMAL like the SQLite arms; vector_top_k('t_idx', q, 10)"

    def begin_load(self):
        self.loading = True

    def _commit(self):
        if self.loading:
            self.n += 1
            if self.n % 5000 == 0:
                self.c.commit()
        else:
            self.c.commit()

    def end_load(self):
        self.c.commit()
        self.loading = False

    def put(self, i, v, exists):
        if exists:
            self.c.execute("UPDATE t SET emb = ? WHERE id = ?", (v.tobytes(), i))
        else:
            self.c.execute("INSERT INTO t(id, emb) VALUES (?, ?)", (i, v.tobytes()))
        self._commit()

    def delete(self, i):
        self.c.execute("DELETE FROM t WHERE id = ?", (i,))
        self._commit()

    def search(self, q):
        return [r[0] for r in self.c.execute("SELECT id FROM vector_top_k('t_idx', ?, 10)", (q.tobytes(),)).fetchall()]

    def close(self):
        self.c.close()


ARMS = {"sqlite-vec": SqliteVec, "vec1": Vec1, "libsql": Libsql}


# ---- measurement ----


def file_sha256(path):
    """the SHA-256 of a file, read in chunks (a runbook is several GB at 1M rows); the kit gives the digest it already checked"""
    import hashlib

    h = hashlib.sha256()
    with open(path, "rb") as f:
        for blk in iter(lambda: f.read(1 << 24), b""):
            h.update(blk)
    return h.hexdigest()


def status_kb(key):
    for line in open("/proc/self/status"):
        if line.startswith(key + ":"):
            return int(line.split()[1])
    return 0


def pct(sorted_ns, p):
    if not sorted_ns:
        return 0
    return sorted_ns[min(len(sorted_ns), max(1, math.ceil(p * len(sorted_ns)))) - 1]


def exact_top(rb, live, queries, chunk=50_000):
    """the exact top 10 ids of each query over the live rows (dot product of unit vectors = cosine), in chunks of rows"""
    items = list(live.items())
    q = np.stack(queries)
    best_s = np.full((len(queries), K), -np.inf, dtype=np.float32)
    best_i = np.zeros((len(queries), K), dtype=np.int64)
    for s in range(0, len(items), chunk):
        part = items[s : s + chunk]
        m = np.stack([rb.vec(off) for _, off in part])
        ids = np.array([i for i, _ in part], dtype=np.int64)
        sc = q @ m.T
        cand_s = np.concatenate([best_s, sc], axis=1)
        cand_i = np.concatenate([best_i, np.broadcast_to(ids, (len(queries), len(ids)))], axis=1)
        top = np.argpartition(-cand_s, K - 1, axis=1)[:, :K]
        best_s = np.take_along_axis(cand_s, top, axis=1)
        best_i = np.take_along_axis(cand_i, top, axis=1)
    return [set(r.tolist()) for r in best_i]


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--arm", required=True, choices=sorted(ARMS))
    ap.add_argument("--runbook", required=True)
    ap.add_argument("--work", required=True)
    ap.add_argument("--out", required=True)
    ap.add_argument("--rate", type=float, required=True)
    ap.add_argument("--window-ops", type=int, default=0)
    ap.add_argument("--warmup", type=float, default=0.2)
    ap.add_argument("--backlog-ms", type=int, default=1000)
    ap.add_argument("--abort-s", type=float, default=30.0, help="a measured operation later than this ends the window (not sustained): an arm that cannot keep up would run for hours")
    ap.add_argument("--score-queries", type=int, default=0)
    ap.add_argument("--nprobe", type=int, default=32)
    ap.add_argument("--threads", type=int, default=6)
    ap.add_argument("--vec1-so", default="")
    ap.add_argument("--host-label", default="unlabelled")
    ap.add_argument("--runbook-sha256", default="", help="the SHA-256 of the runbook, checked by the caller (a runbook of several GB is not read twice)")
    a = ap.parse_args()
    lines = ["AGENT-MEMORY-TIMED format=1 (churn_sqlite.py)"]
    rb = Runbook(a.runbook)
    ops, live = plan(rb, a.window_ops)
    work = Path(a.work)
    work.mkdir(parents=True, exist_ok=True)
    for p in work.glob(f"{a.arm}.db*"):
        p.unlink()
    sha = a.runbook_sha256 or file_sha256(a.runbook)
    lines.append(f"RUN started={time.strftime('%Y-%m-%dT%H:%M:%SZ', time.gmtime())} host={a.host_label} cpus={len(os.sched_getaffinity(0))} python={sys.version.split()[0]}")
    lines.append(f"RUNBOOK sha256={sha} dim={rb.dim}")
    writes = sum(1 for k, _ in ops if k == "w")
    lines.append(f"PLAN operations={len(ops)} writeOperations={writes} liveRowsAtEnd={len(live)} variant={a.arm} loadOps={rb.load_ops}")
    warm = rb.load_ops + int((len(ops) - rb.load_ops) * a.warmup)
    if warm >= len(ops):
        raise SystemExit("no operation is left to measure after the load and the warm-up")
    # the replay's own bookkeeping, preallocated before the baseline like the Rust arm's (a byte per id): not charged to the engine
    present = bytearray(max(i for k, pl in ops if k == "w" for _, i, _ in pl) + 2)
    gc.collect()
    rss_base = status_kb("VmRSS") * 1024
    Path("/proc/self/clear_refs").write_text("5")
    arm = ARMS[a.arm](work, rb.dim, a)
    wlat, slat = [], []
    refused = writes_rows = 0
    failure = ""
    cpu0 = first_late = last_late = win_start = win_end = 0
    measured = 0
    aborted = -1
    t_load = time.perf_counter()
    arm.begin_load()
    start = 0
    load_s = 0.0
    loaded_rows = 0
    try:
        for idx, (kind, payload) in enumerate(ops):
            if idx < rb.load_ops:
                if kind == "w":
                    for k, i, off in payload:
                        if k == 2:
                            arm.delete(i)
                            present[i] = 0
                        else:
                            arm.put(i, rb.vec(off), present[i])
                            present[i] = 1
                continue
            if idx == rb.load_ops:
                arm.end_load()
                load_s = time.perf_counter() - t_load
                loaded_rows = sum(present)
                gc.collect()
                gc.disable()
                start = time.perf_counter_ns() + 20_000_000
            sched = start + int(((idx - rb.load_ops) * 1e9) / a.rate)
            while True:
                left = sched - time.perf_counter_ns()
                if left <= 0:
                    break
                if left > 300_000:
                    time.sleep((left - 200_000) / 1e9)
            if idx == warm:
                cpu0 = time.process_time()
                win_start = sched
            failed = False
            try:
                if kind == "s":
                    arm.search(rb.vec(payload))
                else:
                    for k, i, off in payload:
                        if k == 2:
                            arm.delete(i)
                            present[i] = 0
                        else:
                            arm.put(i, rb.vec(off), present[i])
                            present[i] = 1
            except Exception as e:  # a failed operation ends the run and is reported
                failed = True
                refused += 1
                failure = f"operation {idx}: {type(e).__name__}: {e}".replace(" ", "_")
            done = time.perf_counter_ns()
            if idx >= warm:
                lat = done - sched
                if kind == "s":
                    slat.append(lat)
                else:
                    wlat.append(lat)
                    if not failed:
                        writes_rows += sum(1 for k, _, _ in payload if k != 2)
                if measured == 0:
                    first_late = lat
                last_late = lat
                measured += 1
                win_end = done
            if failed:
                break
            if (done - sched) > a.abort_s * 1e9:
                aborted = idx
                break
        if rb.load_ops >= len(ops):
            arm.end_load()
        cpu1 = time.process_time()
        seconds = max(1e-9, (win_end - win_start) / 1e9)
        rss = status_kb("VmRSS") * 1024
        hwm = status_kb("VmHWM") * 1024
        rss_file = status_kb("RssFile") * 1024
        wlat.sort()
        slat.sort()
        recall, scored = 0.0, 0
        if aborted >= 0:  # the rows the arm holds are those of the operations applied so far
            live = live_until(ops, aborted)
        if a.score_queries > 0 and not failure:
            all_s = [p for k, p in ops if k == "s"]
            step = max(1, len(all_s) // a.score_queries)
            picked = [rb.vec(off) for off in all_s[::step][: a.score_queries]]
            truth = exact_top(rb, live, picked)
            hits = 0
            for q, t in zip(picked, truth):
                hits += len(t & set(arm.search(q)))
            scored = len(picked)
            recall = hits / (K * scored) if scored else 0.0
        backlog = last_late - first_late
        sustained = refused == 0 and aborted < 0 and backlog <= a.backlog_ms * 1_000_000
        lines.append(f"ARM {arm.describe()}")
        lines.append(f"LOAD seconds={load_s:.1f} rows={loaded_rows}")
        lines.append(
            f"RUNG rate={a.rate:.1f} sustained={str(sustained).lower()} operations={measured} achievedOps={measured / seconds:.1f} backlogMs={backlog / 1e6:.1f} "
            f"refused={refused} writeRowsPerSecond={writes_rows / seconds:.1f} writeLatencyUs(p50={pct(wlat, .5) // 1000} p99={pct(wlat, .99) // 1000} "
            f"max={pct(wlat, 1.0) // 1000} n={len(wlat)}) searchLatencyUs(p50={pct(slat, .5) // 1000} p99={pct(slat, .99) // 1000} max={pct(slat, 1.0) // 1000} "
            f"n={len(slat)}) cpuSecondsPer1000Ops={((cpu1 - cpu0) / measured * 1000) if measured else 0:.4f} rowsBuiltPerRowWritten=0.000 liveRows={len(live)} "
            f"heapBytesPerRow=0.0 bytesHeldPerRow=0.0 vmRssBytes={rss} vmHwmBytes={hwm} rssFileBytes={rss_file} rssDeltaBytes={rss - rss_base} "
            f"hwmDeltaBytes={hwm - rss_base} recallAt10={recall:.4f} scoredQueries={scored}" + (f" abortedAtOp={aborted - rb.load_ops}" if aborted >= 0 else "") + (f" failure={failure}" if failure else "")
        )
        lines.append(f"SUMMARY status={'OK' if refused == 0 else 'FAILED'} failures={refused}")
    except Exception as e:  # an engine error in the load, the build or the scoring is a failed result, kept visible
        refused += 1
        lines.append(f"SUMMARY status=FAILED failures={refused} error={type(e).__name__}:{str(e)[:200]}".replace(" ", "_"))
    finally:
        arm.close()
    out = Path(a.out)
    out.mkdir(parents=True, exist_ok=True)
    (out / "result.txt").write_text("\n".join(lines) + "\n")
    print("\n".join(lines))
    sys.exit(0 if refused == 0 else 1)


if __name__ == "__main__":
    main()
