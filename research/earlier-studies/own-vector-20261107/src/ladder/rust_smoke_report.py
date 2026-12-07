"""Rust smoke report (README, "Rust smoke: rule T22"): reads the result directory written by rust-smoke.sh and prints, as markdown, the equal-ef p50 and p99
per arm, the ratios Rust/C and Java/Rust, and the verdicts T22a, T22b, T22c. Standard library plus the ladder report (report.py, imported unchanged for its
loader, its median and range helpers and its pre-registered thresholds). Every number printed is computed here from the jsonl rows and the ids files;
nothing is typed in.
Run: uv run --no-project python -I rust_smoke_report.py --dir RESDIR [--reps 5] [--ladder-root DIR] [--out FILE]
-I does not put this directory on sys.path, so it is added below (trusted code of this repo).
"""
import argparse
import glob
import os
import struct
import sys
from collections import defaultdict

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import report as lr  # noqa: E402  the ladder report, unchanged

PARITY = 1.10            # T22b: Rust vec p50 within this factor of the C vec p50
PARITY_CELLS = 3         # T22b: in at least this many of the 4 cells
SAME_SET = 0.98          # T22a: same top-10 id set for at least this fraction of the queries
LADDER_ROOT = "~/build-scratch/own-vector-20261107/results"
PAIRS = [("L4r", "L4"), ("L3br", "L3b"), ("L3pr", "L3p")]          # (Rust arm, C counterpart); L4r against L4 is the T22b claim
ORDER = [("L0", "vec"), ("L1", "vec"), ("L3p", "vec"), ("L3pr", "vec"), ("L3b", "vec"), ("L3br", "vec"), ("L4", "vec"), ("L4r", "vec"),
         ("L4", "scalar"), ("L4r", "scalar")]


def collect(rows):
    cells = defaultdict(lambda: {"p50": [], "p99": [], "rec": [], "calls": [], "ids": {}, "label": "", "impl": "", "lib": ""})
    for r in rows:
        c = cells[(r["dataset"], r["arm"], r["flavor"], int(r["ef"]))]
        c["p50"].append(r["p50_us"])
        c["p99"].append(r["p99_us"])
        c["rec"].append(r["recall10"])
        c["calls"].append(r["ffm_calls_per_query"])
        if r.get("ids_file"):
            c["ids"][int(r["rep"])] = r["ids_file"]
        c["label"] = r.get("label", "")
        c["impl"] = r.get("impl", "java")
        c["lib"] = r.get("lib", "")
    return cells


