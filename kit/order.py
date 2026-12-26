"""Prints the runs in the order to start them.

    uv run --no-project python -I order.py --heavy "a b" --cpu 2 --claims 100k-write:8:p,... <library>...

A round of a test is every library once. Start the runs in this order, never more at a time than the cores of their kind divided by --cpu, and
only as many as memory allows: runs that share cores get slower searches. At 1m a round has two halves, with the libraries that need the most memory spread
over both. The order turns from round to round, and so does the half that starts first.
"""

import argparse

ROUNDS = 3


def turned(xs, r):
    k = r % len(xs) if xs else 0
    return xs[k:] + xs[:k]


def halves(libs, heavy):
    """Two halves of near equal size; the heavy libraries are dealt first, one to each in turn."""
    out = [[], []]
    for i, x in enumerate([x for x in libs if x in heavy]):
        out[i % 2].append(x)
    for x in (x for x in libs if x not in heavy):
        out[len(out[1]) < len(out[0])].append(x)
    return out


def rounds(libs, heavy, size):
    """For each round, its groups in the order to start them."""
    for r in range(ROUNDS):
        groups = [libs] if size == "100k" else halves(libs, heavy)
        groups = [turned(g, r) for g in groups]
        yield groups[::-1] if r % 2 else groups


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--heavy", default="")
    ap.add_argument("--cpu", type=int, default=2)
    ap.add_argument("--claims", required=True)
    ap.add_argument("libraries", nargs="+")
    a = ap.parse_args()
    for claim in a.claims.split(","):
        test, mem, core = claim.split(":")
        size, mix = test.split("-")
        print(
            f"\n{test}: each run {a.cpu} cpus, {mem} GiB, core kind {core or 'any'}. Start them in this order, at most (cores of that kind / {a.cpu}) at a time."
        )
        for r, groups in enumerate(rounds(a.libraries, a.heavy.split(), size), 1):
            for half, group in enumerate(groups, 1):
                part = "" if len(groups) == 1 else f", half {half} of 2"
                print(f"round {r}{part}: " + " ".join(f"{x}-{size}-{mix}-r{r}" for x in group))


if __name__ == "__main__":
    main()
