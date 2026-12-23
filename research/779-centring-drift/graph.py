"""The same question on the graph, at fixed efforts. usage: graph.py BINARY WORKDIR OUT.tsv SCENARIO... (seeds 1,2,3)

20,000 rows: the first 1,000 of one distribution, then 19,000 of the other, 1,000 at a time. Arms are those of graph/src/main.rs, and two
"proxy" arms: a dot-product graph over rows that were coded and decoded here, which can express a rule that the public API cannot."""

import subprocess
import sys
from pathlib import Path

import numpy as np

from coding import decode, mean_of, scores, top
from data import scenario
from flat import double_point

ROWS, CHUNK, EFS = 20_000, 1000, "40,80,320"
ARMS = [  # arm name, codes, join
    ("fp32", "fp32", "insert"),
    ("off", "off", "insert"),
    ("never", "centred", "insert"),
    ("fresh", "centred", "once"),
    ("off-once", "off", "once"),
    ("seg5k", "centred", "segments"),
    ("off-seg5k", "off", "segments"),
    ("off-rescore", "off-rescore", "insert"),
    ("never-rescore", "centred-rescore", "insert"),
    ("proxy-fresh", "proxy", "once"),
    ("proxy-double", "proxy", "once"),
]
COLUMNS = "scenario seed rows arm ef segments recall_old recall_new".split()


def main():
    binary, work, out, names = sys.argv[1], Path(sys.argv[2]), sys.argv[3], sys.argv[4:]
    work.mkdir(parents=True, exist_ok=True)
    with open(out, "w") as f:
        f.write("\t".join(COLUMNS) + "\n")
        for name in names:
            for seed in (1, 2, 3):
                run(f, binary, work, name, seed)
                print(name, seed, flush=True)


def run(f, binary, work, name, seed):
    d = scenario(name, seed, ROWS)
    x, metric = d["rows"], d["metric"]
    q = np.concatenate([d["q_old"], d["q_new"]])
    x.tofile(work / "rows.f32")
    q.tofile(work / "queries.f32")
    truth = top(scores(q, x, metric), 10).astype("<i4")
    truth.tofile(work / "truth.i32")
    half = x.astype("f2").astype("f4")
    for arm, codes, join in ARMS:
        rows, m = "rows.f32", metric
        if codes == "proxy":
            if metric != "cos":
                continue
            src, p = (x, len(x)) if arm == "proxy-fresh" else (half, double_point(len(x)))
            decode(src, mean_of(x[:p])).tofile(work / "decoded.f32")
            rows, m, codes = "decoded.f32", "dot", "fp32"
        chunk = 5000 if join == "segments" else CHUNK
        first = 5000 if join == "segments" else d["first"]
        argv = [
            binary,
            str(work / rows),
            str(work / "queries.f32"),
            str(work / "truth.i32"),
            str(x.shape[1]),
            m,
            codes,
            join,
        ]
        argv += [str(first), str(chunk), str(seed), EFS, str(len(d["q_old"]))]
        res = subprocess.run(argv, capture_output=True, text=True, check=True)
        for line in res.stdout.splitlines():
            ef, segments, old, new = line.split("\t")
            f.write("\t".join([name, str(seed), str(len(x)), arm, ef, segments, old, new]) + "\n")
        f.flush()


if __name__ == "__main__":
    main()
