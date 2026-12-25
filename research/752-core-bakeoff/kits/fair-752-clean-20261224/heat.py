"""The heat rule of a timed run (humemai/tiervec#752), the same for every library; it reads the CPU package's counter and nothing of the results.

    uv run --no-project python -I heat.py <heat.tsv> <result.jsonl>

heat.tsv: lines of <unix seconds> <tab> <package_throttle_total_time_ms>, the first from before the run and the last from after it. The measured time is
from the first operation of the paced stream (the result line's stream_start_unix_s) to the end of the run: the stream with its checkpoints, the drain,
and the search at equal recall. Prints the line for env.txt; exit 1 when the package was throttled for more than LIMIT of the measured time, exit 2
when that cannot be told."""

import json
import sys
from pathlib import Path

LIMIT = 0.01


def at(samples, t):
    """The counter at time t, linear between the samples around it."""
    for (t0, v0), (t1, v1) in zip(samples, samples[1:]):
        if t0 <= t <= t1:
            return v0 + (v1 - v0) * ((t - t0) / (t1 - t0) if t1 > t0 else 0)
    raise ValueError(f"no sample around {t}")


def measured(samples, start):
    """(throttled seconds, measured seconds) from `start` to the last sample."""
    end, last = samples[-1]
    if end <= start:
        raise ValueError("the last sample is not after the start of the stream")
    return (last - at(samples, start)) / 1000, end - start


def main(argv):
    try:
        samples = [(float(t), float(v)) for t, v in (x.split("\t") for x in Path(argv[0]).read_text().splitlines())]
        start = json.loads(Path(argv[1]).read_text().splitlines()[-1])["stream_start_unix_s"]
        throttled, seconds = measured(samples, start)
    except (OSError, ValueError, KeyError, IndexError) as e:
        print(f"package heat: cannot be told: {e}")
        return 2
    print(f"package throttled in the measured time: {throttled:.1f} s of {seconds:.1f} s ({100 * throttled / seconds:.2f}%)")
    return 1 if throttled > LIMIT * seconds else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
