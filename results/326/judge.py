"""Judge the screens S-R1 and S-R2 of tiervec#326 against the bars posted on the issue (comments 7365998574 and 7366130799). Prints the tables."""
import re, os
R = os.path.join(os.path.dirname(os.path.abspath(__file__)), "runs")
def load(dim, arm, seed):
    d = f"{R}/d{dim}-{arm}-s{seed}"
    tsv = {}
    p = f"{d}/gates.tsv"
    if not os.path.exists(p): return None
    for line in open(p).read().splitlines()[1:]:
        run, gate, check, value, op, bar, status = line.split("\t")
        tsv[(gate, check)] = value
    reads = {}
    for line in open(d + ".log"):
        m = re.match(r"READS kind=(\S+) searches=\d+ .* fp32RowsPerSearch=([\d.]+)", line)
        if m and m.group(1) not in reads: reads[m.group(1)] = float(m.group(2))
    layout = [l.strip() for l in open(d + ".log") if l.startswith("LAYOUT")]
    return {"recall": float(tsv[("recall", "afterLoad")]), "fr": {s: float(tsv[("filtered", f"recall@{s}")]) for s in ("0.5", "0.1", "0.01", "0.001")},
            "reads": reads, "layout": layout[0] if layout else ""}
ok = True
for dim in (768, 1536):
    rows = []
    for seed in (1, 2, 3):
        a, b = load(dim, "a", seed), load(dim, "b", seed)
        if not a or not b: print(f"dim {dim} seed {seed}: missing"); ok = False; continue
        rows.append((seed, a, b))
    print(f"\n== {dim} dimensions, {len(rows)} seed pairs")
    print("| Seed | recall A | recall B | rows/search A | rows/search B | B over A |\n|---|---|---|---|---|---|")
    s1 = True
    for seed, a, b in rows:
        ra, rb = a["reads"]["idle"], b["reads"]["idle"]
        print(f"| {seed} | {a['recall']:.4f} | {b['recall']:.4f} | {ra:.1f} | {rb:.1f} | {rb/ra:.3f} |")
        s1 &= b["recall"] >= a["recall"] - 0.005 and rb <= 0.2 * ra
    print(f"S-R1 {'PASS' if s1 else 'FAIL'}")
    print("| Share | seed | recall A | recall B | rows/search A | rows/search B | B over A |\n|---|---|---|---|---|---|---|")
    s2 = True
    for share in ("0.5", "0.1", "0.01", "0.001"):
        for seed, a, b in rows:
            fa, fb = a["fr"][share], b["fr"][share]
            ra, rb = a["reads"]["filtered-" + share], b["reads"]["filtered-" + share]
            print(f"| {share} | {seed} | {fa:.4f} | {fb:.4f} | {ra:.1f} | {rb:.1f} | {rb/ra if ra else float('nan'):.3f} |")
            if share in ("0.5", "0.1"): s2 &= fb >= 0.995 * fa and rb <= 0.2 * ra
            else: s2 &= fb >= 0.995 and (share == "0.001" or rb <= 0.2 * ra)
    print(f"S-R2 {'PASS' if s2 else 'FAIL'}")
    for seed, a, b in rows:
        seg = lambda r: re.search(r"segments=(\d+) segmentsMapped=(\d+) segmentsSq8=(\d+)", r["layout"]).groups()
        print(f"layout seed {seed}: arm A segments/mapped/sq8 = {'/'.join(seg(a))}, arm B = {'/'.join(seg(b))}")
    ok &= s1 and s2
print("\nOVERALL", "PASS" if ok else "FAIL")
