"""heap_formula.py: the JVM heap and job-memory sizing of the fix2 groups, from the measured 100k rows (README, "Scale and resource rules" and its amendment).

    live = B + I
    B = n * (4 * dim + 16) + 4 * n     the dataset as float[][] in the heap; 0 with --mmap 1 (the base is read through memory-mapped segments, one sequential pass at the build)
    I = (n / 100000) * max heap_delta_mb of the 100k rows of the same index, ctor family and dataset family   (linear in n)
    Xmx = max(4, ceil(1.5 * live_GiB + 1)) GiB;  MEMMAX = Xmx + 2 GiB;  JOB_MEM_GB = MEMMAX;  NEED_GB = JOB_MEM_GB + 1
    ground truth with a mapped base (kind gt): the 1000 query scans re-read the whole base, so the mapped file must stay in the page cache of the cgroup:
    Xmx 4, MEMMAX = Xmx + 2 + ceil(mapped GiB)
    lane: heavy when JOB_MEM_GB >= 8; limit for the laptop: 16 GB (coordinator, 2026-11-07 21:0x KST: free memory, heavy lane opened by hand).

The reopen block releases the original index before it loads the file, so one index copy is live (see Resource.reopenBlock).
Usage: uv run --no-project python -I heap_formula.py [--results recall.jsonl] [--check suite.sh]
--check asserts that suite.sh carries the DEFX and DEFM this script computes for every group that needs an override (the 1M groups and the mapped ground truth), and none for the rest.
Nothing is typed: the README table is this script's output.
"""
import json
import math
import re
import sys
from pathlib import Path

RESULTS = Path("~/build-scratch/own-vector-20261107/results/recall.jsonl")
GIB = 1024 ** 3
MIB = 1024 ** 2
HEAVY_GB = 8
LAPTOP_LIMIT_GB = 16
ONE_M = ("flat-1m", "graph-1m", "graph-sq8-1m")

# ctor families of the 100k rows: flat = any quant, fp32 = the default graph, sq8 = sq8=true, both = the group runs both
FAMILY = {"flat": lambda c: c.startswith("quant="), "fp32": lambda c: c == "", "sq8": lambda c: c == "sq8=true", "both": lambda c: c in ("", "sq8=true")}

# (group, dataset in suite.sh, dataset of the 100k rows, n, dim, index, ctor family, mmap)
# dbpedia1536m: n = 999000, all rows of dbpedia-openai3-1536-1000000 (the 1M source minus its 1000 held-out queries; amendment 2, 2026-11-09)
CASES = [
    ("flat-res", "sift128", "sift128", 100_000, 128, "flat", "flat", False),
    ("flat-res", "dbpedia768", "dbpedia768", 100_000, 768, "flat", "flat", False),
    ("flat-res", "dbpedia1536", "dbpedia1536", 100_000, 1536, "flat", "flat", False),
    ("graph-res", "sift128", "sift128", 100_000, 128, "graph", "both", False),
    ("graph-res", "dbpedia768", "dbpedia768", 100_000, 768, "graph", "both", False),
    ("graph-res", "dbpedia1536", "dbpedia1536", 100_000, 1536, "graph", "both", False),
    ("flat-1m", "sift128m", "sift128", 1_000_000, 128, "flat", "flat", False),
    ("graph-1m", "sift128m", "sift128", 1_000_000, 128, "graph", "fp32", False),
    ("graph-sq8-1m", "sift128m", "sift128", 1_000_000, 128, "graph", "sq8", False),
    ("flat-1m", "dbpedia1536m", "dbpedia1536", 999_000, 1536, "flat", "flat", True),
    ("graph-1m", "dbpedia1536m", "dbpedia1536", 999_000, 1536, "graph", "fp32", True),
    ("graph-sq8-1m", "dbpedia1536m", "dbpedia1536", 999_000, 1536, "graph", "sq8", True),
    ("gt", "sift128m", "sift128", 1_000_000, 128, None, None, False),
    ("gt", "dbpedia1536m", "dbpedia1536", 999_000, 1536, None, None, True),
]


