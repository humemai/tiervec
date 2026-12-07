"""pinned_check.py: the reading side of test-pinned.sh (the checks of a pinned build, nothing typed by hand).

  pinned_check.py smoke RESULTS_DIR SOURCES
      RESULTS_DIR/recall.jsonl and mixed.jsonl of the tiny smoke (sift128 n=3000): the header row and every row carry the column "sources" equal to SOURCES; prints the recall and
      latency columns of every row; asserts the expected rows exist (flat exact, graph, tier with a merge, tier mixed) and the exact flat scan has recall10 >= 0.99, graph >= 0.9, tier merged to 1 segment.
  pinned_check.py regress RESULTS_DIR SOURCES OLD_RECALL_JSONL OLD_TAG NOTE_MD
      the smallest scored T17 cell, sift128 n=100000, tier layout (99750, 250) with the split beam (suite.sh group tier-layout, research/own-vector-t17-t20-layout-20261108.md): prints the scored row
      of the note, the old rows (tag OLD_TAG) and the pinned rows side by side per efSearch, the column sets, and asserts only that the cell ran with the intended layout and that every
      column of the old row exists in the pinned row (the real comparison is a later job; the harness copy and the repo differ in the sources, so the values may differ).
"""
import json
import os
import sys

CELL_CTOR = "tailLimit=1000000000,tailAgeMs=0,maxSegments=1000000,mergeRatePerSec=0,sealEvery=99750,splitBeam=true"


def rows(path):
    out = []
    if not os.path.exists(path):
        return out
    with open(path, encoding="utf-8") as fh:
        for line in fh:
            if line.strip():
                out.append(json.loads(line))
    return out


def fmt(v):
    if v is None:
        return "-"
    if isinstance(v, float):
        return "%.4g" % v
    return str(v)


def table(rs, cols):
    print("| " + " | ".join(cols) + " |")
    print("|" + "---|" * len(cols))
    for r in rs:
        print("| " + " | ".join(fmt(r.get(c)) for c in cols) + " |")


def smoke(rd, sources):
    rec = rows(os.path.join(rd, "recall.jsonl"))
    mix = rows(os.path.join(rd, "mixed.jsonl"))
    problems = []
    for name, rs in (("recall.jsonl", rec), ("mixed.jsonl", mix)):
        if not rs:
            problems.append("%s has no rows" % name)
            continue
        if rs[0].get("cmd") != "header" or rs[0].get("sources") != sources:
            problems.append("%s: first row is not a header with sources=%s (got %r)" % (name, sources, rs[0].get("sources")))
        for r in rs[1:]:
            if r.get("cmd") == "header":
                continue
            if r.get("sources") != sources:
                problems.append("%s: a %s row of %s has sources=%r" % (name, r.get("cmd"), r.get("index"), r.get("sources")))
    data = [r for r in rec if r.get("cmd") == "recall"]
    cols = ["index", "sweep_key", "sweep_val", "recall10", "p50_us", "p99_us", "tier_segments", "tier_merges", "tier_failures", "sources"]
    print("recall rows (n=3000, nq=50):")
    table(data, cols)
    flat = [r for r in data if r.get("index") == "flat"]
    graph = [r for r in data if r.get("index") == "graph"]
    tier = [r for r in data if r.get("index") == "tier"]
    if not flat or min(r["recall10"] for r in flat) < 0.99:
        problems.append("flat exact recall10 missing or below 0.99")
    if len(graph) < 2 or min(r["recall10"] for r in graph) < 0.9:
        problems.append("graph rows missing or recall10 below 0.9")
    merged = [r for r in tier if r.get("tier_merges", 0) >= 1 and r.get("tier_segments") == 1 and r.get("tier_failures") == 0]
    if len(merged) < 2:
        problems.append("tier rows with a merge (tier_merges >= 1, tier_segments 1, tier_failures 0): %d, expected 2" % len(merged))
    for r in tier:
        if r.get("recall10") is None or r.get("p50_us") is None or r.get("p99_us") is None:
            problems.append("a tier recall row lacks recall10, p50_us or p99_us")
    mrows = [r for r in mix if r.get("cmd") == "mixed"]
    print("mixed rows:")
    table(mrows, ["index", "turns", "q_p50_us", "q_p99_us", "tier_segments", "tier_seals", "tier_merges", "loop_seals", "loop_merges", "sources"])
    if not any(r.get("index") == "tier" for r in mrows):
        problems.append("no tier mixed row")
    for r in mrows:
        if r.get("q_p50_us") is None or r.get("q_p99_us") is None:
            problems.append("a mixed row lacks q_p50_us or q_p99_us")
    return problems


