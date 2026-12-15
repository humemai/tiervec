"""Evicts the page cache of every file under the given paths (posix_fadvise DONTNEED), then checks with mincore(2) that it worked.

usage: dropcache.py PATH [PATH ...]

PATH is a database file (the file and its -wal and -shm are evicted) or a checkpoint directory made by `MemRss build` (it holds the marker
file memrss-arm.txt; every regular file under it is evicted). Any other directory is refused, so the script never touches files that the
benchmark did not make. A symbolic link (the database file or its -wal or -shm) is refused, never followed, and an error while walking a directory stops the script (exit 1).

Run it after the build process has ended and before every `measure` process: the files are then read from the disk, the cgroup's file
share is that process's own, and the first query pays for its pages. Dirty pages are written first (fsync), because DONTNEED skips them.

DONTNEED is only a hint and does nothing on some filesystems (tmpfs keeps every page). So the script then maps each file and asks the
kernel which pages are resident. It prints one line, `DROPCACHE {json}`, with `bytes`, `resident_bytes` and `evicted`, and exits 3 when
more than 1 percent of the bytes (and more than 1 MiB) are still resident. Keep the output as `evict-rN.log` beside `measure-rN.log`:
report.py shows it as the `cold` column and `--check` refuses a repeat whose cache was not verified evicted. Do not measure on a
filesystem where it exits 3 (tmpfs, or a file held by another process).
"""

import ctypes
import json
import mmap
import os
import sys

_libc = ctypes.CDLL(None, use_errno=True)
_libc.mincore.argtypes = [ctypes.c_void_p, ctypes.c_size_t, ctypes.c_void_p]
_PAGE = mmap.PAGESIZE


def resident_bytes(fd: int, size: int) -> int:
    """bytes of the file that sit in the page cache, from mincore(2) on a private mapping that is never touched"""
    if size == 0:
        return 0
    with mmap.mmap(fd, size, access=mmap.ACCESS_COPY) as mm:
        buf = (ctypes.c_char * size).from_buffer(mm)
        try:
            vec = (ctypes.c_ubyte * ((size + _PAGE - 1) // _PAGE))()
            if _libc.mincore(ctypes.addressof(buf), size, vec) != 0:
                err = ctypes.get_errno()
                raise OSError(err, os.strerror(err), "mincore")
            return sum(v & 1 for v in vec) * _PAGE
        finally:
            del buf


def evict_file(path: str) -> tuple[int, int]:
    """(size, resident bytes after the eviction)"""
    fd = os.open(path, os.O_RDONLY)
    try:
        os.fsync(fd)
        os.posix_fadvise(fd, 0, 0, os.POSIX_FADV_DONTNEED)
        size = os.fstat(fd).st_size
        return size, resident_bytes(fd, size)
    finally:
        os.close(fd)


MARKER = "memrss-arm.txt"


def own_files(p: str) -> list[str]:
    """the files of one PATH argument; raises when it is a link, not the benchmark's own, or cannot be walked"""
    if os.path.islink(p):
        raise OSError(f"{p} is a symbolic link: refused")
    if os.path.isfile(p):
        sidecars = [p + e for e in ("-wal", "-shm") if os.path.lexists(p + e)]
        for s in sidecars:
            if os.path.islink(s):
                raise OSError(f"{s} is a symbolic link: refused")
        return [p] + sidecars
    if os.path.isdir(p):
        if not os.path.isfile(os.path.join(p, MARKER)):
            raise OSError(f"{p} is a directory without {MARKER}: not a MemRss checkpoint, refused")

        def fail(e: OSError) -> None:
            raise e

        out = []
        for r, dirs, names in os.walk(p, onerror=fail, followlinks=False):
            for n in dirs + names:
                if os.path.islink(os.path.join(r, n)):
                    raise OSError(f"{os.path.join(r, n)} is a symbolic link: refused")
            out += [os.path.join(r, n) for n in names]
        return out
    raise OSError(f"{p} is not a file or directory")


def main() -> int:
    if len(sys.argv) < 2:
        print(__doc__, file=sys.stderr)
        return 2
    files, total, resident = 0, 0, 0
    for p in sys.argv[1:]:
        try:
            paths = own_files(p)
        except OSError as e:
            print(f"dropcache: {e}", file=sys.stderr)
            return 1
        for f in paths:
            size, res = evict_file(f)
            files += 1
            total += size
            resident += res
    evicted = resident <= max(total // 100, 1 << 20)
    print("DROPCACHE " + json.dumps({"files": files, "bytes": total, "resident_bytes": resident, "evicted": evicted}))
    if not evicted:
        print(f"dropcache: {resident} of {total} bytes are still in the page cache: not cold", file=sys.stderr)
        return 3
    return 0


if __name__ == "__main__":
    sys.exit(main())
