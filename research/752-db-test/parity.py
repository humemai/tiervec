#!/usr/bin/env python3
"""Compares recall at the same effort: the library driver's result lines against this harness's, checkpoint by checkpoint.

For the common way the two must agree within 0.005. For tiervec's own way the harness must not be more than 0.005 below. In the aging stream
(`--aging`) an index is rebuilt at a moment that depends on timing, so single checkpoints differ both ways: the mean over the checkpoints is judged."""

import json
import sys

LIMIT = 0.005


def recalls(path):
    with open(path) as f:
        line = json.loads(f.read().splitlines()[-1])
    return [c["recall"] for c in line["checkpoints"]]


def main(out, pairs, aging):
    bad = False
    print(f"| engine | library driver, checkpoint 0 and lowest | database harness | {'mean' if aging else 'largest'} gap |")
    print("|---|---|---|---|")
    for pair in pairs:
        name, library = pair.split("=")
        a, b = recalls(f"{out}/{library}.lib.jsonl"), recalls(f"{out}/{name}.jsonl")
        diffs = [x - y for x, y in zip(a, b, strict=True)]
        gap = abs(sum(diffs) / len(diffs)) if aging else max(map(abs, diffs))
        # the own way is another index build (segments in tables, not the adapter's): it may only not fall short of the library
        if name.startswith("tiervec-own"):
            gap = max(sum(diffs) / len(diffs) if aging else max(diffs), 0.0)
        bad |= gap > LIMIT
        print(f"| {name} | {a[0]:.4f}, {min(a):.4f} | {b[0]:.4f}, {min(b):.4f} | {gap:.4f}{' FAILED' if gap > LIMIT else ''} |")
    sys.exit(1 if bad else 0)


if __name__ == "__main__":
    main(sys.argv[1], [a for a in sys.argv[2:] if a != "--aging"], "--aging" in sys.argv[2:])
