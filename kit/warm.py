"""Puts the vector rows that the main runs use into the page cache, and checks that they are there.

    uv run --no-project python -I warm.py need <file:first:rows>...    bytes of the ranges together
    uv run --no-project python -I warm.py warm <file:first:rows>...    reads every range once, then checks
    uv run --no-project python -I warm.py check <file:first:rows>...   the resident share of every range; exit 1 below RESIDENT
    uv run --no-project python -I warm.py keep <hours> <file:first:rows>...    warms every range and then touches each of its pages every 2 s

The keep is for machines whose kernel throws out file pages in bulk although memory is free (seen: many GiB at once at the end of a
large job). Pages that are in use stay, and a page that left all the same is read again within seconds, with a line that says how many left. Locking
them (mlock) is not possible there: the limit of a user's job is 8 MiB.

A file is a u32 count, a u32 dimension, and float32 rows; rows may be `all`. Reading does not change anything, so any number of jobs may warm or
check the same file side by side. The check asks the kernel (mincore) and reads no page itself. Linux says "all resident" of a file that the caller
neither owns nor may write, so for such a file the check refuses.
"""

import ctypes
import mmap
import os
import struct
import sys
import time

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
            return (
                1 - bytes(here).count(0) / pages
            )  # a byte is 1 for a page in memory, else 0: the other bits are always 0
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


def keep(spans, hours):
    """Touches one byte of every page of the ranges every 2 s, and reads a range again when some of it had left memory."""
    maps = []
    for path, start, end in spans:
        offset = start // mmap.ALLOCATIONGRANULARITY * mmap.ALLOCATIONGRANULARITY
        with open(path, "rb") as f:
            maps.append(mmap.mmap(f.fileno(), end - offset, access=mmap.ACCESS_READ, offset=offset))
    end_at = time.monotonic() + hours * 3600
    left = 0
    while time.monotonic() < end_at:
        for (path, start, end), m in zip(spans, maps):
            share = resident(path, start, end)
            if share < 1:
                left += 1
                print(
                    f"{time.strftime('%H:%M:%S', time.gmtime())} {os.path.basename(path)}: {1 - share:.4f} of it had left memory, read again",
                    flush=True,
                )
                read(path, start, end)
            m[:: mmap.PAGESIZE]
        time.sleep(2)
    print(f"kept for {hours:g} h; pages had left memory {left} times")


def main(argv):
    hours = float(argv.pop(1)) if argv[0] == "keep" else 0
    what, spans = argv[0], [span(x) for x in argv[1:]]
    if what == "need":
        print(sum(end - start for _, start, end in spans))
        return
    if what not in ("warm", "check", "keep") or not spans:
        sys.exit("warm.py: need | warm | check <file:first:rows>..., or keep <hours> <file:first:rows>...")
    if what != "check":
        for s in spans:
            read(*s)
    low = False
    for path, start, end in spans:
        share = resident(path, start, end)
        low |= share < RESIDENT
        print(f"{os.path.basename(path)}: {(end - start) / 2**30:.2f} GiB, {share:.4f} of it in memory")
    if low:
        sys.exit(1)
    if what == "keep":
        sys.stdout.flush()
        keep(spans, hours)


if __name__ == "__main__":
    main(sys.argv[1:])
