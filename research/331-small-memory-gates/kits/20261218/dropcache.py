"""Drop the clean page cache of every file below a directory with posix_fadvise(DONTNEED) (no root needed). Used as the --drop-cache command of the small_gate program."""
import os
import sys

n = 0
skipped = 0
for root, _dirs, files in os.walk(sys.argv[1]):
    for f in files:
        try:
            fd = os.open(os.path.join(root, f), os.O_RDONLY)
        except OSError:
            skipped += 1
            continue
        try:
            os.posix_fadvise(fd, 0, 0, os.POSIX_FADV_DONTNEED)
            n += 1
        finally:
            os.close(fd)
print("fadvise DONTNEED on", n, "files,", skipped, "skipped", flush=True)
# a drop that skipped a file, or found none, would leave pages cached: the gate must not read its cold opens as cold
sys.exit(0 if n > 0 and skipped == 0 else 1)
