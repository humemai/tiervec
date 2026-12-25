"""Prints the tables of README.md from results.txt: python -I research/747-shared-rebuild/tables.py"""

from pathlib import Path

RECALL = ["RECALL10_EF40", "RECALL10_EF80", "RECALL10_EF160"]


def read():
    """the result lines of results.txt as {case: {name: value}}"""
    out = {}
    for line in (Path(__file__).parent / "results.txt").read_text().splitlines():
        case, sep, rest = line.partition(": ")
        if sep:
            words = rest.split()
            out[case] = dict(zip(words[::2], words[1::2]))
    return out


def table(head, rows):
    print("| " + " | ".join(head) + " |")
    print("|" + "---|" * len(head))
    for row in rows:
        print("| " + " | ".join(row) + " |")
    print()


def main():
    r = read()
    ef = ["recall@10, ef 40", "ef 80", "ef 160"]
    rows = []
    for n in ["300000", "1000000"]:
        for case, name in [("before", "rebuild, main"), ("shared", "rebuild, shared codes")]:
            c = r[f"{n} {case}"]
            rows.append([f"{int(n):,}", name, c["PEAK_RSS_MB"], c["HELD_HEAP_MB"], *(c[k] for k in RECALL)])
    table(["rows", "", "peak RSS MB", "heap held after MB", *ef], rows)
    rows = []
    for case, data, how in [
        *((f"stream inf {i}", "stream of new topics", "kept") for i in (1, 2, 3)),
        *((f"stream 0 {i}", "stream of new topics", "recomputed") for i in (1, 2, 3)),
        ("shift inf", "strong shift", "kept"),
        ("shift 0", "strong shift", "recomputed"),
    ]:
        c = r[case]
        share = c.get("SHARE_MAX", c["SHARE"])
        rows.append([data, how, share, *(c[k] for k in RECALL)])
    table(["100,000 rows", "mean", "largest share", *ef], rows)


if __name__ == "__main__":
    main()
