"""The tables of the quantization recall studies of issues #73 and #72 (workflow quant-recall.yml): read the `BINARY`, `BINARY-EXACT`, `SQ8-BUILD` and `SQ8` lines
that `ai.humem.tiervec.QuantRecall` wrote, and print them as Markdown. Every figure is read from those lines; nothing is typed.

    uv run --no-project --python 3.12 python .github/scripts/quant-recall-summary.py DIR [--expect N]

DIR holds, at any depth, one `result.txt` per job and arm. `--expect N` fails the run when fewer than N result files with a final `SUMMARY status=OK` line are
there. A GitHub runner is a shared machine: recall and bytes do not depend on timing, so they are the figures of the library, and no latency is read or shown.
Standard library only.
"""

import argparse
import statistics
import sys
from pathlib import Path


def fields(line):
    out = {}
    for part in line.split()[1:]:
        key, eq, value = part.partition("=")
        if eq:
            out[key] = value
    return out


def read(directory):
    """({data: {(rows, factor): (mean, min, exactPath)}}, {data: {rows: bytesHeld}}, sq8 builds, sq8 cells, files read)"""
    binary, exact, builds, cells, files = {}, {}, [], [], 0
    for path in sorted(Path(directory).rglob("result.txt")):
        lines = path.read_text().splitlines()
        if not any(line.startswith("SUMMARY status=OK ") for line in lines):
            print(f"{path}: the run did not end with status=OK, left out", file=sys.stderr)
            continue
        files += 1
        for line in lines:
            tag = line.split(" ", 1)[0]
            if tag not in ("BINARY", "BINARY-EXACT", "SQ8-BUILD", "SQ8"):
                continue
            f = fields(line)
            if tag == "BINARY":
                key = (f["data"], int(f["dim"]))
                binary.setdefault(key, {})[(int(f["rows"]), int(f["rerankFactor"]))] = (
                    float(f["recallMean"]),
                    float(f["recallMin"]),
                    f["exactPath"] == "true",
                    int(f["bytesHeld"]),
                )
            elif tag == "BINARY-EXACT":
                exact.setdefault(f["data"], {})[int(f["rows"])] = int(f["bytesHeld"])
            elif tag == "SQ8-BUILD":
                builds.append(f)
            else:
                cells.append(f)
    return binary, exact, builds, cells, files


def binary_tables(binary, exact):
    out = []
    for (data, dim), cells in sorted(binary.items()):
        sizes = sorted({rows for rows, _ in cells})
        factors = sorted({factor for _, factor in cells})
        out.append(
            f"#### `{data}` (dimension {dim}): `FlatIndex` with `Quant.BINARY`, recall@10 against an exact scan, mean over the queries (lowest query in brackets)"
        )
        out.append("")
        out.append("| `rerankFactor` (candidates kept) | " + " | ".join(f"{n:,} rows" for n in sizes) + " |")
        out.append("|---|" + "---:|" * len(sizes))
        for factor in factors:
            row = []
            for n in sizes:
                c = cells.get((n, factor))
                row.append("" if c is None else f"{c[0]:.4f} ({c[1]:.2f})" + (" exact path" if c[2] else ""))
            out.append(f"| {factor} ({factor * 10:,}) | " + " | ".join(row) + " |")
        out.append("")
        held = []
        for n in sizes:
            e, b = exact.get(data, {}).get(n), next((c[3] for (r, _), c in cells.items() if r == n), None)
            if e is not None and b is not None:
                held.append(f"{n:,} rows: {e / n:,.0f} bytes per row exact, {b / n:,.0f} with the codes")
        if held:
            out.append(
                "Bytes held by the index (the fp32 vectors stay for the rerank, so the codes add to them): "
                + "; ".join(held)
                + "."
            )
            out.append("")
    return out


def sq8_tables(builds, cells):
    out = []
    datas = sorted({b["data"] for b in builds})
    for data in datas:
        mine = [b for b in builds if b["data"] == data]
        rows = int(mine[0]["rows"])
        seeds = sorted({b["seed"] for b in mine})
        arms = ["fp32", "sq8"]
        out.append(
            f"#### `{data}`: sealed graph of {rows:,} rows, `M` {mine[0]['M']}, `efConstruction` {mine[0]['efConstruction']}, seeds {', '.join(seeds)}"
        )
        out.append("")
        efs = sorted({int(c["ef"]) for c in cells if c["data"] == data})
        out.append(
            "Recall@10 at each beam width (with more than one seed: the median, and the lowest to the highest seed in brackets):"
        )
        out.append("")
        out.append("| arm | " + " | ".join(f"ef {ef}" for ef in efs) + " |")
        out.append("|---|" + "---:|" * len(efs))
        for arm in arms:
            row = []
            for ef in efs:
                v = [
                    float(c["recallMean"])
                    for c in cells
                    if c["data"] == data and c["arm"] == arm and int(c["ef"]) == ef
                ]
                row.append(
                    ""
                    if not v
                    else f"{v[0]:.4f}"
                    if len(v) == 1
                    else f"{statistics.median(v):.4f} ({min(v):.4f} to {max(v):.4f})"
                )
            out.append(f"| {arm} | " + " | ".join(row) + " |")
        out.append("")
        out.append(
            "Memory after the build, per row (the median over the seeds). `bytesHeld` is the count of the library; heap is what stays used after full collections, over the same JVM without the index (the rows and queries of the program are held in both and are not counted):"
        )
        out.append("")
        out.append(
            "| arm | `bytesHeld` of the builder | heap with the builder | `bytesHeld` of the sealed graph | heap with the sealed graph only |"
        )
        out.append("|---|---:|---:|---:|---:|")
        for arm in arms:
            b = [x for x in mine if x["arm"] == arm]
            if not b:
                continue

            def med(key):
                return statistics.median(int(x[key]) for x in b) / rows

            out.append(
                f"| {arm} | {med('builderBytesHeld'):,.0f} | {med('builderHeapBytes'):,.0f} | {med('sealedBytesHeld'):,.0f} | {med('sealedHeapBytes'):,.0f} |"
            )
        out.append("")
    return out


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("dir")
    ap.add_argument("--expect", type=int, default=1)
    args = ap.parse_args()
    binary, exact, builds, cells, files = read(args.dir)
    if files < args.expect:
        print(f"{files} result files with status=OK, {args.expect} expected", file=sys.stderr)
        return 1
    out = []
    if binary:
        out += binary_tables(binary, exact)
    if builds:
        out += sq8_tables(builds, cells)
    print("\n".join(out))
    return 0


if __name__ == "__main__":
    sys.exit(main())
