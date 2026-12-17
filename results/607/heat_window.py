"""Heat rule of kit tiervec-prefetch607-20261215 (as heat_check.py of kit tiervec-gates-20261215i, with the window given in epoch seconds).
usage: heat_window.py START END SAMPLES
  START, END  Unix seconds of the first and the last timed round (the example prints them as `ROUNDS epoch_start` and `ROUNDS epoch_end`)
  SAMPLES     the Worker's live samples file (HUMEMOPS_RUN_SAMPLES): one JSON object per line, `t` epoch seconds, `throttle_ms` cumulative counter
One sample period (the median spacing) is added on each side. Throttled = throttle_ms grew between the first and the last sample inside that span.
Prints one line `HEAT verdict=throttled|clean|no-samples ...`; exit 0 clean, 1 throttled, 3 not decidable (samples missing or not covering the span), 2 usage or a fault."""
import json
import statistics
import sys


def main(argv):
    if len(argv) != 4:
        print(__doc__)
        return 2
    first, last, path = float(argv[1]), float(argv[2]), argv[3]
    ts = []
    try:
        with open(path) as f:
            for line in f:
                line = line.strip()
                if line:
                    d = json.loads(line)
                    ts.append((float(d["t"]), int(d["throttle_ms"])))
    except (OSError, ValueError, KeyError, TypeError) as e:
        print("HEAT verdict=no-samples reason=samples-unreadable error=%s" % type(e).__name__)
        return 3
    ts.sort()
    if len(ts) < 2:
        print("HEAT verdict=no-samples reason=fewer-than-2-samples")
        return 3
    period = statistics.median(b[0] - a[0] for a, b in zip(ts, ts[1:]))
    lo, hi = first - period, last + period
    inside = [s for s in ts if lo <= s[0] <= hi]
    if len(inside) < 2 or not (ts[0][0] <= lo and ts[-1][0] >= hi):
        print("HEAT verdict=no-samples reason=samples-do-not-cover-span start=%.0f end=%.0f period=%.1f" % (first, last, period))
        return 3
    grew = inside[-1][1] - inside[0][1]
    print("HEAT verdict=%s throttle_ms_grew=%d samples=%d roundsStart=%.0f roundsEnd=%.0f periodS=%.1f"
          % ("throttled" if grew > 0 else "clean", grew, len(inside), first, last, period))
    return 1 if grew > 0 else 0


if __name__ == "__main__":
    try:
        sys.exit(main(sys.argv))
    except SystemExit:
        raise
    except BaseException as e:  # a fault of this helper is 2, never 1 (1 means throttled)
        print("HEAT helper-fault %s: %s" % (type(e).__name__, e), file=sys.stderr)
        sys.exit(2)
