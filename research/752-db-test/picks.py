#!/usr/bin/env python3
"""The params of the engines are the library test's picks, taken from its files and never typed.

picks/settings.tsv and picks/versions.tsv are copies of the files of the kit fair-752-final-20261225 (research/clean-kit-freeze-752, 44704967).

    picks.py write <engines.tsv>...    writes the files from the picks
    picks.py check <engines.tsv>...    exit 4 when a file differs from the picks in a name, the params (a -list engine has list_limit 500 more), or the
                                       threads, or when an adapter's source is not that of the library test (EXCEPT aside)
    picks.py manifest <commit>         writes picks/adapters.tsv, the sums of the adapters' source at that commit

The picks were measured with the adapters of one commit (picks/adapters.tsv names it), so the database test builds that source.
"""

import hashlib
import json
import os
import pathlib
import subprocess
import sys

HERE = pathlib.Path(__file__).resolve().parent / "picks"
BAKEOFF = "research/752-core-bakeoff"
# what the database test builds of the library test's adapters: folders and files under BAKEOFF. newest-list is not of the library test
SOURCES = [f"adapters/{x}" for x in ("common", "faiss", "qdrant", "diskann3", "diskann3-store", "tiervec", "rust-shim", "check-cpu.sh")] + ["include/bakeoff.h", "src/ffi.rs"]
# built or written by a build, and documents
NOT_SOURCE = {"build", "target", "__pycache__"}
# path under BAKEOFF: why it may differ from the library test's
EXCEPT: dict[str, str] = {
    "adapters/diskann3/src/lib.rs": "builds from blocks of rows (bk_build_from, bk_build_tagged_from), no copy of all vectors at once",
    "adapters/diskann3-store/src/lib.rs": "builds from blocks of rows and takes the replay of an open in batches (bk_build_from, bk_add_batch)",
    "adapters/faiss/adapter.cpp": "builds from blocks of rows and adds in batches (bk_build_from, bk_build_tagged_from, bk_add_batch)",
    "adapters/qdrant/src/lib.rs": "loads from blocks of rows and adds in batches",
    "adapters/tiervec/src/lib.rs": "builds from blocks of rows (bk_build_from, bk_build_tagged_from)",
    "adapters/rust-shim/shim.rs": "exports bk_build_from, bk_build_tagged_from, and bk_add_batch for the Rust adapters",
    "include/bakeoff.h": "declares the three optional functions",
    "src/ffi.rs": "loads the three optional functions",
}
# engine: (file of the library test, row, threads)
PICKS = {
    "tiervec-own-grow": ("versions.tsv", "onegraph", 2),
    # a second tiervec commit, off until the library test's ranking gives it a place (SEGTWO_SHA of a kit)
    "tiervec-own-segtwo": ("versions.tsv", "segtwo", 2),
    "tiervec-common-segtwo": ("versions.tsv", "segtwo", 2),
    "tiervec-common-grow": ("versions.tsv", "onegraph", 2),
    "faiss": ("settings.tsv", "faiss-s12", 2),
    "qdrant": ("settings.tsv", "qdrant-s8", 1),
    "qdrant-own": ("settings.tsv", "qdrant-s8", 1),
    "diskann3": ("settings.tsv", "diskann3-s12", 2),
    "diskann3-own": ("settings.tsv", "diskann3-s12", 2),
    "diskann3-store": ("settings.tsv", "diskann3-s12", 2),
    "faiss-list": ("settings.tsv", "faiss-s12", 2),
    "diskann3-list": ("settings.tsv", "diskann3-s12", 2),
}
# not of the library test: the baseline without an index, and the reference
OTHERS = {"none": ("{}", 2), "vec1": ('{"index":"flat"}', 2)}
ORDER = ["none", "tiervec-own-grow", "tiervec-common-grow", "tiervec-own-segtwo", "tiervec-common-segtwo", "tiervec-own-vamana", "tiervec-common-vamana", "faiss", "qdrant", "diskann3", "diskann3-store", "faiss-list", "diskann3-list", "vec1"]
# the Vamana form (VAMANA_SHA of a kit), not of the library test: engines.tsv says "@vamana", the row of picks/vamana.tsv that VAMANA_SETTING
# (config.env) names
VAMANA = ("tiervec-own-vamana", "tiervec-common-vamana")
# the libraries' own ways of saving (qdrant-own, diskann3-own): a line of the engines.tsv beside this file and of the kit that compares them
OPTIONAL = ["qdrant-own", "diskann3-own"]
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
    if engine in VAMANA:
        return "@vamana", 2
    if engine in OTHERS:
        return OTHERS[engine]
    file, row, threads = PICKS[engine]
    return rows(file)[row], threads