def load_rows(path):
    rows = []
    for line in path.read_text().splitlines():
        if not line.strip():
            continue
        r = json.loads(line)
        if r.get("cmd") == "recall" and r.get("n") == 100000 and r.get("heap_delta_mb") is not None:
            rows.append(r)
    return rows


def index_mib_100k(rows, index, family, dataset):
    vals = [r["heap_delta_mb"] for r in rows if r["index"] == index and r["dataset"] == dataset and FAMILY[family](r.get("ctor", ""))]
    if not vals:
        raise SystemExit("no 100k %s rows (%s) for %s in the results: run the 100k groups first" % (index, family, dataset))
    return max(vals)


def size(n, dim, i100k_mib, mmap=False, gt=False):
    b = 0 if mmap else n * (4 * dim + 16) + 4 * n
    i = i100k_mib * MIB * (n / 100000.0)
    live = b + i
    if gt:
        xmx = 4
        memmax = xmx + 2 + (math.ceil(n * dim * 4 / GIB) if mmap else 0)
    else:
        xmx = max(4, math.ceil(1.5 * live / GIB + 1))
        memmax = xmx + 2
    return {"B": b, "I": i, "live": live, "xmx": xmx, "memmax": memmax, "job": memmax, "need": memmax + 1,
            "lane": "heavy" if memmax >= HEAVY_GB else "normal", "laptop": memmax <= LAPTOP_LIMIT_GB}


def table(rows):
    out = ["| group | dataset | n | mmap | B GiB (heap) | I GiB | live GiB | Xmx | MEMMAX | JOB_MEM_GB | NEED_GB | lane | fits the laptop (<= %d GB) |" % LAPTOP_LIMIT_GB,
           "|---|---|---|---|---|---|---|---|---|---|---|---|---|"]
    res = {}
    for grp, ds, src, n, dim, index, family, mmap in CASES:
        if grp == "gt":
            s = size(n, dim, 0.0, mmap, gt=True)
        else:
            s = size(n, dim, index_mib_100k(rows, index, family, src), mmap)
        res[(grp, ds)] = s
        out.append("| %s | %s | %d | %s | %.2f | %.2f | %.2f | %dg | %dG | %d | %d | %s | %s |" % (
            grp, ds, n, "yes" if mmap else "no", s["B"] / GIB, s["I"] / GIB, s["live"] / GIB, s["xmx"], s["memmax"], s["job"], s["need"], s["lane"], "yes" if s["laptop"] else "NO"))
    return out, res


def check_suite(text, res):
    bad = 0
    for (grp, ds), s in res.items():
        key_ds, key_grp = ("gt", ds) if grp == "gt" else (ds, grp)
        m = re.search(r"^\s*%s:%s\) DEFX=(\w+); DEFM=(\w+);;" % (re.escape(key_ds), re.escape(key_grp)), text, re.M)
        want = ("%dg" % s["xmx"], "%dG" % s["memmax"])
        needs_line = grp in ONE_M or want != ("4g", "6G")
        if not needs_line:
            if m is not None:
                print("CHECK FAIL %s:%s: suite.sh has an override line but the default 4g and 6G is what the formula says" % (key_ds, key_grp))
                bad += 1
            continue
        if m is None or (m.group(1), m.group(2)) != want:
            print("CHECK FAIL %s:%s: suite.sh has %s, formula says DEFX=%s; DEFM=%s;;" % (key_ds, key_grp, m.groups() if m else "no line", want[0], want[1]))
            bad += 1
    print("CHECK %s" % ("FAIL, %d mismatches" % bad if bad else "ok: suite.sh defaults equal the formula"))
    return bad


def main(argv):
    path, suite = RESULTS, None
    i = 0
    while i < len(argv):
        if argv[i] == "--results":
            path = Path(argv[i + 1]); i += 2
        elif argv[i] == "--check":
            suite = Path(argv[i + 1]); i += 2
        else:
            raise SystemExit("usage: heap_formula.py [--results recall.jsonl] [--check suite.sh]")
    lines, res = table(load_rows(path))
    print("\n".join(lines))
    if suite is not None:
        return 1 if check_suite(suite.read_text(), res) else 0
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
