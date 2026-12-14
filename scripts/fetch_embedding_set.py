#!/usr/bin/env python3
# /// script
# requires-python = ">=3.10"
# dependencies = ["numpy>=1.26", "pyarrow>=15"]
# ///
"""Download one embedding set of research/562-sq8-outliers/manifest.json into a directory of parquet shards for scripts/prep_real_dataset.py.

    uv run --python 3.12 scripts/fetch_embedding_set.py SET OUT_DIR [--manifest FILE] [--rows N]

Every file is downloaded from its pinned revision and checked against the sha256 of the manifest before use. A parquet set is left as the shards it
has. An ndjson.gz set (one JSON object per line) is cut to its first ``--rows`` lines (default 101,000) and written as ``rows.parquet`` with one
column of float32 lists. The last line printed is the name of the column for ``prep_real_dataset.py --column``.
"""

from __future__ import annotations

import argparse
import gzip
import hashlib
import json
import sys
import time
import urllib.request
from pathlib import Path

import numpy as np
import pyarrow as pa
import pyarrow.parquet as pq


def log(msg: str) -> None:
    print(msg, file=sys.stderr, flush=True)


def download(url: str, dest: Path, sha256: str) -> None:
    for attempt in range(1, 4):
        try:
            h = hashlib.sha256()
            with urllib.request.urlopen(url, timeout=120) as r, open(dest, "wb") as f:
                while chunk := r.read(1 << 20):
                    f.write(chunk)
                    h.update(chunk)
            if h.hexdigest() != sha256:
                raise SystemExit(f"{dest.name}: sha256 {h.hexdigest()} is not the {sha256} of the manifest")
            log(f"{dest.name}: {dest.stat().st_size} bytes, sha256 {sha256} verified")
            return
        except OSError as e:
            log(f"attempt {attempt} for {url} failed: {e}")
            time.sleep(5 * attempt)
    raise SystemExit(f"could not download {url}")


def ndjson_to_parquet(src: Path, column: str, dim: int, rows: int, dest: Path) -> None:
    out = np.empty((rows, dim), dtype=np.float32)
    n = 0
    with gzip.open(src, "rt", encoding="utf-8") as f:
        for line in f:
            vec = json.loads(line)[column]
            if len(vec) != dim:
                raise SystemExit(f"line {n} has {len(vec)} values, the manifest says dimension {dim}")
            out[n] = vec
            n += 1
            if n == rows:
                break
    if n != rows:
        raise SystemExit(f"{src.name} has {n} lines, fewer than the {rows} asked for")
    arr = pa.FixedSizeListArray.from_arrays(pa.array(out.reshape(-1)), dim)
    pq.write_table(pa.table({column: arr}), dest)
    log(f"{dest.name}: {rows} rows of dimension {dim}")


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("name")
    ap.add_argument("out", type=Path)
    ap.add_argument("--manifest", type=Path, default=Path("research/562-sq8-outliers/manifest.json"))
    ap.add_argument("--rows", type=int, default=101000)
    args = ap.parse_args()
    manifest = json.loads(args.manifest.read_text())
    if args.name not in manifest["sets"]:
        raise SystemExit(f"no set {args.name!r}; the manifest has {sorted(manifest['sets'])}")
    s = manifest["sets"][args.name]
    args.out.mkdir(parents=True, exist_ok=True)
    for f in s["files"]:
        url = f"https://huggingface.co/datasets/{s['repo']}/resolve/{s['revision']}/{f['path']}"
        dest = args.out / Path(f["path"]).name
        download(url, dest, f["sha256"])
        if s["format"] == "ndjson.gz":
            ndjson_to_parquet(dest, s["column"], s["dim"], args.rows, args.out / "rows.parquet")
            dest.unlink()
    print(s["column"])


if __name__ == "__main__":
    main()
