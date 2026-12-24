"""The labels of one test, three rounds, each name with a similar mix of neighbours: uv run --no-project python -I order.py <lanes> <write|aging> <p|e> <name>...

A group is the labels that the lanes run at the same time (a lane starts its next one when it is free, so the groups overlap a little). The three
rounds are filled into groups as one list, so only the last group can be short. The order is improved from a fixed seed by swapping two names
within a round, until pairs of names meet as evenly as this finds, every name has about as many neighbours, and no name runs beside itself.
"""

import random
import sys
from itertools import combinations

ROUNDS = 3


def groups(order, lanes):
    return [order[i : i + lanes] for i in range(0, len(order), lanes)]


def meetings(order, lanes, names):
    pairs = {frozenset(p): 0 for p in combinations(names, 2)}
    beside, itself = dict.fromkeys(names, 0), 0
    for group in groups(order, lanes):
        for a, b in combinations([n for n, _ in group], 2):
            if a == b:
                itself += 1
                continue
            pairs[frozenset((a, b))] += 1
            beside[a] += 1
            beside[b] += 1
    return pairs, beside, itself


def cost(rounds, lanes, names):
    pairs, beside, itself = meetings([x for r in rounds for x in r], lanes, names)
    mean = sum(beside.values()) / len(beside)
    return 10000 * itself + sum(v * v for v in pairs.values()) + 10 * sum((v - mean) ** 2 for v in beside.values())


def main():
    lanes, test, core, names = int(sys.argv[1]), sys.argv[2], sys.argv[3], sys.argv[4:]
    rnd = random.Random(752)
    rounds = [[(n, r) for n in rnd.sample(names, len(names))] for r in range(1, ROUNDS + 1)]
    best = cost(rounds, lanes, names)
    for _ in range(40000):
        r = rounds[rnd.randrange(ROUNDS)]
        i, j = rnd.sample(range(len(names)), 2)
        r[i], r[j] = r[j], r[i]
        new = cost(rounds, lanes, names)
        if new <= best:
            best = new
        else:
            r[i], r[j] = r[j], r[i]
    order = [x for r in rounds for x in r]
    pairs, beside, _ = meetings(order, lanes, names)
    print(f"{test} on {core} cores, {lanes} lanes, in this order:")
    for number, group in enumerate(groups(order, lanes), 1):
        print(f"  group {number}: " + " ".join(f"{n}-{test}-{core}-r{r}" for n, r in group))
    print(f"  a pair of names shares {min(pairs.values())} to {max(pairs.values())} groups; a name has {min(beside.values())} to {max(beside.values())} neighbours in all")


main()
