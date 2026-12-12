"""Check the sources of the vector manifest (bench/vectors/manifest.json, tiervec#338) against the hosts, and the published answers against
an exact search (humemai/mmdbbench#342 reads the same files).

`vectors.py verify` checks a directory that already holds the files. This reads the hosts, so a file that was replaced there, a link that rotted
or a published answer that is wrong is seen before a gate figure rests on it. About 0.9 GB is downloaded (the two 100,000-row prefixes of the base
files, 307 and 614 MB, and the small files), never the 107 GB and 45 GB files they are cut from.

    uv run --no-project --with numpy python bench/vectors/verify_remote.py [--dir DIR]

1. every one of the 8 files: the host answers, the size it announces for the whole file is `remote_content_length`, the 8-byte header is the
   manifest's, and where the host sends a Content-MD5 and the manifest holds `host_md5`, they are equal (the HEAD request; a host that sends none
   is not asked for more);
2. what is downloaded is hashed against the manifest: a whole file against its `sha256`, a prefix of a base or query file (the first rows, a byte
   range) against the `checks` section of the manifest, whose hashes were taken from the files that `vectors.py verify` passed;
3. the exact answer: the first `queries` queries against the first `rows` base rows by brute force (float64), top `k`, compared with the first
   `k` answers of the published ground truth. A published id list may differ from ours only where the scores tie within `tolerance`, and the
   published scores must equal the ones recomputed within `tolerance`.

Exit status 0 when everything passed, 1 when anything failed (one line `FAIL <file>: <what>` and a GitHub annotation each), 2 on a usage error.
"""

import argparse
import base64
import hashlib
import json
import os
import re
import struct
import sys
import tempfile
import time
import urllib.error
import urllib.request
from pathlib import Path

HERE = Path(__file__).resolve().parent
MANIFEST = HERE / "manifest.json"
UA = "tiervec-vectors-verify (+https://github.com/humemai/tiervec)"
CHUNK = 1 << 20
WIDTH = {"query": 4, "base": 4, "gt": 8}


class Report:
    def __init__(self):
        self.failures = []
        self.checked = {}

    def fail(self, name, what):
        self.failures.append((name, what))
        print(f"FAIL {name}: {what}", flush=True)
        if os.environ.get("GITHUB_ACTIONS"):
            print(f"::error title=vector manifest::{name}: {what}".replace("\n", " "), flush=True)

    def ok(self, kind, n=1):
        self.checked[kind] = self.checked.get(kind, 0) + n

    def finish(self):
        rows = "\n".join(f"| {k} | {v} |" for k, v in sorted(self.checked.items()))
        text = f"### Vector manifest against its hosts\n\n| check | passed |\n|---|---:|\n{rows}\n\nFailures: {len(self.failures)}\n"
        for name, what in self.failures:
            text += f"- `{name}`: {what}\n"
        print(text)
        summary = os.environ.get("GITHUB_STEP_SUMMARY")
        if summary:
            with open(summary, "a", encoding="utf-8") as f:
                f.write(text + "\n")
        return 1 if self.failures else 0


def load(path=MANIFEST):
    return json.loads(Path(path).read_text())


def opener(url, method="GET", headers=None, tries=5, timeout=300):
    """Open a URL with a retry on a timeout, a reset, a 429 or a 5xx; any other HTTP error is the answer and is raised at once."""
    last = None
    for attempt in range(tries):
        req = urllib.request.Request(url, method=method, headers={"User-Agent": UA, **(headers or {})})
        try:
            return urllib.request.urlopen(req, timeout=timeout)
        except urllib.error.HTTPError as e:
            if e.code != 429 and e.code < 500:
                raise
            last = e
        except (urllib.error.URLError, TimeoutError, ConnectionError) as e:
            last = e
        time.sleep(min(60, 3 * 2**attempt))
    raise last


