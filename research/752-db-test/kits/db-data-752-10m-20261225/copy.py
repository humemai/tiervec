"""Copy stdin to argv[1] at most argv[2] MB/s, flushed as it goes, and check that the first argv[4] bytes of rows are the original file
(its header is argv[3]) by sha256 argv[5]. Writes the sha256 of the output beside it."""
import hashlib, os, sys, time

out, rate, orig, rows_bytes, want = sys.argv[1], float(sys.argv[2]) * 1e6, sys.argv[3], int(sys.argv[4]), sys.argv[5]
with open(orig, "rb") as f:
    old = hashlib.sha256(f.read(8))
new, done, synced, t0 = hashlib.sha256(), 0, 0, time.monotonic()
with open(out, "wb") as f:
    while chunk := sys.stdin.buffer.read(4 << 20):
        start, end = max(8 - done, 0), max(min(8 + rows_bytes - done, len(chunk)), 0)
        old.update(chunk[start:end])
        new.update(chunk)
        f.write(chunk)
        done += len(chunk)
        if done - synced >= 64 << 20:
            f.flush()
            os.fdatasync(f.fileno())
            os.posix_fadvise(f.fileno(), synced, done - synced, os.POSIX_FADV_DONTNEED)
            synced = done
        time.sleep(max(0.0, done / rate - (time.monotonic() - t0)))
    f.flush()
    os.fsync(f.fileno())
if old.hexdigest() != want:
    sys.exit(f"the original file has sha256 {old.hexdigest()}, not {want}")
print(f"{new.hexdigest()}  {out}")
