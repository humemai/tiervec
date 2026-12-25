"""Save, log, and reopen through the C interface: build, save, change rows, search, close; open in a new process and search again. The answers
must be equal, and a saved file with one bit flipped must be an error.

uv run --no-project --with numpy python roundtrip.py ADAPTER.so POOL.bin QUERIES.bin DIR [--rows N] [--changes N] [--count] [--no-log]

POOL and QUERIES are big-ann files (u32 n, u32 d, float32 rows); POOL holds the rows and the fresh rows of the changes. The changes are 50 percent
adds, 30 percent updates (delete and add) and 20 percent deletes of old rows. DIR takes the saved index and its log, removed at the end.
Without the log the file is saved after the changes. Prints one JSON line.
"""

import argparse
import ctypes as C
import json
import os
import subprocess
import sys
import time
from pathlib import Path

import numpy as np

PARAMS = {
    "repr": "scalar",
    "bits": 8,
    "rerank": "none",
    "R": 28,
    "max_degree": 32,
    "L_build": 40,
    "alpha": 1.2,
    "scalar_std": 3.0,
}
EFFORT = 96.0
K = 10
THREADS = 4


def big_ann(path):
    n, d = np.fromfile(path, dtype=np.uint32, count=2)
    rows = min(int(n), (os.path.getsize(path) - 8) // (4 * int(d)))  # a prefix of a larger file keeps its count
    return np.memmap(path, dtype=np.float32, mode="r", offset=8, shape=(rows, int(d)))


class Adapter:
    def __init__(self, so):
        self.lib = C.CDLL(so)
        self.lib.bk_last_error.restype = C.c_char_p

    def call(self, name, *args):
        rc = getattr(self.lib, name)(*args)
        if rc != 0:
            handle = args[0] if isinstance(args[0], C.c_void_p) else None
            raise RuntimeError(f"{name}: {rc} {self.lib.bk_last_error(handle).decode()}")

    def stats(self, h):
        buf, need = C.create_string_buffer(1 << 16), C.c_size_t()
        self.call("bk_stats", h, buf, C.c_size_t(len(buf)), C.byref(need))
        return json.loads(buf.value)


def vec(a):
    return a.ctypes.data_as(C.POINTER(C.c_float))


def answers(a, h, queries):
    out = []
    ids, dist, n = (C.c_uint64 * K)(), (C.c_float * K)(), C.c_uint32()
    for q in queries:
        a.call("bk_search", h, vec(q), K, C.c_double(EFFORT), ids, dist, C.byref(n))
        out.append([list(ids[: n.value]), list(dist[: n.value])])
    return out


def memory():
    status = dict(line.split(":", 1) for line in Path("/proc/self/status").read_text().splitlines())
    return {k: round(int(status[k].split()[0]) / 1024) for k in ("RssAnon", "VmHWM")}


def open_only(so, path, query_path, params):
    a = Adapter(so)
    queries = np.array(big_ann(query_path)[:1000])
    before = memory()
    h = C.c_void_p()
    t = time.perf_counter()
    a.call("bk_load", path.encode(), queries.shape[1], 1, params.encode(), THREADS, C.byref(h))
    load_s = time.perf_counter() - t
    answers(a, h, queries[:1])
    first_s = time.perf_counter() - t
    loaded = memory()
    print(
        json.dumps(
            {
                "load_s": load_s,
                "open_and_first_search_s": first_s,
                "anon_mib": loaded["RssAnon"] - before["RssAnon"],
                "peak_rss_mib": loaded["VmHWM"],
                "stats": a.stats(h),
                "answers": answers(a, h, queries),
            }
        )
    )


def main():
    if sys.argv[1] == "--open":
        return open_only(*sys.argv[2:6])
    p = argparse.ArgumentParser()
    for name in ("adapter", "pool", "queries", "dir"):
        p.add_argument(name)
    p.add_argument("--rows", type=int, default=100_000)
    p.add_argument("--changes", type=int, default=10_000)
    p.add_argument("--count", action="store_true", help="count the changed lists and pages of every operation")
    p.add_argument("--no-log", action="store_true")
    p.add_argument("--drop-cache", action="store_true", help="drop the saved files from the page cache before the open")
    args = p.parse_args()
    pool, queries = big_ann(args.pool), np.array(big_ann(args.queries)[:1000])
    dim, rows = pool.shape[1], args.rows
    a = Adapter(args.adapter)
    params = json.dumps(
        PARAMS | {"capacity_hint": rows + rows // 4, "log": not args.no_log, "count_changes": args.count}
    )
    h = C.c_void_p()
    a.call("bk_open", dim, 1, params.encode(), THREADS, C.byref(h))
    ids = np.arange(1, rows + 1, dtype=np.uint64)
    t = time.perf_counter()
    a.call("bk_build", h, C.c_uint64(rows), ids.ctypes.data_as(C.POINTER(C.c_uint64)), vec(pool[:rows]))
    build_s = time.perf_counter() - t
    path = Path(args.dir) / "roundtrip.idx"
    log = Path(f"{path}.log")
    path.unlink(missing_ok=True)
    save_s = None

    def save():
        nonlocal save_s
        t = time.perf_counter()
        a.call("bk_save", h, str(path).encode())
        save_s = time.perf_counter() - t

    if not args.no_log:
        save()
    rng = np.random.default_rng(1)
    old = iter(rng.permutation(rows) + 1)
    did, fresh, changed = C.c_uint32(), rows, 0
    cpu = time.process_time()
    for kind in rng.choice(3, size=args.changes, p=[0.5, 0.3, 0.2]):
        row = None
        if kind != 0:
            row = int(next(old))
            a.call("bk_remove", h, C.c_uint64(row))
            a.call("bk_maintain", h, C.c_uint64(1000), C.byref(did))
        if kind != 2:
            a.call("bk_add", h, C.c_uint64(row if kind == 1 else fresh + 1), vec(pool[fresh]))
            fresh += 1
        changed += 1
    cpu = time.process_time() - cpu
    before = answers(a, h, queries)
    stats = a.stats(h)
    if args.no_log:
        save()
    a.call("bk_close", h)
    os.sync()
    if args.drop_cache:
        for f in (path, log):
            if f.exists():
                with f.open("rb") as handle:
                    os.posix_fadvise(handle.fileno(), 0, 0, os.POSIX_FADV_DONTNEED)
    child = subprocess.run(
        [sys.executable, __file__, "--open", args.adapter, str(path), args.queries, params],
        stdout=subprocess.PIPE,
        check=True,
        text=True,
    )
    opened = json.loads(child.stdout)
    equal = sum(x == y for x, y in zip(before, opened.pop("answers")))
    size = path.stat().st_size
    log_bytes = log.stat().st_size if log.exists() else 0
    with path.open("r+b") as f:
        f.seek(size // 2)
        byte = f.read(1)
        f.seek(size // 2)
        f.write(bytes([byte[0] ^ 1]))
    bad = C.c_void_p()
    rc = a.lib.bk_load(str(path).encode(), dim, 1, params.encode(), THREADS, C.byref(bad))
    path.unlink()
    log.unlink(missing_ok=True)
    print(
        json.dumps(
            {
                "rows": rows,
                "changed_rows": changed,
                "queries": len(queries),
                "equal_answers": equal,
                "build_s": round(build_s, 1),
                "save_s": round(save_s, 3),
                "file_bytes": size,
                "log_bytes": log_bytes,
                "log_kb_per_changed_row": round(log_bytes / 1000 / max(changed, 1), 2),
                "change_cpu_s_per_1000": round(cpu / max(changed, 1) * 1000, 3),
                "one_bit_flipped_rc": rc,
                "cache_dropped": args.drop_cache,
                "open": {k: v for k, v in opened.items() if k != "stats"},
                "changes": stats.get("changes"),
                "load_1min": os.getloadavg()[0],
            }
        )
    )
    if equal != len(queries) or rc == 0:
        sys.exit(1)


if __name__ == "__main__":
    main()
