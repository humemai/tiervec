"""Screen S25 (issue #161), research only: pick the trigger of the control graph-a10-eq from the calibration cells.

For each data set, the calibration cell (seed 4, 10,000 rows) ran graph-a10-ipd and graph-a10-eq at every trigger of the ladder. The
trigger picked is the one whose write distances are nearest to those of graph-a10-ipd by the absolute log ratio; a tie goes to the
larger trigger. Usage: s25_pick.py <dir with one folder per calibration job> <file for GITHUB_OUTPUT>
"""

import math
import pathlib
import re
import sys


def replay(path):
    head, rep = None, None
    for line in path.read_text().splitlines():
        if line.startswith("IN-PLACE "):
            head = line
        elif line.startswith("REPLAY "):
            rep = line
    if head is None or rep is None:
        raise SystemExit(f"{path}: no IN-PLACE or REPLAY line")
    arm = re.search(r" arm=(\S+)", head).group(1)
    at = float(re.search(r" consolidateAt=(\S+)", head).group(1))
    f = dict(re.findall(r" (\w+)=(\S+)", rep))
    if f["violations"] != "0":
        raise SystemExit(f"{path}: violations={f['violations']}")
    return arm, at, int(f["writeDistances"]), int(f["added"]) + int(f["deleted"])


def main():
    root, output = pathlib.Path(sys.argv[1]), sys.argv[2]
    picked = {}
    for data in ("gen", "pool"):
        ipd, ladder = None, {}
        for result in sorted(root.glob(f"in-place-calibrate-{data}-*/result.txt")):
            arm, at, dist, writes = replay(result)
            if arm == "graph-a10-ipd":
                ipd = (dist, writes)
            elif arm == "graph-a10-eq":
                ladder[at] = (dist, writes)
        if ipd is None or len(ladder) != 6:
            raise SystemExit(f"{data}: graph-a10-ipd {'found' if ipd else 'missing'}, {len(ladder)} of 6 triggers")
        print(f"{data}: graph-a10-ipd {ipd[0] / ipd[1]:.1f} distances per write")
        best = None
        for at in sorted(ladder, reverse=True):
            dist, writes = ladder[at]
            if writes != ipd[1]:
                raise SystemExit(f"{data}: {writes} writes at {at}, {ipd[1]} for graph-a10-ipd")
            gap = abs(math.log(dist / ipd[0]))
            print(f"{data}: graph-a10-eq at {at}: {dist / writes:.1f} distances per write, {dist / ipd[0]:.3f} times graph-a10-ipd")
            if best is None or gap < best[0]:
                best = (gap, at)
        picked[data] = best[1]
        print(f"{data}: picked {best[1]}")
    with open(output, "a", encoding="utf-8") as out:
        for data, at in picked.items():
            out.write(f"{data}={at}\n")


if __name__ == "__main__":
    main()