def probe(url):
    """(size the host announces for the whole file, the first 8 bytes, the Content-MD5 as hex or None)"""
    with opener(url, headers={"Range": "bytes=0-7"}) as r:
        head = r.read(8)
        m = re.fullmatch(r"bytes 0-\d+/(\d+)", r.headers.get("Content-Range", ""))
        total = (
            int(m.group(1))
            if m
            else (int(r.headers["Content-Length"]) if r.status == 200 and r.headers.get("Content-Length") else None)
        )
    md5 = None
    try:
        with opener(url, method="HEAD", tries=2) as r:
            raw = r.headers.get("Content-MD5")
            md5 = base64.b64decode(raw).hex() if raw else None
    except (urllib.error.HTTPError, urllib.error.URLError, TimeoutError, ConnectionError):
        pass
    return total, head, md5


def fetch(url, dest, last_byte=None):
    """Download the file (its bytes 0 to last_byte when given) to dest; return (bytes, sha256)."""
    sha, n = hashlib.sha256(), 0
    headers = {"Range": f"bytes=0-{last_byte}"} if last_byte is not None else None
    with opener(url, headers=headers) as r, open(dest, "wb") as out:
        if last_byte is not None and r.status != 206:
            raise RuntimeError(f"the host answered {r.status} to a range request, not 206")
        while True:
            b = r.read(CHUNK)
            if not b:
                break
            out.write(b)
            sha.update(b)
            n += len(b)
    return n, sha.hexdigest()


def check_headers(rep, e):
    name = e["file"]
    try:
        total, head, md5 = probe(e["url"])
    except urllib.error.HTTPError as err:
        return rep.fail(name, f"{e['url']} answers HTTP {err.code}")
    except Exception as err:  # noqa: BLE001 - any network failure is a finding for this file
        return rep.fail(name, f"{e['url']} could not be read ({type(err).__name__}: {err})")
    rep.ok("host answers")
    if total != e["remote_content_length"]:
        rep.fail(
            name, f"the host announces {total} bytes for the whole file, the manifest says {e['remote_content_length']}"
        )
    else:
        rep.ok("size of the whole file equals the manifest")
    if len(head) < 8 or struct.unpack("<II", head) != (e["header_count"], e["header_dim"]):
        rep.fail(
            name,
            f"the header says {struct.unpack('<II', head) if len(head) == 8 else head!r}, the manifest says {(e['header_count'], e['header_dim'])}",
        )
    else:
        rep.ok("header equals the manifest")
    if md5 is not None and e.get("host_md5"):
        if md5 != e["host_md5"]:
            rep.fail(name, f"the host sends Content-MD5 {md5}, the manifest has host_md5 {e['host_md5']}")
        else:
            rep.ok("host MD5 equals the manifest")
    if "prefix" in e and e["prefix"]["range"][1] + 1 != e["bytes"]:
        rep.fail(name, f"the range {e['prefix']['range']} is not {e['bytes']} bytes")


def pull(rep, e, nbytes, sha_want, workdir):
    """Download the first nbytes of the file (all of it when nbytes is its size), compare with sha_want; return the path or None."""
    dest = Path(workdir) / e["file"].replace("/", "__")
    whole = nbytes == e["bytes"] and "prefix" not in e
    try:
        n, sha = fetch(e["url"], dest, None if whole else nbytes - 1)
    except urllib.error.HTTPError as err:
        rep.fail(e["file"], f"{e['url']} answers HTTP {err.code}")
        return None
    except Exception as err:  # noqa: BLE001
        rep.fail(e["file"], f"the download failed ({type(err).__name__}: {err})")
        return None
    if n != nbytes:
        rep.fail(e["file"], f"downloaded {n} bytes, expected {nbytes}")
    elif sha != sha_want:
        rep.fail(e["file"], f"SHA-256 of the first {nbytes} bytes is {sha}, the manifest says {sha_want}")
    else:
        rep.ok("download hashed, SHA-256 equals the manifest")
        return dest
    return None


