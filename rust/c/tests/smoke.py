"""ctypes smoke of a built libtiervec: every function the header declares is exported, then a flat index adds 100 vectors and finds one.

Run: uv run --no-project python -I rust/c/tests/smoke.py <library file> <tiervec.h>   (Alpine: python3 rust/c/tests/smoke.py ...)
"""

import ctypes
import math
import re
import sys

lib_path, header = sys.argv[1], sys.argv[2]
lib = ctypes.CDLL(lib_path)

names = sorted(set(re.findall(r"\b(tv_[a-z0-9_]+)\s*\(", open(header, encoding="utf-8").read())))
assert len(names) > 20, names
missing = [n for n in names if not hasattr(lib, n)]
assert not missing, f"not exported: {missing}"
print(f"{len(names)} tv_ functions exported")

lib.tv_api_version.restype = ctypes.c_uint32
lib.tv_flat_new.argtypes = [
    ctypes.c_size_t,
    ctypes.c_int32,
    ctypes.c_int32,
    ctypes.c_size_t,
    ctypes.c_int32,
    ctypes.POINTER(ctypes.c_void_p),
]
lib.tv_flat_add.argtypes = [ctypes.c_void_p, ctypes.c_int64, ctypes.POINTER(ctypes.c_float), ctypes.c_size_t]
lib.tv_flat_search.argtypes = [
    ctypes.c_void_p,
    ctypes.POINTER(ctypes.c_float),
    ctypes.c_size_t,
    ctypes.c_size_t,
    ctypes.c_void_p,
    ctypes.POINTER(ctypes.c_int64),
    ctypes.POINTER(ctypes.c_float),
    ctypes.POINTER(ctypes.c_size_t),
]
lib.tv_flat_free.argtypes = [ctypes.c_void_p]
print(f"tv_api_version 0x{lib.tv_api_version():x}")

DIM = 8


def vec(i):
    return (ctypes.c_float * DIM)(*[math.sin(i * 0.37 + j * 1.3) for j in range(DIM)])


h = ctypes.c_void_p()
assert lib.tv_flat_new(DIM, 2, 0, 0, 2, ctypes.byref(h)) == 0  # TV_METRIC_L2, TV_QUANT_NONE, TV_SQ8_F8X4
for i in range(100):
    assert lib.tv_flat_add(h, i, vec(i), DIM) == 0
ids, scores, n = (ctypes.c_int64 * 5)(), (ctypes.c_float * 5)(), ctypes.c_size_t()
assert lib.tv_flat_search(h, vec(42), DIM, 5, None, ids, scores, ctypes.byref(n)) == 0
print(f"search: n={n.value} first={ids[0]} score={scores[0]}")
assert n.value == 5 and ids[0] == 42
lib.tv_flat_free(h)
print("OK")
