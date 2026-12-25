"""The labels of one test, its rounds (five at 100k, three at 1m) one after the other, each name with a similar mix of neighbours: uv run --no-project python -I order.py [--first a,b] [--use name=other,...] <lanes> <size-test> <p|e> <name>...

--first: names that run in round 1 only. --use: a name that stands for another from round 2 on (and, without --first, from round 1).

A group is the labels that the lanes run at the same time (a lane starts its next one when it is free, so the groups overlap a little; in 1m-aging no group reaches into the next round). The rounds
follow one another without a gap, so the lanes stay full; only with --first is round 1 finished before round 2, so that a name can be stopped
after round 1. The order is improved from a fixed seed by swapping two names
within a round, until pairs of names meet as evenly as this finds, every name has about as many neighbours, and no name runs beside itself.
"""

import random
import sys
from itertools import combinations

# 100k: five from the start, so that the lanes stay full to the end and every median is over the same number of runs
ROUNDS = {"100k-write": 5, "100k-aging": 5}


def groups(order, lanes):
    return [order[i : i + lanes] for i in range(0, len(order), lanes)]


def waves(rounds, lanes, apart):
    """The groups of all rounds as one queue; with apart, round 1 by itself and the others as one queue."""
    queues = rounds if apart == "each" else [rounds[0] if apart else [], [x for r in rounds[apart:] for x in r]]
    return [g for q in queues for g in groups(q, lanes)]


def meetings(rounds, lanes, names, apart):
    pairs = {frozenset(p): 0 for p in combinations(names, 2)}
    beside, itself = dict.fromkeys(names, 0), 0
    for group in waves(rounds, lanes, apart):
        for a, b in combinations([n for n, _ in group], 2):
            if a == b:
                itself += 1
                continue
            pairs[frozenset((a, b))] += 1
            beside[a] += 1
            beside[b] += 1
    return pairs, beside, itself


def cost(rounds, lanes, names, apart):
    pairs, beside, itself = meetings(rounds, lanes, names, apart)
    mean = sum(beside.values()) / len(beside)
    return 10000 * itself + sum(v * v for v in pairs.values()) + 10 * sum((v - mean) ** 2 for v in beside.values())


# hours of one run, from the paced stream (write about 470 s at 100k and 4,700 s at 1m, aging 2,700 s and 13,500 s) plus the build, the checkpoints, and the
# maintenance owed at the end (the driver waits at most 0.5 h for it). Estimates, not measured at these sizes
EST_HOURS = {"100k-write": 0.25, "100k-aging": 1.0, "1m-write": 1.8, "1m-aging": 4.75}


def main():
    args, opts = sys.argv[1:], {}
    while args and args[0].startswith("--"):
        opts[args[0]] = args[1]
        args = args[2:]
    lanes, test, core, names = int(args[0]), args[1], args[2], args[3:]
    first = [x for x in opts.get("--first", "").split(",") if x]
    use = dict(x.split("=") for x in opts.get("--use", "").split(",") if x)
    rnd, count = random.Random(752), ROUNDS.get(test, 3)
    sets = [[*names, *first] if r == 1 else [use.get(n, n) for n in names] for r in range(1, count + 1)]
    if not first:
        sets[0] = sets[1]
    apart = bool(first)
    if test == "1m-aging":  # the runs of one round side by side: no group reaches into the next round
        apart = "each"
    everyone = list(dict.fromkeys(n for s in sets for n in s))
    rounds = [[(n, r) for n in rnd.sample(s, len(s))] for r, s in enumerate(sets, 1)]
    best = cost(rounds, lanes, everyone, apart)
    for _ in range(40000):
        round_ = rounds[rnd.randrange(count)]
        if len(round_) < 2:
            continue
        i, j = rnd.sample(range(len(round_)), 2)
        round_[i], round_[j] = round_[j], round_[i]
        new = cost(rounds, lanes, everyone, apart)
        if new <= best:
            best = new
        else:
            round_[i], round_[j] = round_[j], round_[i]
    pairs, beside, _ = meetings(rounds, lanes, everyone, apart)
    every = waves(rounds, lanes, apart)
    hours = EST_HOURS.get(test)
    total = f", {len(every) * hours:.1f} h for the {sum(map(len, rounds))} runs" if hours else ""
    print(f"{test} on {core} cores, {lanes} lanes, in this order (est_hours {hours or 'unknown'} a run{total}):")
    if apart is True:
        print(" all of round 1 (labels -r1) before round 2")
    if apart == "each":
        print(f" a round at a time, {max(map(len, every))} side by side: each round finishes before the next starts")
    for number, group in enumerate(every, 1):
        print(f"  group {number}: " + " ".join(f"{n}-{test}-{core}-r{r}" for n, r in group))
    print(f"  a pair of names shares {min(pairs.values(), default=0)} to {max(pairs.values(), default=0)} groups; a name has {min(beside.values(), default=0)} to {max(beside.values(), default=0)} neighbours in all")


main()
