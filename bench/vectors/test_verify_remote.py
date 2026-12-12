"""Tests of verify_remote.py with a local HTTP server and forged answers: uv run --with pytest --with numpy pytest bench/vectors"""

import hashlib
import http.server
import struct
import sys
import threading
from pathlib import Path

import numpy as np
import pytest

sys.path.insert(0, str(Path(__file__).parent))
import verify_remote as R  # noqa: E402

VEC = struct.pack("<II", 3, 2) + b"\x00" * 24  # a 3 x 2 float32 file of 32 bytes


class Handler(http.server.BaseHTTPRequestHandler):
    files = {"/vec.bin": VEC}

    def log_message(self, *a):
        pass

    def do_GET(self):
        body = self.files.get(self.path)
        if body is None:
            self.send_error(404)
            return
        rng = self.headers.get("Range")
        if rng:
            a, b = rng.removeprefix("bytes=").split("-")
            a, b = int(a), min(int(b), len(body) - 1)
            part = body[a : b + 1]
            self.send_response(206)
            self.send_header("Content-Range", f"bytes {a}-{b}/{len(body)}")
        else:
            part = body
            self.send_response(200)
        self.send_header("Content-Length", str(len(part)))
        self.end_headers()
        self.wfile.write(part)

    def do_HEAD(self):
        self.send_error(403)


@pytest.fixture(scope="module")
def base_url():
    srv = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    yield f"http://127.0.0.1:{srv.server_address[1]}"
    srv.shutdown()


def entry(root, **kw):
    e = {
        "file": "d/vec.bin",
        "url": root + "/vec.bin",
        "bytes": len(VEC),
        "sha256": hashlib.sha256(VEC).hexdigest(),
        "remote_content_length": len(VEC),
        "header_count": 3,
        "header_dim": 2,
    }
    e.update(kw)
    return e


def test_a_matching_entry_passes_and_a_changed_one_names_the_file(base_url, tmp_path):
    rep = R.Report()
    R.check_headers(rep, entry(base_url))
    assert rep.failures == []
    for change in ({"remote_content_length": 99}, {"header_count": 4}, {"url": base_url + "/gone.bin"}):
        rep = R.Report()
        R.check_headers(rep, entry(base_url, **change))
        assert [n for n, _ in rep.failures] == ["d/vec.bin"], change


def test_a_downloaded_prefix_is_hashed_and_a_replaced_file_fails(base_url, tmp_path):
    rep = R.Report()
    assert R.pull(rep, entry(base_url), len(VEC), hashlib.sha256(VEC).hexdigest(), tmp_path)
    assert rep.failures == []
    prefix = entry(base_url, prefix={"rows": 1, "range": [0, 15]})
    assert R.pull(rep, prefix, 16, hashlib.sha256(VEC[:16]).hexdigest(), tmp_path)
    assert rep.failures == []
    assert R.pull(rep, prefix, 16, "0" * 64, tmp_path) is None
    assert rep.failures[0][0] == "d/vec.bin" and "SHA-256" in rep.failures[0][1]


def forged(metric, n=300, d=8, q=4, k=5, seed=1):
    rng = np.random.default_rng(seed)
    base = rng.standard_normal((n, d)).astype(np.float32)
    queries = rng.standard_normal((q, d)).astype(np.float32)
    b, qq = base.astype(np.float64), queries.astype(np.float64)
    s = -(qq @ b.T) if metric == "negative_inner_product" else ((qq[:, None, :] - b[None]) ** 2).sum(2)
    ids = np.argsort(s, axis=1, kind="stable")[:, : k + 3].astype(np.uint32)
    scores = np.take_along_axis(s, ids.astype(np.int64), axis=1).astype(np.float32)
    return queries, base, ids, scores


@pytest.mark.parametrize("metric", ["negative_inner_product", "squared_l2"])
def test_published_answers_equal_to_the_exact_search_pass(metric):
    queries, base, ids, scores = forged(metric)
    problems, exact, tied, worst = R.compare_truth(queries, base, ids, scores, metric, 5, 1e-3)
    assert (problems, exact, tied) == ([], 4, 0) and worst < 1e-3


@pytest.mark.parametrize("metric", ["negative_inner_product", "squared_l2"])
def test_a_wrong_answer_id_is_named(metric):
    queries, base, ids, scores = forged(metric)
    ids = ids.copy()
    ids[2, 0] = ids[2, 7]  # the best row is replaced by the 8th best, the scores stay
    problems, _, _, _ = R.compare_truth(queries, base, ids, scores, metric, 5, 1e-3)
    assert problems and all(p.startswith("query 2:") for p in problems)


def test_a_tie_is_not_a_wrong_answer():
    queries, base, ids, _ = forged("squared_l2")
    best = int(ids[0, 0])
    twin = (best + 1) % len(base)
    base[twin] = base[best]  # two rows with the same score for query 0
    q64, b64 = queries.astype(np.float64), base.astype(np.float64)
    s = ((q64[:, None, :] - b64[None]) ** 2).sum(2)
    ids = np.argsort(s, axis=1, kind="stable")[:, :1].astype(np.uint32)
    scores = np.take_along_axis(s, ids.astype(np.int64), axis=1).astype(np.float32)
    assert int(ids[0, 0]) == min(best, twin)
    ids[0, 0] = max(best, twin)  # the published answer names the other row of the tie
    problems, exact, tied, _ = R.compare_truth(queries, base, ids, scores, "squared_l2", 1, 1e-3)
    assert problems == [] and (exact, tied) == (3, 1)


def test_wrong_published_scores_are_named():
    queries, base, ids, scores = forged("negative_inner_product")
    scores = scores.copy()
    scores[1, 3] += 0.5
    problems, _, _, _ = R.compare_truth(queries, base, ids, scores, "negative_inner_product", 5, 1e-3)
    assert any(p.startswith("query 1:") and "published scores differ" in p for p in problems)


def test_the_manifest_checks_name_files_of_the_manifest_and_nothing_secret():
    raw = (Path(__file__).parent / "manifest.json").read_text()
    m = R.load()
    files = {e["file"] for e in m["entries"]}
    for c in m["checks"]:
        assert {c["base"], c["query"], c["truth"]} <= files
        assert set(c["pins"]) <= {c["base"], c["query"]}
        assert c["metric"] in ("negative_inner_product", "squared_l2")
        for pin in c["pins"].values():
            assert len(pin["sha256"]) == 64 and pin["bytes"] > 8
    assert "token" not in raw.lower() and "/home/" not in raw
