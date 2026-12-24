"""The labels of one test, three rounds one after the other, each name with a similar mix of neighbours: uv run --no-project python -I order.py [--first a,b] [--use name=other,...] <lanes> <size-test> <p|e> <name>...

--first: names that run in round 1 only. --use: a name that stands for another from round 2 on (and, without --first, from round 1).

A group is the labels that the lanes run at the same time (a lane starts its next one when it is free, so the groups overlap a little). A round
is finished before the next one, so that a name can be stopped after round 1. The order is improved from a fixed seed by swapping two names
within a round, until pairs of names meet as evenly as this finds, every name has about as many neighbours, and no name runs beside itself.
"""

import random
import sys
from itertools import combinations

ROUNDS = 3


def groups(order, lanes):
    return [order[i : i + lanes] for i in range(0, len(order), lanes)]


def meetings(rounds, lanes, names):
    pairs = {frozenset(p): 0 for p in combinations(names, 2)}
    beside, itself = dict.fromkeys(names, 0), 0
    for group in (g for r in rounds for g in groups(r, lanes)):
        for a, b in combinations([n for n, _ in group], 2):
            if a == b:
                itself += 1
                continue
            pairs[frozenset((a, b))] += 1
            beside[a] += 1
            beside[b] += 1
    return pairs, beside, itself


def cost(rounds, lanes, names):
    pairs, beside, itself = meetings(rounds, lanes, names)
    mean = sum(beside.values()) / len(beside)
    return 10000 * itself + sum(v * v for v in pairs.values()) + 10 * sum((v - mean) ** 2 for v in beside.values())


# hours of one run, from the paced stream (write about 470 s at 100k and 4,700 s at 1m, aging 2,700 s and 27,000 s) plus the build, the checkpoints, and the
# maintenance owed at the end (the driver waits at most 0.5 h for it)
EST_HOURS = {"100k-write": 0.25, "100k-aging": 1.0, "1m-write": 1.8, "1m-aging": 8.5}


def main():
    args, opts = sys.argv[1:], {}
    while args and args[0].startswith("--"):
        opts[args[0]] = args[1]
        args = args[2:]
    lanes, test, core, names = int(args[0]), args[1], args[2], args[3:]
    first = [x for x in opts.get("--first", "").split(",") if x]
    use = dict(x.split("=") for x in opts.get("--use", "").split(",") if x)
    rnd = random.Random(752)
    sets = [[*names, *first] if r == 1 else [use.get(n, n) for n in names] for r in range(1, ROUNDS + 1)]
    if not first:
        sets[0] = sets[1]
    everyone = list(dict.fromkeys(n for s in sets for n in s))
    rounds = [[(n, r) for n in rnd.sample(s, len(s))] for r, s in enumerate(sets, 1)]
    best = cost(rounds, lanes, everyone)
    for _ in range(40000):
        r = rounds[rnd.randrange(ROUNDS)]
        i, j = rnd.sample(range(len(r)), 2)
        r[i], r[j] = r[j], r[i]
        new = cost(rounds, lanes, everyone)
        if new <= best:
            best = new
        else:
            r[i], r[j] = r[j], r[i]
    pairs, beside, _ = meetings(rounds, lanes, everyone)
    print(f"{test} on {core} cores, {lanes} lanes, in this order (est_hours {EST_HOURS.get(test, 'unknown')} a run):")
    number = 0
    for r, round_ in enumerate(rounds, 1):
        print(f" round {r} (all of it before the next round):")
        for group in groups(round_, lanes):
            number += 1
            print(f"  group {number}: " + " ".join(f"{n}-{test}-{core}-r{r}" for n, r in group))
    print(f"  a pair of names shares {min(pairs.values())} to {max(pairs.values())} groups; a name has {min(beside.values())} to {max(beside.values())} neighbours in all")


main()
