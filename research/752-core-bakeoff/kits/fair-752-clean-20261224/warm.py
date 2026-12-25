"""Puts the vector rows that the main runs use into the page cache, and checks that they are there (humemai/tiervec#752).

    uv run --no-project python -I warm.py need <file:first:rows>...    bytes of the ranges together
    uv run --no-project python -I warm.py warm <file:first:rows>...    reads every range once, then checks
    uv run --no-project python -I warm.py check <file:first:rows>...   the resident share of every range; exit 1 below RESIDENT

A file is a u32 count, a u32 dimension, and float32 rows; rows may be `all`. Reading does not change anything, so any number of jobs may warm or
check the same file side by side. The check asks the kernel (mincore) and reads no page itself. Linux says "all resident" of a file that the caller
neither owns nor may write, so for such a file the check refuses.
"""

import ctypes
import mmap
import os
import struct
import sys

RESIDENT = 0.995
CHUNK = 8 << 20


def span(spec):
    """(path, first byte, byte after the last) of <file>:<first row>:<rows>."""
    path, first, rows = spec.rsplit(":", 2)
    with open(path, "rb") as f:
        count, dim = struct.unpack("<II", f.read(8))
    first = int(first)
    rows = count - first if rows == "all" else int(rows)
    start = 8 + first * dim * 4
    end = start + rows * dim * 4
    if rows <= 0 or end > os.path.getsize(path):
        sys.exit(f"warm: {path} ends before row {first + rows}")
    return path, start, end


def resident(path, start, end):
    """The share of the pages of this range that are in memory."""
    st = os.stat(path)
    if st.st_uid != os.geteuid() and not os.access(path, os.W_OK):
        sys.exit(f"warm: {path} is another user's and not writable: the kernel does not say what of it is in memory")
    libc = ctypes.CDLL(None, use_errno=True)
    libc.mmap.restype = ctypes.c_void_p
    libc.mmap.argtypes = [ctypes.c_void_p, ctypes.c_size_t, ctypes.c_int, ctypes.c_int, ctypes.c_int, ctypes.c_long]
    libc.mincore.argtypes = [ctypes.c_void_p, ctypes.c_size_t, ctypes.c_void_p]
    libc.munmap.argtypes = [ctypes.c_void_p, ctypes.c_size_t]
    page = mmap.PAGESIZE
    offset = start // page * page
    length = end - offset
    pages = (length + page - 1) // page
    with open(path, "rb") as f:
        at = libc.mmap(None, length, mmap.PROT_READ, mmap.MAP_SHARED, f.fileno(), offset)
        if at in (None, ctypes.c_void_p(-1).value):
            sys.exit(f"warm: cannot map {path}: {os.strerror(ctypes.get_errno())}")
        try:
            here = (ctypes.c_ubyte * pages)()
            if libc.mincore(at, length, here):
                sys.exit(f"warm: mincore of {path}: {os.strerror(ctypes.get_errno())}")
            return sum(b & 1 for b in here) / pages
        finally:
            libc.munmap(at, length)


def read(path, start, end):
    with open(path, "rb", buffering=0) as f:
        f.seek(start)
        left = end - start
        buffer = bytearray(CHUNK)
        while left:
            n = f.readinto(memoryview(buffer)[: min(CHUNK, left)])
            if not n:
                sys.exit(f"warm: {path}: short read")
            left -= n


def main(argv):
    what, spans = argv[0], [span(x) for x in argv[1:]]
    if what == "need":
        print(sum(end - start for _, start, end in spans))
        return
    if what not in ("warm", "check") or not spans:
        sys.exit("warm.py: need | warm | check <file:first:rows>...")
    if what == "warm":
        for s in spans:
            read(*s)
    low = False
    for path, start, end in spans:
        share = resident(path, start, end)
        low |= share < RESIDENT
        print(f"{os.path.basename(path)}: {(end - start) / 2**30:.2f} GiB, {share:.4f} of it in memory")
    if low:
        sys.exit(1)


if __name__ == "__main__":
    main(sys.argv[1:])
