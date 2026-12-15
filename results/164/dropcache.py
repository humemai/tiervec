"""Evicts the page cache of every file under the given paths (posix_fadvise DONTNEED), so that a measure process reads them cold.

usage: dropcache.py PATH [PATH ...]

Run it after the build process has ended and before every `measure` process: the files are then read from the disk, the cgroup's file
share is that process's own, and the first query pays for its pages. Dirty pages are written first (fsync), because DONTNEED skips them.
"""

import os
import sys


def evict(path: str) -> int:
    files = 0
    for root, _, names in os.walk(path):
        for name in names:
            fd = os.open(os.path.join(root, name), os.O_RDONLY)
            try:
                os.fsync(fd)
                os.posix_fadvise(fd, 0, 0, os.POSIX_FADV_DONTNEED)
            finally:
                os.close(fd)
            files += 1
    return files


def main() -> int:
    if len(sys.argv) < 2:
        print(__doc__, file=sys.stderr)
        return 2
    total = 0
    for p in sys.argv[1:]:
        if os.path.isfile(p):
            fd = os.open(p, os.O_RDONLY)
            try:
                os.fsync(fd)
                os.posix_fadvise(fd, 0, 0, os.POSIX_FADV_DONTNEED)
            finally:
                os.close(fd)
            total += 1
        elif os.path.isdir(p):
            total += evict(p)
        else:
            print(f"dropcache: {p} is not a file or directory", file=sys.stderr)
            return 1
    print(f"dropcache: {total} files evicted")
    return 0


if __name__ == "__main__":
    sys.exit(main())
