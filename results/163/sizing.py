#!/usr/bin/env python3
"""sizing.py: how often a figure of this study would end INVALID or WEAK, from the kit's own rules (report.interval, report.verdict, spec.py).
Nothing here is measured: the spread of one JVM run around its arm (the standard deviation of ln(value), "s") is ASSUMED, over a range. A run's
value is drawn as ln(arm) + N(0, s); an arm's value of a round is the mean of k runs in logs (the geometric mean); a round ratio is B over A, the
A/A ratio Z over A. 1,000 simulated studies per line, 300 bootstrap resamples each (the study uses 10,000). Standard library only.
Usage: sizing.py [PLANNED_ROUNDS ...]; without arguments the planned and the minimum clean rounds of spec.py."""
import math
import random
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import report  # noqa: E402
import spec  # noqa: E402

SPREADS = (0.01, 0.02, 0.03, 0.04, 0.06)
STUDIES = 1000
RESAMPLES = 300


def simulate(rng: random.Random, s: float, true: float, n: int, k: int, minc: int) -> tuple:
    se = s / math.sqrt(k)
    count = {"INVALID": 0, "WEAK": 0, "COST": 0, "WITHIN": 0, "AT THE MARGIN": 0}
    widths = []
    for _ in range(STUDIES):
        ratios, aa = [], []
        for _ in range(n):
            a, b, z = rng.gauss(0, se), rng.gauss(math.log(true), se), rng.gauss(0, se)
            ratios.append(math.exp(b - a))
            aa.append(z - a)
        _, lo, hi = report.interval(ratios, RESAMPLES)
        label, _why = report.verdict(n, lo, hi, math.exp(sum(aa) / n), minc)
        count[label] += 1
        widths.append(hi / lo)
    widths.sort()
    return count, widths[STUDIES // 2]


def main() -> None:
    main_phase = spec.PHASES["main"]
    rounds = [int(a) for a in sys.argv[1:]] or [main_phase["planned"], main_phase["minc"]]
    figures = len(spec.FAMS) * len(spec.FIGURES)
    print(f"{spec.KIT}: {figures} figures; margin {spec.MARGIN}, A/A band {spec.AA_BAND}, width limits {spec.WIDTH_ANY} and {spec.WIDTH_AT_MARGIN}; "
          f"{STUDIES} simulated studies per line, assumed spreads (not measured)")
    print("| runs per arm per round | rounds | s | true B/A | INVALID | WEAK | WITHIN | AT THE MARGIN | COST | median upper/lower | all figures read* |")
    print("| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |")
    for k in sorted({w["slots"]["main"] for w in spec.WORKLOADS.values()}, reverse=True):
        for n in rounds:
            for s in SPREADS:
                for true in (1.0, spec.MARGIN):
                    rng = random.Random(f"{k}.{n}.{s}.{true}")
                    c, width = simulate(rng, s, true, n, k, min(n, main_phase["minc"]))
                    unread = (c["INVALID"] + c["WEAK"]) / STUDIES
                    cells = " | ".join(f"{100 * c[x] / STUDIES:.1f}%" for x in ("INVALID", "WEAK", "WITHIN", "AT THE MARGIN", "COST"))
                    print(f"| {k} | {n} | {s:.2f} | {true:.2f} | {cells} | {width:.4f} | {100 * (1 - unread) ** figures:.1f}% |")
    print("* as if the figures were independent of each other and all had this spread and this true ratio.")


if __name__ == "__main__":
    main()
