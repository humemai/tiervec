"""Ladder report (README, 2026-11-07 section): reads the result directory written by ladder.sh and prints the per-rung table, the fraction of the gap each rung
closes, the decomposition F + J + R = T and the pre-registered readings, as markdown. Standard library only.
Run: uv run --no-project python -I report.py --dir RESDIR [--reps 5] [--out FILE]
Every number printed is computed here from the jsonl rows; nothing is typed in.
"""
import argparse
import json
import os
import statistics
import sys
from collections import defaultdict

MAX_RECALL_DIFF = 0.002   # README: a rung whose median recall differs from L0 by more than this is NOT COMPARABLE
GAP_FLOOR = 0.10          # README: T below 10 percent of H means no gap to explain
J_NOT_JAVA = 0.15         # README: J / T below this: the gap is not Java
R_MOST = 0.5              # README: R / T above this: most of the gap is not Java even with a native traversal
USER_LOW, USER_HIGH = 1 / 3, 2 / 3   # README reading 1: below 1/3 inherent to the JVM, 2/3 or more: kernel should be native
L3_VS_L4_MOST, L3_VS_L4_MUCH = 2 / 3, 1 / 2   # README reading 3


def load(path):
    rows = []
    if not os.path.exists(path):
        return rows
    with open(path) as f:
        for line in f:
            line = line.strip()
            if not line.startswith("{"):
                continue
            try:
                rows.append(json.loads(line))
            except ValueError:
                pass
    return rows


def med(x):
    return statistics.median(x)


