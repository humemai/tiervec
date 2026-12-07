"""freqlog.py OUT.csv STOPFILE [MAX_S] [--root DIR]: sample scaling_cur_freq (kHz) of cpus 8 to 11 at 10 Hz.

Writes one line per sample, `t_ns,cpu8,cpu9,cpu10,cpu11`, with t_ns = time.monotonic_ns() (CLOCK_MONOTONIC, the clock of System.nanoTime() on Linux, so the
scorer can place a sample inside a JVM trace interval). The wrapper run_diag.sh starts it on core 15 before each JVM and stops it by creating STOPFILE; it also
stops on SIGTERM, SIGINT or after MAX_S seconds (default 3600). It reads sysfs only and writes nothing but OUT.
Usage: uv run --no-project python -I freqlog.py OUT.csv STOPFILE [MAX_S] [--root /sys/devices/system/cpu]"""
import os
import signal
import sys
import time

CPUS = (8, 9, 10, 11)
PERIOD_NS = 100_000_000
STOP = [False]


def _stop(_sig, _frm):
    STOP[0] = True


def main(argv):
    root = "/sys/devices/system/cpu"
    args = list(argv[1:])
    if "--root" in args:
        i = args.index("--root")
        root = args[i + 1]
        del args[i:i + 2]
    if len(args) < 2:
        print(__doc__, file=sys.stderr)
        return 2
    out, stopfile = args[0], args[1]
    max_s = float(args[2]) if len(args) > 2 else 3600.0
    fds = [os.open("%s/cpu%d/cpufreq/scaling_cur_freq" % (root, c), os.O_RDONLY) for c in CPUS]
    signal.signal(signal.SIGTERM, _stop)
    signal.signal(signal.SIGINT, _stop)
    t_end = time.monotonic_ns() + int(max_s * 1e9)
    nxt = time.monotonic_ns()
    with open(out, "w", encoding="utf-8") as f:
        f.write("# t_ns,cpu8,cpu9,cpu10,cpu11 (scaling_cur_freq kHz; t_ns = time.monotonic_ns())\n")
        f.flush()
        while not STOP[0]:
            now = time.monotonic_ns()
            if now >= t_end or os.path.exists(stopfile):
                break
            if now >= nxt:
                vals = [os.pread(fd, 32, 0).decode().strip() for fd in fds]
                f.write("%d,%s\n" % (now, ",".join(vals)))
                f.flush()
                nxt += PERIOD_NS
                if nxt < now:
                    nxt = now + PERIOD_NS
            else:
                time.sleep(min(0.005, (nxt - now) / 1e9))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
