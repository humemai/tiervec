#!/usr/bin/env python3
"""The params of the engines are the library test's picks, taken from its files and never typed.

picks/settings.tsv and picks/versions.tsv are copies of the files of the kit fair-752-final-20261225 (research/clean-kit-freeze-752, 44704967).

    picks.py write <engines.tsv>...    writes the files from the picks
    picks.py check <engines.tsv>...    exit 4 when a file differs from the picks in a name, the params (a -list engine has list_limit 500 more), or the threads
"""

import json
import pathlib
import sys

HERE = pathlib.Path(__file__).resolve().parent / "picks"
# engine: (file of the library test, row, threads)
PICKS = {
    "tiervec-own": ("versions.tsv", "base", 2),
    "tiervec-own-grow": ("versions.tsv", "onegraph", 2),
    "tiervec-common": ("versions.tsv", "base", 2),
    "tiervec-common-grow": ("versions.tsv", "onegraph", 2),
    "faiss": ("settings.tsv", "faiss-s12", 2),
    "qdrant": ("settings.tsv", "qdrant-s8", 1),
    "qdrant-own": ("settings.tsv", "qdrant-s8", 1),
    "diskann3": ("settings.tsv", "diskann3-s12", 2),
    "diskann3-store": ("settings.tsv", "diskann3-s12", 2),
    "faiss-list": ("settings.tsv", "faiss-s12", 2),
    "diskann3-list": ("settings.tsv", "diskann3-s12", 2),
}
# not of the library test: the baseline without an index, and the reference
OTHERS = {"none": ("{}", 2), "vec1": ('{"index":"flat"}', 2)}
ORDER = ["none", "tiervec-own", "tiervec-own-grow", "tiervec-common", "tiervec-common-grow", "faiss", "qdrant", "diskann3", "diskann3-store", "faiss-list", "diskann3-list", "vec1"]
# a form of its own test (kits/qdrant-own-752): a line of the engines.tsv beside this file, and of no kit
OPTIONAL = ["qdrant-own"]
# rows of the exact list in front of the -list engines
LIST_LIMIT = 500
HEADER = "# name\tparams\tthreads (the library test's picks: written and checked by picks.py, never typed)\n"


def rows(name):
    """name -> params text of a file of the library test: settings.tsv has the params third, versions.tsv too (name, commit, params, design)."""
    out = {}
    for line in (HERE / name).read_text().splitlines():
        if line and not line.startswith("#"):
            f = line.split("\t")
            out[f[0]] = f[2]
    return out


def expected(engine):
    if engine in OTHERS:
        return OTHERS[engine]
    file, row, threads = PICKS[engine]
    return rows(file)[row], threads


def write(path):
    lines = [HEADER]
    main_file = pathlib.Path(path).resolve().parent == HERE.parent
    for engine in ORDER + (OPTIONAL if main_file else []):
        params, threads = expected(engine)
        if engine.endswith("-list"):
            params = f'{params.rstrip()[:-1]},"list_limit":{LIST_LIMIT}}}'
        lines.append(f"{engine}\t{params}\t{threads}\n")
    pathlib.Path(path).write_text("".join(lines))


def differences(path):
    seen, bad = [], []
    for line in pathlib.Path(path).read_text().splitlines():
        if not line or line.startswith("#"):
            continue
        engine, params, threads = line.split("\t")
        seen.append(engine)
        if engine not in ORDER + OPTIONAL:
            bad.append(f"{engine}: no pick for this name")
            continue
        got, (want, want_threads) = json.loads(params), expected(engine)
        if engine.endswith("-list") and got.pop("list_limit", None) != LIST_LIMIT:
            bad.append(f"{engine}: list_limit is not {LIST_LIMIT}")
        if got != json.loads(want):
            bad.append(f"{engine}: params {params}, the pick is {want}")
        if int(threads) != want_threads:
            bad.append(f"{engine}: {threads} threads, the pick has {want_threads}")
    bad += [f"{engine}: not there once" for engine in ORDER if seen.count(engine) != 1]
    bad += [f"{engine}: there more than once" for engine in OPTIONAL if seen.count(engine) > 1]
    return bad


def main(argv):
    if len(argv) < 2 or argv[0] not in ("write", "check"):
        sys.exit("picks.py write|check <engines.tsv>...")
    failed = False
    for path in argv[1:]:
        if argv[0] == "write":
            write(path)
        for x in differences(path):
            failed = True
            print(f"{path}: {x}", file=sys.stderr)
    if failed:
        sys.exit(4)


if __name__ == "__main__":
    main(sys.argv[1:])
