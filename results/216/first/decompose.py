"""Post hoc, not part of the rules: search p50 by period of the write stream (before, during, after the long merge), from the per-search dumps."""
import csv, gzip, re
from pathlib import Path
from statistics import median
runs, raw = Path("main/runs"), Path("searches")
for cell in ("defdel", "dbdel", "cand"):
    acc, fin, exact = {}, {}, {}
    for n in range(1, 6):
        for b in ("base", "head"):
            txt = (runs / f"{cell}.r{n}.{b}.txt").read_text()
            longs = [(float(a) * 1e6, (float(a) + float(s)) * 1e6) for a, s in re.findall(r"^MERGE atSeconds=(\S+) seconds=(\S+) .*long=true", txt, re.M)]
            first, last = longs[0][0], longs[-1][1]
            rows = list(csv.DictReader(gzip.open(raw / f"{cell}.r{n}.{b}.searches.csv.gz", "rt")))
            for r in rows:
                s, e = int(r["startUs"]), int(r["endUs"])
                per = "before" if e <= first else "after" if s >= last else "during" if any(s < y and e > x for x, y in longs) else "between"
                acc.setdefault((per, b, n), []).append((e - s, int(r["segments"]), int(r["tail"])))
            f = re.search(r"^FINAL .*segments=(\d+) segmentSizes=(\S+) tail=(\d+)", txt, re.M)
            x = re.search(r"^FIXED label=final .*recall=(\S+) p50us=(\S+) ", txt, re.M)
            fin.setdefault(b, []).append((int(f[1]), float(x[1]), float(x[2])))
            exact.setdefault(b, []).append({m[0]: float(m[1]) for m in re.findall(r"^SEARCH scope=(\w+) n=\d+ p50us=(\S+)", txt, re.M)})
    print(f"== {cell}")
    for per in ("before", "during", "between", "after"):
        ns = [n for n in range(1, 6) if all(len(acc.get((per, b, n), [])) >= 50 for b in ("base", "head"))]
        if not ns:
            continue
        out = []
        for b in ("base", "head"):
            p = [sorted(v[0] for v in acc[(per, b, n)])[len(acc[(per, b, n)]) // 2] for n in ns]
            segs = [sum(v[1] for v in acc[(per, b, n)]) / len(acc[(per, b, n)]) for n in ns]
            tail = [sum(v[2] for v in acc[(per, b, n)]) / len(acc[(per, b, n)]) for n in ns]
            out.append((p, median(len(acc[(per, b, n)]) for n in ns), median(segs), median(tail)))
        ratio = [h / m for m, h in zip(out[0][0], out[1][0])]
        print(f"{per:8} rounds {len(ns)} searches {out[0][1]}/{out[1][1]}  p50us main {median(out[0][0])} PR {median(out[1][0])}  ratio median {median(ratio):.3f} ({min(ratio):.3f} to {max(ratio):.3f})  segments {out[0][2]:.2f}/{out[1][2]:.2f}  tail {out[0][3]:.0f}/{out[1][3]:.0f}")
    for b in ("base", "head"):
        print(f"final {b}: segments {median(v[0] for v in fin[b])} recall {median(v[1] for v in fin[b]):.5f} p50us at ef 100 {median(v[2] for v in fin[b]):.1f}")
    for scope in ("all", "longmerge"):
        r = [h[scope] / m[scope] for m, h in zip(exact["base"], exact["head"])]
        print(f"exact p50 ratio {scope}: {median(r):.5f}")
