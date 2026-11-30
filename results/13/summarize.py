"""tiervec#13: the tables of results/13 from the run files. Run: uv run --no-project python summarize.py [DIR] (writes summary.md)."""

import re
import sys
from pathlib import Path

PERCENTS = [100, 125, 150, 175, 200]
KINDS = ["seal", "merge", "rebuild", "rebuild-held"]
MIB = 1024 * 1024


def fields(line):
    return dict(re.findall(r"(\w+)=(\S+)", line))


def main(root):
    peaks, caps = {}, {}
    for kind in KINDS:
        for line in (root / "runs" / f"peak-{kind}.txt").read_text().splitlines():
            f = fields(line)
            peaks[(kind, int(f["dim"]), int(f["sq8"]), int(f["rows"]))] = f
        for line in (root / "runs" / f"cap-{kind}.txt").read_text().splitlines():
            f = fields(line)
            key = (kind, int(f["dim"]), int(f["sq8"]), int(f["rows"]))
            caps.setdefault(key, {})[int(f["percent"])] = f["result"]
    assert len(peaks) == 4 * 4 * 5, len(peaks)
    assert len(caps) == 4 * 4 * 2 and all(sorted(c) == PERCENTS for c in caps.values()), len(caps)

    def shape(dim, sq8):
        return f"{dim}{' SQ8' if sq8 else ''}"

    out = [
        "# Tables of results/13",
        "",
        "Written by `summarize.py` from `runs/`. MiB is 1,048,576 bytes.",
        "",
        "## Live peak above what was held before the build, against the estimate",
        "",
        "Serial collector, no dead space, a full collection again and again while the build runs. Each cell: peak in MiB, and peak divided by the estimate. A sampled peak can only miss, so the true peak is this or higher.",
        "",
    ]
    for kind in KINDS:
        out += [f"### {kind}", "", "| Dimensions | " + " | ".join(f"{n:,} rows" for n in [100, 1000, 2000, 10000, 50000]) + " |",
                "| --- |" + " --- |" * 5]
        for dim, sq8 in [(128, 0), (384, 0), (768, 0), (384, 1)]:
            cells = []
            for n in [100, 1000, 2000, 10000, 50000]:
                f = peaks[(kind, dim, sq8, n)]
                above = int(f["peak"]) - int(f["base"])
                cells.append(f"{above / MIB:.1f} ({above / int(f['estimate']):.2f})")
            out.append(f"| {shape(dim, sq8)} | " + " | ".join(cells) + " |")
        out.append("")
    out += ["## Estimate in MiB", "", "| Dimensions | " + " | ".join(f"{n:,} rows" for n in [100, 1000, 2000, 10000, 50000]) + " |", "| --- |" + " --- |" * 5]
    for dim, sq8 in [(128, 0), (384, 0), (768, 0), (384, 1)]:
        out.append(f"| {shape(dim, sq8)} | " + " | ".join(f"{int(peaks[('seal', dim, sq8, n)]['estimate']) / MIB:.2f}" for n in [100, 1000, 2000, 10000, 50000]) + " |")
    out += [
        "",
        "## Does the build finish under a heap cap?",
        "",
        "G1 (the default), `-Xmx` = what the sample run held before the build + the given share of the estimate. Each cell: the smallest share of the five (100, 125, 150, 175, 200%) from which on every larger one finished; `> 200%` when 200% ran out of memory.",
        "",
        "| Build | Dimensions | 10,000 rows | 50,000 rows |",
        "| --- | --- | --- | --- |",
    ]
    for kind in KINDS:
        for dim, sq8 in [(128, 0), (384, 0), (768, 0), (384, 1)]:
            cells = []
            for n in [10000, 50000]:
                c = caps[(kind, dim, sq8, n)]
                assert set(c.values()) <= {"ok", "oom"}, (kind, dim, sq8, n, c)
                least = next((p for i, p in enumerate(PERCENTS) if all(c[q] == "ok" for q in PERCENTS[i:])), None)
                cells.append("> 200%" if least is None else f"{least}%")
            out.append(f"| {kind} | {shape(dim, sq8)} | " + " | ".join(cells) + " |")
    out.append("")
    (root / "summary.md").write_text("\n".join(out))


main(Path(sys.argv[1] if len(sys.argv) > 1 else "."))