def write(path):
    lines = [HEADER]
    folder = pathlib.Path(path).resolve().parent
    main_file = folder == HERE.parent or folder.name.endswith("-native")
    for engine in ORDER + (OPTIONAL if main_file else []):
        params, threads = expected(engine)
        if engine.endswith("-list"):
            params = f'{params.rstrip()[:-1]},"list_limit":{LIST_LIMIT}}}'
        lines.append(f"{engine}\t{params}\t{threads}\n")
    pathlib.Path(path).write_text("".join(lines))


def differences(path):
    seen, bad = [], []
    setting = os.environ.get("VAMANA_SETTING") or "v64a11"
    if setting not in rows("vamana.tsv"):
        bad.append(f"VAMANA_SETTING={setting}: not one of {', '.join(rows('vamana.tsv'))}")
    for line in pathlib.Path(path).read_text().splitlines():
        if not line or line.startswith("#"):
            continue
        engine, params, threads = line.split("\t")
        seen.append(engine)
        if engine not in ORDER + OPTIONAL:
            bad.append(f"{engine}: no pick for this name")
            continue
        want, want_threads = expected(engine)
        if engine in VAMANA:
            if params != want or int(threads) != want_threads:
                bad.append(f"{engine}: not {want} with {want_threads} threads")
            continue
        got = json.loads(params)
        if engine.endswith("-list") and got.pop("list_limit", None) != LIST_LIMIT:
            bad.append(f"{engine}: list_limit is not {LIST_LIMIT}")
        if got != json.loads(want):
            bad.append(f"{engine}: params {params}, the pick is {want}")
        if int(threads) != want_threads:
            bad.append(f"{engine}: {threads} threads, the pick has {want_threads}")
    bad += [f"{engine}: not there once" for engine in ORDER if seen.count(engine) != 1]
    bad += [f"{engine}: there more than once" for engine in OPTIONAL if seen.count(engine) > 1]
    return bad


def manifest(commit):
    repo = HERE.parents[2]

    def git(*args):
        return subprocess.run(["git", "-C", str(repo), *args], check=True, capture_output=True).stdout

    full = git("rev-parse", commit).decode().strip()
    names = git("ls-tree", "-r", "--name-only", full, "--", *(f"{BAKEOFF}/{s}" for s in SOURCES)).decode().split()
    lines = [f"# sha256 and path under {BAKEOFF} of the adapters' source at {full} (picks.py manifest)\n"]
    lines += [f"{hashlib.sha256(git('show', f'{full}:{n}')).hexdigest()}\t{n.removeprefix(BAKEOFF + '/')}\n" for n in names if not n.endswith(".md")]
    (HERE / "adapters.tsv").write_text("".join(lines))


def adapter_differences():
    root = HERE.parents[1] / "752-core-bakeoff"
    want = dict(line.split("\t")[::-1] for line in (HERE / "adapters.tsv").read_text().splitlines() if line and not line.startswith("#"))
    found = set()
    for source in SOURCES:
        top = root / source
        for f in [top] if top.is_file() else sorted(top.rglob("*")):
            name = f.relative_to(root)
            if f.is_file() and f.suffix != ".md" and not NOT_SOURCE & set(name.parts):
                found.add(name.as_posix())
    bad = []
    for name in sorted(found | set(want)):
        same = name in found and name in want and hashlib.sha256((root / name).read_bytes()).hexdigest() == want[name]
        if not same and name not in EXCEPT:
            bad.append(f"{name}: not the source that the library test measured")
    return bad


def main(argv):
    if len(argv) < 2 or argv[0] not in ("write", "check", "manifest"):
        sys.exit("picks.py write|check <engines.tsv>... | manifest <commit>")
    if argv[0] == "manifest":
        manifest(argv[1])
        return
    failed = False
    if argv[0] == "check":
        for x in adapter_differences():
            failed = True
            print(x, file=sys.stderr)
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
