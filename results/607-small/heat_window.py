"""Description of the host's throttling while a cell's rounds ran (kit tiervec-prefetch607-small-20261218). It never decides anything.
usage: heat_window.py START END SAMPLES
  START, END  Unix seconds of the first and the last timed round (the example prints them as `ROUNDS epoch_start` and `ROUNDS epoch_end`)
  SAMPLES     the Worker's live samples file (HUMEMOPS_RUN_SAMPLES): one JSON object per line, `t` epoch seconds, `throttle_ms` cumulative counter
Prints one line `HEAT throttle_ms_grew=N ...` (N between the last sample at or before START and the first at or after END), or `HEAT none reason=...` when
the samples are missing or do not bracket the rounds. Always exits 0 for those; 2 for a usage error. The paired ratio of a round is taken inside one
process with the arms alternating, so a throttle step hits both arms; the number is a description of the host, not a validity rule."""
import json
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
        print("HEAT none reason=samples-unreadable error=%s" % type(e).__name__)
        return 0
    ts.sort()
    before = [s for s in ts if s[0] <= first]
    after = [s for s in ts if s[0] >= last]
    if not before or not after:
        print("HEAT none reason=samples-do-not-bracket-the-rounds samples=%d" % len(ts))
        return 0
    lo, hi = before[-1], after[0]
    print("HEAT throttle_ms_grew=%d bracket=%.0f..%.0f" % (hi[1] - lo[1], lo[0], hi[0]))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
