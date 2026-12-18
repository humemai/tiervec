"""Drop the clean page cache of every file below a directory with posix_fadvise(DONTNEED) (no root needed). Used as the --drop-cache command of the small_gate program."""
import os
import sys

n = 0
for root, _dirs, files in os.walk(sys.argv[1]):
    for f in files:
        try:
            fd = os.open(os.path.join(root, f), os.O_RDONLY)
        except OSError:
            continue
        try:
            os.posix_fadvise(fd, 0, 0, os.POSIX_FADV_DONTNEED)
            n += 1
        finally:
            os.close(fd)
print("fadvise DONTNEED on", n, "files", flush=True)
