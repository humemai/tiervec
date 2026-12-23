"""The CPU time a query of both walks at equal recall@10, from the output of rust/examples/onebit803.rs `search`.

uv run --no-project python research/803-onebit-walk/table.py RUN.tsv ...

Per round and walk the time at a recall is read off the curve of that round (linear between the two efforts around it). The saving of a round is
1 - new / old. Printed: the median over the rounds, and the smallest and largest round.
"""
import statistics
import sys
from collections import defaultdict
from pathlib import Path

LEVELS = (0.90, 0.95, 0.97, 0.98)


def at(curve, recall):
    """time at `recall` on [(recall, time)], None outside the measured range"""
    for (r0, t0), (r1, t1) in zip(curve, curve[1:]):
        if r0 <= recall <= r1 and r1 > r0:
            return t0 + (t1 - t0) * (recall - r0) / (r1 - r0)
    return None


def spread(values, form):
    return f"{form(statistics.median(values))} ({form(min(values))} to {form(max(values))})"


def main(files):
    print("| file | case | recall@10 | 8-bit walk, us | 1-bit walk, us | saved |")
    print("|---|---|---|---|---|---|")
    for file in files:
        runs = defaultdict(list)  # (case, round, walk) -> [(recall, time)] by effort
        for line in Path(file).read_text().splitlines()[1:]:
            case, rnd, walk, _ef, recall, us = line.split("\t")
            runs[case, int(rnd), walk].append((float(recall), float(us)))
        cases = dict.fromkeys(k[0] for k in runs)
        rounds = sorted({k[1] for k in runs})
        for case in cases:
            for level in LEVELS:
                pairs = [(at(runs[case, r, "old"], level), at(runs[case, r, "new"], level)) for r in rounds]
                pairs = [(a, b) for a, b in pairs if a is not None and b is not None]
                if not pairs:
                    continue
                old = spread([a for a, _ in pairs], lambda x: f"{x:.0f}")
                new = spread([b for _, b in pairs], lambda x: f"{x:.0f}")
                saved = spread([1 - b / a for a, b in pairs], lambda x: f"{100 * x:.0f}%")
                print(f"| {Path(file).stem} | {case} | {level} | {old} | {new} | {saved} |")


if __name__ == "__main__":
    main(sys.argv[1:])