def rng(x):
    return "%.1f to %.1f" % (min(x), max(x))


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--dir", required=True)
    ap.add_argument("--reps", type=int, default=5)
    ap.add_argument("--out", default="")
    a = ap.parse_args()
    out = []
    p = out.append

    L = [r for r in load(os.path.join(a.dir, "ladder.jsonl")) if r.get("cmd") == "ladder"]
    Y = [r for r in load(os.path.join(a.dir, "yardstick.jsonl"))
         if r.get("index") in ("hnswlib", "faiss-hnsw") and r.get("ctor") == "M=16,efConstruction=200"]
    P = [r for r in load(os.path.join(a.dir, "pyoverhead.jsonl")) if r.get("cmd") == "pyoverhead"]
    F = [r for r in load(os.path.join(a.dir, "ffm.jsonl")) if r.get("cmd") == "ladder-ffm"]
    if not L:
        print("no ladder rows in", a.dir)
        sys.exit(1)

    ds = L[0]["dataset"]
    p("# Ladder report: %s (n=%s, dim=%s, %s)" % (ds, L[0]["n"], L[0]["dim"], L[0]["metric"]))
    p("")
    p("Result directory `%s`. CPU %s, ISA %s, JDK %s." % (a.dir, L[0].get("cpu"), L[0].get("isa"), L[0].get("jdk")))
    p("")

    fps = sorted(set(r["fp"] for r in L))
    if len(fps) != 1:
        p("**WARNING: the rows come from different graphs (fp %s). Rungs are NOT COMPARABLE across them.**" % ", ".join(fps))
    else:
        p("Graph fingerprint (all rows): `%s`." % fps[0])
    p("")

    cells = defaultdict(lambda: defaultdict(list))
    for r in L:
        k = (r["arm"], r["flavor"], int(r["ef"]))
        for f in ("p50_us", "p99_us", "recall10", "qps", "ffm_calls_per_query"):
            cells[k][f].append(r[f])
        cells[k]["label"] = r.get("label", "")
    efs = sorted(set(k[2] for k in cells))

    # hnswlib and FAISS references
    pyfloor = med([r["p50_us"] for r in P]) if P else 0.0
    ref = {}
    for lib in ("hnswlib", "faiss-hnsw"):
        for ef in efs:
            xs = [r for r in Y if r["index"] == lib and str(r.get("sweep_val")) == str(ef)]
            if xs:
                ref[(lib, ef)] = ([r["p50_us"] for r in xs], [r["recall10"] for r in xs])

    p("## Yardstick (C++ libraries via Python)")
    p("")
    p("| library | ef | reps | p50 us median (min to max) | recall@10 median | p50 minus Python floor |")
    p("|---|---|---|---|---|---|")
    for lib in ("hnswlib", "faiss-hnsw"):
        for ef in efs:
            if (lib, ef) in ref:
                x, rc = ref[(lib, ef)]
                p("| %s | %d | %d | %.1f (%s) | %.4f | %.1f |" % (lib, ef, len(x), med(x), rng(x), med(rc), med(x) - pyfloor))
    if P:
        p("")
        p("Python call floor (`pyoverhead.py`, %d runs): p50 %.2f us (%s), subtracted from the yardstick medians above." % (len(P), pyfloor, rng([r["p50_us"] for r in P])))
    else:
        p("")
        p("No `pyoverhead` rows: the hnswlib reference H is the RAW yardstick p50 (Python floor not removed).")
    p("")

    p("## Rungs")
    p("")
    for ef in efs:
        l0 = cells.get(("L0", "vec", ef))
        if not l0:
            p("### ef %d: no L0 rows, nothing to compare against" % ef)
            continue
        l0p, l0r = med(l0["p50_us"]), med(l0["recall10"])
        H = med(ref[("hnswlib", ef)][0]) - pyfloor if ("hnswlib", ef) in ref else None
        p("### ef %d" % ef)
        p("")
        if H is not None:
            T = l0p - H
            p("L0 p50 %.1f us; hnswlib reference H = %.1f us (floor removed); gap T = %.1f us (ratio %.2f)." % (l0p, H, T, l0p / H))
        else:
            T = None
            p("L0 p50 %.1f us; no hnswlib rows, fractions of the gap are not computed." % l0p)
        p("")
        p("| arm | label | reps | p50 us median (min to max) | p99 us median | recall@10 median | QPS median | downcalls/query | closes (fraction of T) | status |")
        p("|---|---|---|---|---|---|---|---|---|---|")
        order = ["L0", "L0b", "L1", "L2", "L2w", "L3p", "L3pn", "L3b", "L3bn", "L4"]
        comparable = {}
        for arm in order:
            for flavor in ("vec", "scalar"):
                c = cells.get((arm, flavor, ef))
                if not c:
                    continue
                m50, mrec = med(c["p50_us"]), med(c["recall10"])
                ok = abs(mrec - l0r) <= MAX_RECALL_DIFF
                reps = len(c["p50_us"])
                lo, hi = min(c["p50_us"]), max(c["p50_us"])
                overlap = not (hi < min(l0["p50_us"]) or lo > max(l0["p50_us"]))
                status = "reference" if arm == "L0" else ("NOT COMPARABLE (recall)" if not ok else ("inconclusive vs L0 (ranges overlap)" if overlap else "differs from L0"))
                if reps < a.reps:
                    status += "; only %d of %d reps" % (reps, a.reps)
                closes = ""
                if T is not None and T > 0 and ok and arm not in ("L0",) and flavor == "vec":   # the scalar twins are the native-image case, not a gap closer
                    closes = "%.2f" % ((l0p - m50) / T)
                name = arm if arm in ("L0", "L0b") else "%s/%s" % (arm, flavor)
                p("| %s | %s | %d | %.1f (%s) | %.1f | %.4f | %.0f | %.1f | %s | %s |" % (name, c["label"], reps, m50, rng(c["p50_us"]), med(c["p99_us"]), mrec,
                                                                                            med(c["qps"]), med(c["ffm_calls_per_query"]), closes, status))
                if ok:
                    comparable[(arm, flavor)] = m50
        p("")
        if T is None:
            continue
        if T < GAP_FLOOR * H:
            p("T is below %d percent of H: there is no gap to explain at this point." % int(GAP_FLOOR * 100))
            p("")
            continue
        # reading 1, the user's
        for arm in ("L3b", "L3p"):
            if (arm, "vec") in comparable:
                c3 = (l0p - comparable[(arm, "vec")]) / T
                v = ("below 1/3: the remaining gap is traversal and memory, i.e. inherent to the JVM" if c3 < USER_LOW
                     else "2/3 or more: the hot-path kernel should be native" if c3 >= USER_HIGH
                     else "between 1/3 and 2/3: mixed, the kernel is part of it")
                if c3 < 0:
                    v += " (c is negative: the downcall cost exceeds the kernel gain, see the FFM overhead table)"
                p("- Reading 1 on %s/vec: c = %.2f, %s." % (arm, c3, v))
        # reading 2, decomposition
        java = [(comparable[(a_, "vec")], a_) for a_ in ("L1", "L2", "L2w") if (a_, "vec") in comparable]
        if java and ("L4", "vec") in comparable:
            bj, bname = min(java)
            l4 = comparable[("L4", "vec")]
            Fv, Jv, Rv = l0p - bj, bj - l4, l4 - H
            p("- Reading 2 (decomposition, best Java rung %s at %.1f us, L4/vec at %.1f us): F = %.1f us (%.2f of T, fixable in Java), J = %.1f us (%.2f of T, the Java tax), "
              "R = %.1f us (%.2f of T, left against hnswlib even in C). F + J + R = %.1f us, T = %.1f us." % (bname, bj, l4, Fv, Fv / T, Jv, Jv / T, Rv, Rv / T, Fv + Jv + Rv, T))
            if Jv / T < J_NOT_JAVA:
                p("  J / T is below %.2f: the gap is not Java." % J_NOT_JAVA)
            if Rv / T > R_MOST:
                p("  R / T is above %.1f: most of the gap is not Java even with a native traversal." % R_MOST)
        else:
            p("- Reading 2: needs a comparable Java rung and L4/vec; not available at this point.")
        # reading 3
        if ("L3b", "vec") in comparable and ("L4", "vec") in comparable:
            g3, g4 = l0p - comparable[("L3b", "vec")], l0p - comparable[("L4", "vec")]
            if g4 <= 0:
                p("- Reading 3: L4 does not beat L0 here; no comparison.")
            else:
                share = g3 / g4
                v = ("a native kernel is the cheap way" if share >= L3_VS_L4_MOST
                     else "the traversal itself is where Java loses; only a native search path would help" if share < L3_VS_L4_MUCH
                     else "in between: kernel and traversal both matter")
                p("- Reading 3: L3b recovers %.2f of what L4 recovers, %s." % (share, v))
        p("")

    if F:
        p("## FFM call overhead (empty and real calls, ns per distance)")
        p("")
        p("| shape | library | critical | reps | ns median (min to max over reps of the block medians) |")
        p("|---|---|---|---|---|")
        g = defaultdict(list)
        for r in F:
            g[(r["shape"], r["native_flavor"], r["critical"])].append(r["ns_per_unit_median"])
        shapes = ["noop0", "empty_pair", "empty_batch16", "native_l2_pair", "native_l2_batch16", "java_l2_pair"]
        for s in shapes:
            for (shp, fl, cr), x in sorted(g.items(), key=lambda kv: str(kv[0])):
                if shp == s:
                    p("| %s | %s | %s | %d | %.2f (%.2f to %.2f) |" % (shp, fl, cr, len(x), med(x), min(x), max(x)))
        p("")
        p("`java_l2_pair` is the Vector API kernel on a Java array (it does not depend on the library or the call mode); the empty rows are the downcall cost alone, "
          "the real native rows are cost plus work.")
        p("")
    text = "\n".join(out) + "\n"
    print(text)
    if a.out:
        with open(a.out, "w") as f:
            f.write(text)


if __name__ == "__main__":
    main()
