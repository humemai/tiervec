"""The shared vector manifest of the release gates (tiervec#321, #338): read, verify, and download the files that the gates and the
benchmark of humemai/mmdbbench read.

    uv run python bench/vectors/vectors.py info DIR
    uv run python bench/vectors/vectors.py verify DIR [--skip-missing]
    uv run python bench/vectors/vectors.py download DIR [FILE ...]
    uv run python bench/vectors/vectors.py verify DIR DERIVED_FILE --source BASE

DIR holds the files of manifest.json at their `file` paths. `verify` checks the size and the sha256 of every file (and the md5 of the host,
where the host sent one) and exits 1 on any difference. `download` fetches the files that are missing, a byte range for a prefix, checks them,
and only then moves them into place.

The `derived` section of the manifest holds files of our own that no host serves (tiervec#338). `download` cannot fetch one: its `rebuild` commands
make it. `verify` checks a derived file that is there; an absent one is a difference only when it is named. `--source BASE` also hashes the rows
that the file was derived from: the first `source.bytes` bytes of BASE, which may be a longer prefix of the same base file.

A prefix file is stored as it was served: its header still holds the row count of the whole file, so
`rows_in_file` takes the count from the file size, as a loader has to.

The files are `.fbin` (uint32 rows, uint32 dim, then rows x dim float32, little endian) or ground truth (uint32 queries, uint32 k, then queries x k
uint32 ids best first, then queries x k float32 scores). Standard library only.
"""

import argparse
import hashlib
import json
import struct
import sys
import urllib.request
from array import array
from pathlib import Path

MANIFEST = Path(__file__).with_name("manifest.json")
CHUNK = 1 << 20


def load_manifest(path=MANIFEST):
    return json.loads(Path(path).read_text())["entries"]


def load_derived(path=MANIFEST):
    return json.loads(Path(path).read_text()).get("derived", [])


def header(path):
    """(count, dim) as the first 8 bytes of the file say it"""
    with open(path, "rb") as f:
        return struct.unpack("<II", f.read(8))


def rows_in_file(path):
    """The rows a base or query file holds, from its size (a prefix keeps the count of the whole file in its header); the answers of a ground
    truth file are its header count of queries."""
    count, dim = header(path)
    size = Path(path).stat().st_size
    if size == 8 + count * dim * 4:
        return count
    whole, rest = divmod(size - 8, dim * 4)
    if rest:
        raise ValueError(f"{path}: {size} bytes are not a whole number of rows of {dim} float32")
    return whole


def read_rows(path, start, count):
    """float32 rows [start, start + count) of a .fbin file as (array('f'), dim); the count is taken from the file size"""
    have, dim = rows_in_file(path), header(path)[1]
    if start < 0 or start + count > have:
        raise ValueError(f"{path}: rows {start} to {start + count} asked, {have} in the file")
    out = array("f")
    with open(path, "rb") as f:
        f.seek(8 + start * dim * 4)
        out.frombytes(f.read(count * dim * 4))
    if sys.byteorder == "big":
        out.byteswap()
    return out, dim


def read_truth(path):
    """(ids, scores, queries, k) of a ground truth file; ids and scores are flat arrays of queries x k"""
    queries, k = header(path)
    size = Path(path).stat().st_size
    if size != 8 + 8 * queries * k:
        raise ValueError(
            f"{path}: {queries} queries x {k} answers need {8 + 8 * queries * k} bytes, the file has {size}"
        )
    ids, scores = array("I"), array("f")
    with open(path, "rb") as f:
        f.seek(8)
        ids.frombytes(f.read(4 * queries * k))
        scores.frombytes(f.read(4 * queries * k))
    if sys.byteorder == "big":
        ids.byteswap()
        scores.byteswap()
    return ids, scores, queries, k


def digest(path, name, limit=None):
    """of the whole file, or of its first `limit` bytes"""
    h = hashlib.new(name)
    left = float("inf") if limit is None else limit
    with open(path, "rb") as f:
        while left and (block := f.read(min(CHUNK, left))):
            h.update(block)
            left -= len(block)
    return h.hexdigest()