def read_ids(path):
    with open(path, "rb") as f:
        data = f.read()
    vals = struct.unpack("<%di" % (len(data) // 4), data)
    return [set(vals[i:i + 10]) - {-1} for i in range(0, len(vals), 10)]


def same_frac(pa, pb):
    a, b = read_ids(pa), read_ids(pb)
    if not a or len(a) != len(b):
        return 0.0
    return sum(1 for x, y in zip(a, b) if x == y) / len(a)


def identical(pa, pb):
    with open(pa, "rb") as f, open(pb, "rb") as g:
        return f.read() == g.read()


def ladder_context(ds, fp, root):
    """Rows of the newest ladder result directory of this dataset whose graph fingerprint equals fp: L0, L2, L2w and the hnswlib reference."""
    for d in sorted(glob.glob(os.path.join(root, "ladder-%s-*" % ds)), reverse=True):
        rows = [r for r in lr.load(os.path.join(d, "ladder.jsonl")) if r.get("cmd") == "ladder" and r.get("dataset") == ds and r.get("fp") == fp]
        if not rows:
            continue
        y = [r for r in lr.load(os.path.join(d, "yardstick.jsonl"))
             if r.get("index") in ("hnswlib", "faiss-hnsw") and r.get("ctor") == "M=16,efConstruction=200"]
        p = [r for r in lr.load(os.path.join(d, "pyoverhead.jsonl")) if r.get("cmd") == "pyoverhead"]
        return d, rows, y, p
    return None


def hnswlib_ref(y, p, ef):
    xs = [r["p50_us"] for r in y if r["index"] == "hnswlib" and str(r.get("sweep_val")) == str(ef)]
    if not xs:
        return None
    return lr.med(xs) - (lr.med([r["p50_us"] for r in p]) if p else 0.0)


def t22a(cells, ds, ra, ca, ef, flavor, l0rec):
    """(ok or None, text): same top-10 sets as the C counterpart (the C rungs equal L0, ladder test) and recall within 0.002 of it and of L0 when known."""
    r, c = cells.get((ds, ra, flavor, ef)), cells.get((ds, ca, flavor, ef))
    if not r or not c:
        return None, "missing rows"
    fr = [(rep, f, c["ids"][rep]) for rep, f in sorted(r["ids"].items()) if rep in c["ids"] and os.path.exists(f) and os.path.exists(c["ids"][rep])]
    if not fr:
        return None, "no ids files"
    same = [same_frac(f, g) for _, f, g in fr]
    ident = sum(1 for _, f, g in fr if identical(f, g))
    drec = abs(lr.med(r["rec"]) - lr.med(c["rec"]))
    ok = min(same) >= SAME_SET and drec <= lr.MAX_RECALL_DIFF
    txt = "same-set fraction vs %s min %.4f over %d reps (%d of %d id files byte-identical), recall difference %.4f" % (ca, min(same), len(fr), ident, len(fr), drec)
    if l0rec is not None:
        d0 = abs(lr.med(r["rec"]) - l0rec)
        ok = ok and d0 <= lr.MAX_RECALL_DIFF
        txt += ", recall difference to L0 %.4f" % d0
    return ok, txt


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--dir", required=True)
    ap.add_argument("--reps", type=int, default=5)
    ap.add_argument("--ladder-root", default=LADDER_ROOT)
    ap.add_argument("--out", default="")
    a = ap.parse_args()
    out = []
    p = out.append
    rows = [r for r in lr.load(os.path.join(a.dir, "ladder.jsonl")) if r.get("cmd") == "ladder"]
    if not rows:
        print("no ladder rows in", a.dir)
        sys.exit(1)
    cells = collect(rows)
    datasets = sorted(set(k[0] for k in cells))
    efs = sorted(set(k[3] for k in cells))
    p("# Rust smoke report (rule T22)")
    p("")
    p("Result directory `%s`. CPU %s, ISA %s, JDK %s." % (a.dir, rows[0].get("cpu"), rows[0].get("isa"), rows[0].get("jdk")))
    p("")
    libs = sorted(set((r.get("impl", "java"), r.get("flavor"), r.get("lib", "")) for r in rows if r.get("impl") in ("c", "rust")))
    for impl, fl, lib in libs:
        p("- %s %s library: `%s`" % (impl, fl, lib))
    p("")

    ctx, fps = {}, {}
    for ds in datasets:
        fps[ds] = sorted(set(r["fp"] for r in rows if r["dataset"] == ds))
        if len(fps[ds]) != 1:
            p("**WARNING: %s rows come from different graphs (fp %s). Arms are NOT COMPARABLE across them.**" % (ds, ", ".join(fps[ds])))
        else:
            p("%s graph fingerprint (all smoke rows): `%s`." % (ds, fps[ds][0]))
            ctx[ds] = ladder_context(ds, fps[ds][0], a.ladder_root)
            p("  Ladder rows of the same graph (L0, L2, L2w, hnswlib): %s." % (("`%s`" % ctx[ds][0]) if ctx[ds] else "none found, so T22c is not computed for it"))
    p("")

    # ---------------------------------------------------------------- tables
    verdict22a = {}
    for ds in datasets:
        lad_cells = collect(ctx[ds][1]) if ctx.get(ds) else {}
        for ef in efs:
            if not any(k[0] == ds and k[3] == ef for k in cells):
                continue
            l0 = cells.get((ds, "L0", "vec", ef)) or lad_cells.get((ds, "L0", "vec", ef))
            l0rec = lr.med(l0["rec"]) if l0 else None
            p("## %s, ef %d" % (ds, ef))
            p("")
            p("| arm | impl | label | reps | p50 us median (min to max) | p99 us median (min to max) | recall@10 median | downcalls/query | T22a (same top-10 sets as C) |")
            p("|---|---|---|---|---|---|---|---|---|")
            for arm, fl in ORDER:
                c = cells.get((ds, arm, fl, ef))
                src = ""
                if c is None and arm == "L0" and l0 is not None:
                    c, src = l0, " (ladder rows)"
                if c is None:
                    continue
                note = ""
                if arm.endswith("r") and arm != "L1":
                    ca = dict(PAIRS).get(arm)
                    ok, txt = t22a(cells, ds, arm, ca, ef, fl, l0rec)
                    verdict22a[(ds, ef, arm, fl)] = ok
                    note = ("holds: " if ok else "NOT COMPARABLE: " if ok is False else "unknown: ") + txt
                elif c["impl"] == "c":
                    note = "C reference"
                msg = "| %s/%s | %s | %s | %d | %.1f (%s) | %.1f (%s) | %.4f | %.1f | %s |" % (
                    arm, fl, c["impl"] or "java", c["label"] + src, len(c["p50"]), lr.med(c["p50"]), lr.rng(c["p50"]), lr.med(c["p99"]), lr.rng(c["p99"]),
                    lr.med(c["rec"]), lr.med(c["calls"]), note)
                if len(c["p50"]) < a.reps:
                    msg = msg[:-2] + "; only %d of %d reps |" % (len(c["p50"]), a.reps)
                p(msg)
            p("")

    # ---------------------------------------------------------------- ratios
    p("## Ratios (medians of the per-JVM values over repetitions)")
    p("")
    p("| dataset | ef | pair | p50 ratio | p50 ranges overlap | p99 ratio |")
    p("|---|---|---|---|---|---|")
    stat = {}
    for ds in datasets:
        lad_cells = collect(ctx[ds][1]) if ctx.get(ds) else {}
        for ef in efs:
            def get(arm, fl="vec", ds=ds, ef=ef, lad_cells=lad_cells):
                return cells.get((ds, arm, fl, ef)) or lad_cells.get((ds, arm, fl, ef))
            for num, den, kind in [("L4r", "L4", "Rust / C"), ("L3br", "L3b", "Rust / C"), ("L3pr", "L3p", "Rust / C"),
                                   ("L1", "L4r", "Java / Rust"), ("L1", "L3br", "Java / Rust"), ("L1", "L3pr", "Java / Rust"),
                                   ("L0", "L4r", "Java / Rust"), ("L0", "L3br", "Java / Rust"), ("L0", "L3pr", "Java / Rust")]:
                x, y = get(num), get(den)
                if x is None or y is None:
                    continue
                ratio = lr.med(x["p50"]) / lr.med(y["p50"])
                overlap = not (max(x["p50"]) < min(y["p50"]) or min(x["p50"]) > max(y["p50"]))
                stat[(ds, ef, num, den)] = (ratio, overlap)
                p("| %s | %d | %s / %s (%s) | %.3f | %s | %.3f |" % (ds, ef, num, den, kind, ratio, "yes" if overlap else "no", lr.med(x["p99"]) / lr.med(y["p99"])))
    p("")

    # ---------------------------------------------------------------- verdicts
    p("## T22a: correctness (same top-10 sets and recall within 0.002, else NOT COMPARABLE)")
    p("")
    bad = [k for k, v in verdict22a.items() if v is False]
    unk = [k for k, v in verdict22a.items() if v is None]
    p("Checked on the real graph in every Rust cell above against the C counterpart (the C rungs equal L0 by the ladder test and its recall rule); the "
      "synthetic-graph check against L0 itself is the gate `ownvec-rust-test` (RustSmokeTest).")
    p("")
    p("- cells checked: %d, holds: %d, NOT COMPARABLE: %d, unknown: %d." % (len(verdict22a), sum(1 for v in verdict22a.values() if v), len(bad), len(unk)))
    for k in bad:
        p("  - NOT COMPARABLE and left out of T22b: %s ef %d %s/%s." % k)
    p("")

    p("## T22b: parity of the whole search (L4r p50 within %.2fx of L4 p50 in at least %d of 4 cells)" % (PARITY, PARITY_CELLS))
    p("")
    passes, inconc, seen = 0, 0, 0
    for ds in datasets:
        for ef in efs:
            if (ds, ef, "L4r", "L4") not in stat:
                continue
            seen += 1
            ratio, overlap = stat[(ds, ef, "L4r", "L4")]
            if verdict22a.get((ds, ef, "L4r", "vec")) is not True:
                st = "NOT COMPARABLE or unchecked, does not count"
            elif ratio <= PARITY:
                st = "parity" if ratio >= 1 / PARITY else "parity (Rust faster by more than %.2fx)" % PARITY
                passes += 1
            elif overlap:
                st = "inconclusive (ranges overlap), 5 more repetitions"
                inconc += 1
            else:
                st = "Rust slower, ranges do not overlap"
            p("- %s ef %d: L4r / L4 = %.3f, %s." % (ds, ef, ratio, st))
    p("")
    if seen < 4:
        p("Only %d of 4 cells have both arms: T22b is not decidable." % seen)
    elif passes >= PARITY_CELLS:
        p("**T22b HOLDS**: parity in %d of 4 cells. This is a statement about this port, this machine and this ISA only." % passes)
    elif passes + inconc >= PARITY_CELLS:
        p("**T22b INCONCLUSIVE**: parity in %d of 4 cells and %d cells inconclusive; 5 more repetitions of those cells are queued before any verdict (DECISIONS #240)." % (passes, inconc))
    else:
        p("**T22b NOT MET**: parity in %d of 4 cells; the L4r / L4 ratios above are the result (the first follow-up is an unchecked-indexing build, not part of this smoke test)." % passes)
    p("")

    p("## T22c: the ladder's Java-versus-native reading, with L4r in place of L4")
    p("")
    for ds in datasets:
        for ef in efs:
            if not any(k[0] == ds and k[3] == ef for k in cells):
                continue
            c = ctx.get(ds)
            lad_cells = collect(c[1]) if c else {}

            def get(arm, ds=ds, ef=ef, lad_cells=lad_cells):
                x = cells.get((ds, arm, "vec", ef)) or lad_cells.get((ds, arm, "vec", ef))
                return lr.med(x["p50"]) if x else None
            l0 = get("L0")
            H = hnswlib_ref(c[2], c[3], ef) if c else None
            if l0 is None or H is None:
                p("- %s ef %d: not computed (L0 p50 %s, hnswlib reference %s; they come from the ladder rows of the same graph, or WITH_L0=1)." % (
                    ds, ef, "present" if l0 is not None else "missing", "present" if H is not None else "missing"))
                continue
            T = l0 - H
            p("- %s ef %d: L0 p50 %.1f us, H %.1f us (Python floor removed), T = %.1f us." % (ds, ef, l0, H, T))
            if T < lr.GAP_FLOOR * H:
                p("  T is below %d percent of H: no gap to explain at this point." % int(lr.GAP_FLOOR * 100))
                continue
            for arm in ("L3br", "L3pr"):
                x = get(arm)
                if x is None:
                    continue
                c3 = (l0 - x) / T
                v = ("below 1/3: the remaining gap is traversal and memory, i.e. inherent to the JVM" if c3 < lr.USER_LOW
                     else "2/3 or more: the hot-path kernel should be native" if c3 >= lr.USER_HIGH
                     else "between 1/3 and 2/3: mixed, the kernel is part of it")
                p("  - Reading 1 on %s: c = %.2f, %s." % (arm, c3, v))
            java = [(get(x), x) for x in ("L1", "L2", "L2w") if get(x) is not None]
            l4r = get("L4r")
            if java and l4r is not None:
                bj, bname = min(java)
                fv, jv, rv = l0 - bj, bj - l4r, l4r - H
                p("  - Reading 2 (best Java rung %s at %.1f us, L4r at %.1f us): F = %.1f us (%.2f of T), J = %.1f us (%.2f of T, the Java tax), R = %.1f us (%.2f of T). F + J + R = %.1f us, T = %.1f us." % (
                    bname, bj, l4r, fv, fv / T, jv, jv / T, rv, rv / T, fv + jv + rv, T))
                if jv / T < lr.J_NOT_JAVA:
                    p("    J / T is below %.2f: the gap is not Java." % lr.J_NOT_JAVA)
                if rv / T > lr.R_MOST:
                    p("    R / T is above %.1f: most of the gap is not Java even with a native traversal." % lr.R_MOST)
            else:
                p("  - Reading 2: needs a Java rung and L4r; not available.")
            l3br = get("L3br")
            if l3br is not None and l4r is not None:
                g3, g4 = l0 - l3br, l0 - l4r
                if g4 <= 0:
                    p("  - Reading 3: L4r does not beat L0 here; no comparison.")
                else:
                    share = g3 / g4
                    v = ("a native kernel is the cheap way" if share >= lr.L3_VS_L4_MOST
                         else "the traversal itself is where Java loses; only a native search path would help" if share < lr.L3_VS_L4_MUCH
                         else "in between: kernel and traversal both matter")
                    p("  - Reading 3: L3br recovers %.2f of what L4r recovers, %s." % (share, v))
    p("")
    p("What this does not show: one machine, one ISA (x86-64 with AVX2 and FMA), no engine integration, no filtering, no build or update path, a port of the search only; "
      "the bounds-checked Rust indexing is part of the Rust cost reported here.")
    p("")
    text = "\n".join(out) + "\n"
    print(text)
    if a.out:
        with open(a.out, "w") as f:
            f.write(text)


if __name__ == "__main__":
    main()
