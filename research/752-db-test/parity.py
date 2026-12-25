#!/usr/bin/env python3
"""Compares recall at the same effort: the library driver's result lines against this harness's, checkpoint by checkpoint.

For the common way the two must agree within 0.005. For tiervec's own way the harness must not be more than 0.005 below."""

import json
import sys

LIMIT = 0.005


def recalls(path):
    with open(path) as f:
        line = json.loads(f.read().splitlines()[-1])
    return [c["recall"] for c in line["checkpoints"]]


def main(out, pairs):
    bad = False
    print("| engine | library driver, checkpoint 0 and lowest | database harness | largest gap |")
    print("|---|---|---|---|")
    for pair in pairs:
        name, library = pair.split("=")
        a, b = recalls(f"{out}/{library}.lib.jsonl"), recalls(f"{out}/{name}.jsonl")
        gap = max(abs(x - y) for x, y in zip(a, b, strict=True))
        # the own way is another index build (segments in tables, not the adapter's): it may only not fall short of the library
        if name == "tiervec-own":
            gap = max(max(x - y for x, y in zip(a, b, strict=True)), 0.0)
        bad |= gap > LIMIT
        print(f"| {name} | {a[0]:.4f}, {min(a):.4f} | {b[0]:.4f}, {min(b):.4f} | {gap:.4f}{' FAILED' if gap > LIMIT else ''} |")
    sys.exit(1 if bad else 0)


if __name__ == "__main__":
    main(sys.argv[1], sys.argv[2:])
