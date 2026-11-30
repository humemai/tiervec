"""The size-threshold screen S26 (docs/SCREEN-IDEAS.md, "The size-threshold screen", issue #275): tables and the three rules.

Run: uv run --no-project python results/275/report.py results/screen/46384064542 results/screen/46404204516 > results/275/analysis.txt

Each directory (one run) holds one folder per artifact of the workflow (result.txt and results.tsv of one data and seed, any part), and the folder
size-screen-age-seal-check. Every number printed comes from those files; nothing is typed in.
"""

import csv
import re
import sys
from pathlib import Path

DATA = ("generated", "real")
SEEDS = ("1", "2", "3")
SHAPES = ("p200", "p2000", "a10k")
COLS = ("recallChurnMean", "recallFinal", "distancesPerSearch", "rowsBuiltPerRowWritten", "bytesHeldPerRow")


def load(roots):
    rows, counters, bad, collections, files = {}, {}, set(), {}, []
    for folder in sorted((p for root in roots for p in root.iterdir() if p.is_dir() and (p / "result.txt").exists()), key=lambda p: p.name):
        text = (folder / "result.txt").read_text()
        data = "real" if re.search(r"^POOL dir=", text, re.M) else "generated"
        seed = re.search(r"^OPTIONS .*\bseed=(\d+)", text, re.M).group(1)
        commit = re.search(r"^RUN .*\bcommit=(\S+)", text, re.M).group(1)
        status = re.search(r"^SUMMARY status=(\S+)", text, re.M)
        files.append((folder.name, data, seed, commit, status.group(1) if status else "unfinished"))
        for m in re.finditer(r"^SHAPE name=(\S+) .*\bcollections=(\d+)", text, re.M):
            collections[m.group(1)] = int(m.group(2))
        for m in re.finditer(r"^COUNTERS shape=(\S+) variant=(\S+) (.*)$", text, re.M):
            counters[(data, seed, m.group(1), m.group(2))] = {k: int(v) for k, v in (kv.split("=") for kv in m.group(3).split())}
        for m in re.finditer(r"^FAILURE shape=(\S+) variant=(\S+) (.*)$", text, re.M):
            if "violations" in m.group(3) or "maintenance" in m.group(3):
                bad.add((data, seed, m.group(1), m.group(2)))
        with open(folder / "results.tsv", newline="") as f:
            for r in csv.DictReader(f, delimiter="\t"):
                key = (data, seed, r["shape"], r["variant"])
                if key in rows:
                    raise SystemExit(f"{key} is in two folders")
                rows[key] = {c: float(r[c]) for c in COLS} | {"violations": int(r["violations"])}
                if rows[key]["violations"] > 0:
                    bad.add(key)
    return rows, counters, bad, collections, files


def fmt(x, digits=4):
    if x is None:
        return "-"
    if digits == 0:
        return f"{x:,.0f}"
    if isinstance(x, int) or float(x).is_integer() and abs(x) >= 100:
        return f"{int(x):,}"
    return f"{x:.{digits}f}"


def span(values, digits=4):
    values = [v for v in values if v is not None]
    if not values:
        return "-"
    lo, hi = fmt(min(values), digits), fmt(max(values), digits)
    return lo if lo == hi else f"{lo} to {hi}"


def derived(c, n):
    """per collection figures of one COUNTERS line; n is the number of collections of the shape"""
    if c is None:
        return {}
    seals = c["ageSeals"] + c["sizeSeals"]
    return {
        "ageSeals": c["ageSeals"] / n,
        "sizeSeals": c["sizeSeals"] / n,
        "ageShare": c["ageSeals"] / seals if seals else None,
        "rowsPerAgeSeal": c["ageSealRows"] / c["ageSeals"] if c["ageSeals"] else None,
        "rowsPerSizeSeal": c["sizeSealRows"] / c["sizeSeals"] if c["sizeSeals"] else None,
        "oneRowShare": (c["ageSealRows1"] + c["sizeSealRows1"]) / seals if seals else None,
        "upTo10Share": (c["ageSealRows1"] + c["sizeSealRows1"] + c["ageSealRows2to10"] + c["sizeSealRows2to10"]) / seals if seals else None,
        "merges": c["merges"] / n,
        "mergedRows": c["mergedRows"] / n,
        "segmentsPerSearch": c["segmentsSearched"] / c["searchCalls"] if c["searchCalls"] else None,
        "segmentsMax": c["segmentsMax"] / n,
        "minutes": c["minutes"] / n,
    }