def compare_truth(queries, base, truth_ids, truth_scores, metric, k, tolerance):
    """Exact top-k of `queries` against `base` (float64) against the published answers; returns (problems, exact, tied, worst score difference).

    queries (q, d) and base (n, d) are float32 arrays; truth_ids (q, >= k) and truth_scores are the published ones, best first. The score is
    the negated inner product or the squared L2 distance, smaller is better, as in the published files."""
    import numpy as np

    q = queries.astype(np.float64)
    nq, n = len(q), len(base)
    scores = np.empty((nq, n))
    for start in range(0, n, 10_000):
        b = base[start : start + 10_000].astype(np.float64)
        if metric == "negative_inner_product":
            scores[:, start : start + len(b)] = -(q @ b.T)
        elif metric == "squared_l2":
            scores[:, start : start + len(b)] = (q * q).sum(1)[:, None] - 2 * (q @ b.T) + (b * b).sum(1)[None, :]
        else:
            raise ValueError(f"unknown metric {metric}")
    problems, exact, tied, worst = [], 0, 0, 0.0
    for i in range(nq):
        row = scores[i]
        ids = truth_ids[i, :k].astype(np.int64)
        if ids.max() >= n:
            problems.append(f"query {i}: answer id {int(ids.max())} is not in the first {n} rows")
            continue
        diff = float(np.abs(row[ids] - truth_scores[i, :k]).max())
        worst = max(worst, diff)
        if diff > tolerance:
            problems.append(
                f"query {i}: the published scores differ from the recomputed ones by {diff:.3g} (tolerance {tolerance})"
            )
            continue
        if np.any(np.diff(truth_scores[i, :k]) < -tolerance):
            problems.append(f"query {i}: the published scores are not best first")
            continue
        kth = float(truth_scores[i, k - 1])
        inside = set(ids.tolist())
        missed = [j for j in np.flatnonzero(row < kth - tolerance).tolist() if j not in inside]
        if missed:
            problems.append(
                f"query {i}: {len(missed)} row(s) score better than the published {k}th answer, for example row {missed[0]} ({row[missed[0]]:.6g} < {kth:.6g})"
            )
        elif set(np.argsort(row, kind="stable")[:k].tolist()) == inside:
            exact += 1
        else:
            tied += 1
    return problems, exact, tied, worst


def run(rep, manifest, workdir):
    import numpy as np

    entries = {e["file"]: e for e in manifest["entries"]}
    for e in manifest["entries"]:
        check_headers(rep, e)
    for c in manifest["checks"]:
        paths = {}
        for role in ("base", "query", "truth"):
            e = entries[c[role]]
            pin = c["pins"].get(c[role])
            nbytes, sha = (pin["bytes"], pin["sha256"]) if pin else (e["bytes"], e["sha256"])
            paths[role] = pull(rep, e, nbytes, sha, workdir)
        if not all(paths.values()):
            continue
        dim = entries[c["base"]]["header_dim"]
        rows, nq, k = c["rows"], c["query_count"], c["k"]
        base = np.fromfile(paths["base"], dtype="<f4", count=rows * dim, offset=8).reshape(rows, dim)
        queries = np.fromfile(paths["query"], dtype="<f4", count=nq * dim, offset=8).reshape(nq, dim)
        tq, tk = struct.unpack("<II", Path(paths["truth"]).read_bytes()[:8])
        ids = np.fromfile(paths["truth"], dtype="<u4", count=nq * tk, offset=8).reshape(nq, tk)
        scores = np.fromfile(paths["truth"], dtype="<f4", count=nq * tk, offset=8 + 4 * tq * tk).reshape(nq, tk)
        problems, exact, tied, worst = compare_truth(queries, base, ids, scores, c["metric"], k, c["tolerance"])
        label = f"{c['truth']} ({c['metric']})"
        for p in problems:
            rep.fail(c["truth"], p)
        if not problems:
            rep.ok(f"exact top-{k} of {nq} queries over {rows} rows equals the published answers")
        print(
            f"{label}: {nq} queries x {rows} rows, top {k}: {exact} identical, {tied} tied within {c['tolerance']}, "
            f"{len(problems)} wrong; largest score difference {worst:.3g}",
            flush=True,
        )


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--dir", type=Path, help="where to download (default: a temporary directory, removed at the end)")
    ap.add_argument("--manifest", type=Path, default=MANIFEST)
    a = ap.parse_args(argv)
    rep = Report()
    manifest = load(a.manifest)
    t = time.time()
    if a.dir:
        a.dir.mkdir(parents=True, exist_ok=True)
        run(rep, manifest, a.dir)
    else:
        with tempfile.TemporaryDirectory() as d:
            run(rep, manifest, d)
    print(f"took {time.time() - t:.0f} s", flush=True)
    return rep.finish()


if __name__ == "__main__":
    sys.exit(main())