def regress(rd, sources, old_path, old_tag, note):
    problems = []
    new = [r for r in rows(os.path.join(rd, "recall.jsonl")) if r.get("cmd") == "recall" and r.get("ctor") == CELL_CTOR and r.get("dataset") == "sift128" and r.get("n") == 100000]
    old = [r for r in rows(old_path) if r.get("cmd") == "recall" and r.get("harness") == old_tag and r.get("ctor") == CELL_CTOR and r.get("dataset") == "sift128" and r.get("n") == 100000]
    print("cell: sift128 n=100000, tier (99750, 250) split beam, ctor %s" % CELL_CTOR)
    if os.path.exists(note):
        with open(note, encoding="utf-8") as fh:
            for line in fh:
                if line.startswith("| (99750,250) split |"):
                    print("scored row of the note (rec50 d50 p50 us p99 us ratio50 rec100 d100 p50 us p99 us ratio100 ...):")
                    print(line.rstrip())
                    break
            else:
                print("(no '(99750,250) split' row in %s)" % note)
    else:
        print("(note %s not found)" % note)
    by_old = {}
    for r in old:
        by_old[str(r.get("sweep_val"))] = r  # the later row of a sweep value
    by_new = {}
    for r in new:
        by_new[str(r.get("sweep_val"))] = r
    print("old = harness copy rows (tag %s, %d rows), new = pinned build (sources %s, %d rows)" % (old_tag, len(old), sources, len(new)))
    print("| efSearch | old recall10 | new recall10 | old p50 us | new p50 us | p50 new/old | old p99 us | new p99 us | old build s | new build s | new tier_segmentSizes |")
    print("|---|---|---|---|---|---|---|---|---|---|---|")
    for ef in ("20", "50", "100", "200"):
        o, n = by_old.get(ef), by_new.get(ef)
        if n is None:
            problems.append("no pinned row for efSearch %s" % ef)
            continue
        ratio = (n["p50_us"] / o["p50_us"]) if o and o.get("p50_us") else None
        print("| %s | %s | %s | %s | %s | %s | %s | %s | %s | %s | %s |" % (ef, fmt(o and o.get("recall10")), fmt(n.get("recall10")), fmt(o and o.get("p50_us")), fmt(n.get("p50_us")),
              fmt(ratio), fmt(o and o.get("p99_us")), fmt(n.get("p99_us")), fmt(o and o.get("build_s")), fmt(n.get("build_s")), n.get("tier_segmentSizes")))
        if n.get("tier_segmentSizes") != "99750;250" or n.get("tier_failures") != 0:
            problems.append("efSearch %s: tier_segmentSizes %r (want 99750;250), tier_failures %r (want 0)" % (ef, n.get("tier_segmentSizes"), n.get("tier_failures")))
        if n.get("sources") != sources:
            problems.append("efSearch %s: sources %r != %r" % (ef, n.get("sources"), sources))
    if not old:
        problems.append("no old rows with tag %s for this cell in %s" % (old_tag, old_path))
    if old and new:
        oc, nc = set(old[-1]), set(new[-1])
        print("columns only in the old row:", sorted(oc - nc) or "none")
        print("columns only in the pinned row:", sorted(nc - oc) or "none")
        if oc - nc:
            problems.append("columns of the old row missing in the pinned row: %s" % sorted(oc - nc))
    return problems


def main(argv):
    if len(argv) >= 4 and argv[1] == "smoke":
        problems = smoke(argv[2], argv[3])
    elif len(argv) == 7 and argv[1] == "regress":
        problems = regress(argv[2], argv[3], argv[4], argv[5], argv[6])
    else:
        print(__doc__, file=sys.stderr)
        return 2
    if problems:
        for p in problems:
            print("PROBLEM:", p)
        return 1
    print("pinned_check.py %s: ok" % argv[1])
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