def main(roots):
    rows, counters, bad, collections, files = load(roots)
    variants = []
    for k in rows:
        if k[3] not in variants:
            variants.append(k[3])
    print("# Size-threshold screen S26: analysis")
    print()
    print("Printed by results/275/report.py from the files in", " and ".join(f"results/screen/{root.name}/" for root in roots) + ".")
    check = next((root / "size-screen-age-seal-check" / "age-seal.txt" for root in roots
                  if (root / "size-screen-age-seal-check" / "age-seal.txt").exists()), roots[0] / "missing")
    print()
    print("## Age-seal check (library clock)")
    print()
    check_ok = check.exists() and "AGE-SEAL result=OK" in check.read_text()
    print("```")
    print(check.read_text().strip() if check.exists() else "missing")
    print("```")
    print()
    print("## Files")
    print()
    print("| folder | data | seed | commit | status |")
    print("|---|---|---|---|---|")
    for f in files:
        print("| " + " | ".join(f) + " |")
    missing = [(d, s, sh, v) for d in DATA for s in SEEDS for sh in SHAPES for v in variants if (d, s, sh, v) not in rows]
    print()
    print(f"Cells missing: {len(missing)}; cells with a failing violation or a failed maintenance: {len(bad)} {sorted(bad) if bad else ''}")

    def ok(d, s, sh, v):
        return (d, s, sh, v) in rows and (d, s, sh, v) not in bad and check_ok

    def get(d, s, sh, v, col):
        r = rows.get((d, s, sh, v))
        return None if r is None else r[col]

    def der(d, s, sh, v, key):
        return derived(counters.get((d, s, sh, v)), collections.get(sh, 1)).get(key)

    for sh in SHAPES:
        for d in DATA:
            print()
            print(f"## {sh}, {d} data ({collections.get(sh, '?')} collections; range over seeds 1 to 3)")
            print()
            print("| variant | recallChurnMean | recallFinal | distancesPerSearch | rowsBuiltPerRowWritten | bytesHeldPerRow |")
            print("|---|---|---|---|---|---|")
            for v in variants:
                cells = [span([get(d, s, sh, v, c) for s in SEEDS], 4 if c.startswith("recall") else 1) for c in COLS]
                print(f"| `{v}` | " + " | ".join(cells) + " |")
            print()
            print("| variant | seals by age | by size | share by age | rows per age seal | rows per size seal | seals of 1 row | of at most 10 | merges | rows merged | segments per search | most segments |")
            print("|---|---|---|---|---|---|---|---|---|---|---|---|")
            for v in variants:
                if v == "exact":
                    continue
                keys = ("ageSeals", "sizeSeals", "ageShare", "rowsPerAgeSeal", "rowsPerSizeSeal", "oneRowShare", "upTo10Share", "merges", "mergedRows", "segmentsPerSearch", "segmentsMax")
                digits = {"ageShare": 3, "oneRowShare": 3, "upTo10Share": 3, "segmentsPerSearch": 2}
                print(f"| `{v}` | " + " | ".join(span([der(d, s, sh, v, k) for s in SEEDS], digits.get(k, 1)) for k in keys) + " |")

    print()
    print("## Rule 1: the seal by age makes tiny segments that cost work")
    print()
    print("| shape | data | seed | share by age | rows per age seal | built ratio | distances ratio | recall difference | holds |")
    print("|---|---|---|---|---|---|---|---|---|")
    rule1 = {}
    for sh in ("p2000", "a10k"):
        held = True
        for d in DATA:
            for s in SEEDS:
                if not (ok(d, s, sh, "d-a60") and ok(d, s, sh, "d-a0")):
                    held = False
                    print(f"| {sh} | {d} | {s} | not judged | | | | | no |")
                    continue
                share, size = der(d, s, sh, "d-a60", "ageShare"), der(d, s, sh, "d-a60", "rowsPerAgeSeal")
                b0, b60 = get(d, s, sh, "d-a0", "rowsBuiltPerRowWritten"), get(d, s, sh, "d-a60", "rowsBuiltPerRowWritten")
                q0, q60 = get(d, s, sh, "d-a0", "distancesPerSearch"), get(d, s, sh, "d-a60", "distancesPerSearch")
                r0, r60 = get(d, s, sh, "d-a0", "recallChurnMean"), get(d, s, sh, "d-a60", "recallChurnMean")
                built = b60 / b0 if b0 else float("inf") if b60 > 0 else 1.0
                dist = q60 / q0
                tiny = share is not None and share >= 0.5 and size is not None and size <= 10
                cost = built >= 1.5 or dist >= 1.1 or r60 < r0 - 0.005
                h = tiny and cost
                held = held and h
                print(f"| {sh} | {d} | {s} | {fmt(share, 3)} | {fmt(size, 2)} | {fmt(built, 2)} | {fmt(dist, 3)} | {r60 - r0:+.4f} | {'yes' if h else 'no'} |")
        rule1[sh] = held
    print()
    for sh, h in rule1.items():
        print(f"Rule 1 on {sh}: {'HOLDS' if h else 'does not hold'}")

    print()
    print("## Rule 2: another age as the default")
    print()
    print("| variant | shape | data | seed | recall difference | distances ratio | built ratio | holds |")
    print("|---|---|---|---|---|---|---|---|")
    rule2 = {}
    for v in ("d-a0", "d-a600", "d-a3600"):
        held = True
        for sh in ("p2000", "a10k"):
            for d in DATA:
                for s in SEEDS:
                    if not (ok(d, s, sh, v) and ok(d, s, sh, "d-a60")):
                        held = False
                        print(f"| `{v}` | {sh} | {d} | {s} | not judged | | | no |")
                        continue
                    rd = get(d, s, sh, v, "recallChurnMean") - get(d, s, sh, "d-a60", "recallChurnMean")
                    dr = get(d, s, sh, v, "distancesPerSearch") / get(d, s, sh, "d-a60", "distancesPerSearch")
                    b60 = get(d, s, sh, "d-a60", "rowsBuiltPerRowWritten")
                    br = get(d, s, sh, v, "rowsBuiltPerRowWritten") / b60 if b60 else 1.0
                    h = rd >= -0.005 and dr <= 1.0 and br <= 0.67
                    held = held and h
                    print(f"| `{v}` | {sh} | {d} | {s} | {rd:+.4f} | {fmt(dr, 3)} | {fmt(br, 3)} | {'yes' if h else 'no'} |")
        rule2[v] = held
    print()
    for v, h in rule2.items():
        print(f"Rule 2 for {v}: {'CANDIDATE' if h else 'not a candidate'}")

    print()
    print("## Rule 3: another smallLimit or tailLimit for a timed study")
    print()
    print("| variant | against | shape | data | seed | recall difference | distances ratio | built difference | holds |")
    print("|---|---|---|---|---|---|---|---|---|")
    rule3 = {}
    for v in variants:
        if not re.match(r"^[st]\d+-a(0|60)$", v):
            continue
        base = "d-a0" if v.endswith("-a0") else "d-a60"
        held, judged = True, 0
        for sh in SHAPES:
            built_any = any((get(d, s, sh, v, "rowsBuiltPerRowWritten") or 0) > 0 or (get(d, s, sh, base, "rowsBuiltPerRowWritten") or 0) > 0 for d in DATA for s in SEEDS)
            if not built_any:
                continue
            for d in DATA:
                for s in SEEDS:
                    if not (ok(d, s, sh, v) and ok(d, s, sh, base)):
                        held = False
                        print(f"| `{v}` | `{base}` | {sh} | {d} | {s} | not judged | | | no |")
                        continue
                    judged += 1
                    rd = get(d, s, sh, v, "recallChurnMean") - get(d, s, sh, base, "recallChurnMean")
                    dr = get(d, s, sh, v, "distancesPerSearch") / get(d, s, sh, base, "distancesPerSearch")
                    bd = get(d, s, sh, v, "rowsBuiltPerRowWritten") - get(d, s, sh, base, "rowsBuiltPerRowWritten")
                    h = rd >= -0.005 and dr <= 0.8 and bd <= 1.0
                    held = held and h
                    print(f"| `{v}` | `{base}` | {sh} | {d} | {s} | {rd:+.4f} | {fmt(dr, 3)} | {bd:+.2f} | {'yes' if h else 'no'} |")
        rule3[v] = held and judged > 0
    print()
    for v, h in rule3.items():
        print(f"Rule 3 for {v}: {'CANDIDATE' if h else 'not a candidate'}")

    # the tables that the pull request, the issues, and SCREEN-IDEAS.md quote, so that no figure there is typed by hand
    print()
    print("## Summary for posts")
    print()
    print("Range over seeds 1 to 3. Seals and merges per collection.")
    print()
    print("| shape, data | variant | seals by age | rows per age seal | rows built per row written | distances per search | segments per search | recallChurnMean |")
    print("|---|---|---|---|---|---|---|---|")
    for sh in ("p2000", "a10k"):
        for d in DATA:
            for v in ("exact", "d-a60", "d-a0", "d-a600", "d-a3600"):
                cells = [
                    span([der(d, s, sh, v, "ageSeals") for s in SEEDS], 0) if v != "exact" else "-",
                    span([der(d, s, sh, v, "rowsPerAgeSeal") for s in SEEDS], 1) if v != "exact" else "-",
                    span([get(d, s, sh, v, "rowsBuiltPerRowWritten") for s in SEEDS], 1),
                    span([get(d, s, sh, v, "distancesPerSearch") for s in SEEDS], 0),
                    span([der(d, s, sh, v, "segmentsPerSearch") for s in SEEDS], 2) if v != "exact" else "-",
                    span([get(d, s, sh, v, "recallChurnMean") for s in SEEDS], 4),
                ]
                print(f"| {sh}, {d} | `{v}` | " + " | ".join(cells) + " |")
    print()
    print("Rows merged per merge of d-a60, and minutes of the replay clock per collection:")
    print()
    print("| shape, data | rows merged per merge | minutes |")
    print("|---|---|---|")
    for sh in ("p2000", "a10k"):
        for d in DATA:
            per = [counters[(d, s, sh, "d-a60")]["mergedRows"] / counters[(d, s, sh, "d-a60")]["merges"] for s in SEEDS if (d, s, sh, "d-a60") in counters]
            mins = [der(d, s, sh, "d-a60", "minutes") for s in SEEDS]
            print(f"| {sh}, {d} | {span(per, 0)} | {span(mins, 0)} |")
    print()
    print("Share of graph edges between clusters at the last checkpoint (graph.tsv), the rule of #270:")
    print()
    print("| shape, data | " + " | ".join(f"`{v}`" for v in ("d-a60", "d-a0", "d-a600", "d-a3600")) + " |")
    print("|---|---|---|---|---|")
    share = cross_cluster(roots)
    for sh in ("p2000", "a10k"):
        for d in DATA:
            cells = [span([share[(d, s, sh, v)] for s in SEEDS if (d, s, sh, v) in share], 4) for v in ("d-a60", "d-a0", "d-a600", "d-a3600")]
            print(f"| {sh}, {d} | " + " | ".join(cells) + " |")


def cross_cluster(roots):
    """{(data, seed, shape, variant): crossClusterShare at the last checkpoint} from graph.tsv of every folder."""
    share = {}
    for root in roots:
        for folder in sorted(p for p in root.iterdir() if (p / "graph.tsv").exists()):
            text = (folder / "result.txt").read_text()
            data = "real" if re.search(r"^POOL dir=", text, re.M) else "generated"
            seed = re.search(r"^OPTIONS .*\bseed=(\d+)", text, re.M).group(1)
            last = {}
            with open(folder / "graph.tsv", newline="") as f:
                for r in csv.DictReader(f, delimiter="\t"):
                    key = (data, seed, r["shape"], r["variant"])
                    if key not in last or int(r["checkpoint"]) >= last[key][0]:
                        last[key] = (int(r["checkpoint"]), float(r["crossClusterShare"]))
            share.update({k: v for k, (_, v) in last.items()})
    return share


if __name__ == "__main__":
    main([Path(a) for a in sys.argv[1:]])