def check_source(path, source):
    """the differences between the first `source["bytes"]` bytes of the file and the rows that a derived file was made from"""
    size = Path(path).stat().st_size
    if size < source["bytes"]:
        return [f"source has {size} bytes, needs {source['bytes']}"]
    if digest(path, "sha256", source["bytes"]) != source["sha256"]:
        return [f"source sha256 of the first {source['bytes']} bytes differs"]
    return []


def check(path, entry):
    """the list of differences between the file and its manifest entry; empty when it matches"""
    problems = []
    size = Path(path).stat().st_size
    if size != entry["bytes"]:
        return [f"size {size}, manifest {entry['bytes']}"]
    if digest(path, "sha256") != entry["sha256"]:
        problems.append("sha256 differs")
    if entry.get("host_md5") and "prefix" not in entry and digest(path, "md5") != entry["host_md5"]:
        problems.append("md5 differs from the host's")
    if header(path) != (entry["header_count"], entry["header_dim"]):
        problems.append(f"header {header(path)}, manifest {(entry['header_count'], entry['header_dim'])}")
    if "prefix" in entry and entry["kind"] == "base" and rows_in_file(path) != entry["prefix"]["rows"]:
        problems.append(f"{rows_in_file(path)} rows in the file, manifest {entry['prefix']['rows']}")
    return problems


def fetch(entry, target):
    request = urllib.request.Request(entry["url"])
    if "prefix" in entry:
        first, last = entry["prefix"]["range"]
        request.add_header("Range", f"bytes={first}-{last}")
    part = target.with_name(target.name + ".part")
    target.parent.mkdir(parents=True, exist_ok=True)
    with urllib.request.urlopen(request) as response, open(part, "wb") as out:
        if "prefix" in entry and response.status != 206:
            raise RuntimeError(f"{entry['url']} answered {response.status} to a range request, not 206")
        while block := response.read(CHUNK):
            out.write(block)
    problems = check(part, entry)
    if problems:
        part.unlink()
        raise RuntimeError(f"{entry['file']}: " + "; ".join(problems))
    part.replace(target)


def main(argv=None):
    p = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    p.add_argument("command", choices=["info", "verify", "download"])
    p.add_argument("dir", type=Path)
    p.add_argument("files", nargs="*", help="only these manifest files")
    p.add_argument("--skip-missing", action="store_true", help="verify: a missing file is not a difference")
    p.add_argument("--manifest", type=Path, default=MANIFEST)
    p.add_argument(
        "--source", type=Path, help="verify one derived file: also hash the rows it was derived from, in this file"
    )
    a = p.parse_args(argv)
    derived = load_derived(a.manifest)
    ours = {e["file"] for e in derived}
    entries = load_manifest(a.manifest) + derived
    if a.source and (a.command != "verify" or len(a.files) != 1 or a.files[0] not in ours):
        p.error("--source goes with `verify` and exactly one derived file")
    if a.source and a.skip_missing:
        p.error("--source with --skip-missing could pass without reading the source")
    if a.source and not a.source.is_file():
        p.error(f"--source {a.source} is not a file")
    if a.files:
        unknown = set(a.files) - {e["file"] for e in entries}
        if unknown:
            p.error(f"not in the manifest: {sorted(unknown)}")
        entries = [e for e in entries if e["file"] in a.files]
    failed = 0
    for e in entries:
        path = a.dir / e["file"]
        if e["file"] in ours and not path.exists() and (e["file"] not in a.files or a.command == "download"):
            print(f"absent   {e['file']} (derived, no host serves it: see `rebuild` in the manifest)")
            failed += e["file"] in a.files
            continue
        if a.command == "download" and not path.exists():
            fetch(e, path)
            print(f"downloaded {e['file']}")
        if not path.exists():
            if a.command == "verify" and a.skip_missing:
                print(f"skipped  {e['file']} (missing)")
                continue
            print(f"MISSING  {e['file']}")
            failed += 1
        elif a.command == "info":
            print(
                f"{e['file']}\t{e['kind']}\t{path.stat().st_size} bytes\theader {header(path)}\t"
                + (f"{rows_in_file(path)} rows" if e["kind"] != "gt" else f"{header(path)[0]} queries")
            )
        else:
            problems = check(path, e)
            if a.source:
                problems += check_source(a.source, e["source"])
            print(
                ("DIFFERS  " if problems else "ok       ")
                + e["file"]
                + ("  " + "; ".join(problems) if problems else "")
            )
            failed += bool(problems)
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
