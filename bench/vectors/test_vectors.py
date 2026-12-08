"""Tests of vectors.py on small forged files: uv run --with pytest pytest bench/vectors"""
import hashlib
import struct
import sys
from array import array
from pathlib import Path

import pytest

sys.path.insert(0, str(Path(__file__).parent))
import vectors  # noqa: E402


def fbin(path, header_count, dim, rows):
    data = array("f", [float(i) for i in range(rows * dim)])
    path.write_bytes(struct.pack("<II", header_count, dim) + data.tobytes())
    return path


def entry(path, kind="base", prefix_rows=None):
    raw = path.read_bytes()
    count, dim = struct.unpack("<II", raw[:8])
    e = {"file": path.name, "kind": kind, "bytes": len(raw), "sha256": hashlib.sha256(raw).hexdigest(), "header_count": count, "header_dim": dim}
    if prefix_rows:
        e["prefix"] = {"rows": prefix_rows, "range": [0, len(raw) - 1]}
    return e


def test_prefix_takes_its_count_from_the_file_size(tmp_path):
    p = fbin(tmp_path / "base.bin", 35_000_000, 4, 10)
    assert vectors.header(p) == (35_000_000, 4)
    assert vectors.rows_in_file(p) == 10
    rows, dim = vectors.read_rows(p, 8, 2)
    assert dim == 4 and list(rows[:4]) == [32.0, 33.0, 34.0, 35.0]
    with pytest.raises(ValueError):
        vectors.read_rows(p, 9, 2)


def test_a_truncated_row_is_refused(tmp_path):
    p = fbin(tmp_path / "base.bin", 10, 4, 10)
    p.write_bytes(p.read_bytes()[:-2])
    with pytest.raises(ValueError):
        vectors.rows_in_file(p)


def test_check_sees_a_changed_byte_and_a_wrong_size(tmp_path):
    p = fbin(tmp_path / "base.bin", 35_000_000, 4, 10)
    e = entry(p, prefix_rows=10)
    assert vectors.check(p, e) == []
    raw = bytearray(p.read_bytes())
    raw[20] ^= 1
    p.write_bytes(bytes(raw))
    assert vectors.check(p, e) == ["sha256 differs"]
    p.write_bytes(bytes(raw) + b"\0")
    assert vectors.check(p, e)[0].startswith("size ")


def test_truth_file(tmp_path):
    ids, scores = array("I", [3, 1, 2, 0]), array("f", [-9.0, -8.0, -7.0, -6.0])
    p = tmp_path / "gt.bin"
    p.write_bytes(struct.pack("<II", 2, 2) + ids.tobytes() + scores.tobytes())
    got_ids, got_scores, queries, k = vectors.read_truth(p)
    assert (queries, k) == (2, 2) and list(got_ids) == [3, 1, 2, 0] and list(got_scores) == [-9.0, -8.0, -7.0, -6.0]
    p.write_bytes(p.read_bytes()[:-4])
    with pytest.raises(ValueError):
        vectors.read_truth(p)


def test_verify_exit_codes(tmp_path, capsys):
    import json
    p = fbin(tmp_path / "base.bin", 10, 4, 10)
    manifest = tmp_path / "m.json"
    manifest.write_text(json.dumps({"entries": [entry(p)]}))
    assert vectors.main(["verify", str(tmp_path), "--manifest", str(manifest)]) == 0
    p.write_bytes(p.read_bytes()[:-4] + b"\0\0\0\0")
    assert vectors.main(["verify", str(tmp_path), "--manifest", str(manifest)]) == 1
    p.unlink()
    assert vectors.main(["verify", str(tmp_path), "--manifest", str(manifest)]) == 1
    assert vectors.main(["verify", str(tmp_path), "--manifest", str(manifest), "--skip-missing"]) == 0


def test_derive_truth_breaks_ties_by_lowest_id(tmp_path):
    np = pytest.importorskip("numpy")
    import derive_truth  # noqa: E402
    base = np.array([[1, 0], [0, 1], [1, 0], [2, 0], [1, 0]], dtype=np.float32)  # rows 0, 2, 4 tie
    queries = np.array([[1, 0]], dtype=np.float32)
    ids, scores, gap = derive_truth.derive(base, queries, 5, 3, "ip", 2)
    assert ids.tolist() == [[3, 0, 2]]
    assert scores.tolist() == [[-2.0, -1.0, -1.0]]
    ids, _, _ = derive_truth.derive(base, queries, 3, 2, "ip", 1)  # a prefix of 3 rows never sees rows 3 and 4
    assert ids.tolist() == [[0, 2]]
    ids, scores, _ = derive_truth.derive(base, queries, 5, 2, "l2", 3)
    assert ids.tolist() == [[0, 2]] and scores.tolist() == [[0.0, 0.0]]
    out = tmp_path / "t"
    derive_truth.write_truth(out, ids, scores)
    t_ids, t_scores, nq, k = vectors.read_truth(out)
    assert (nq, k, list(t_ids)) == (1, 2, [0, 2])


def test_derive_truth_cutoff_ties_keep_the_lowest_ids():
    np = pytest.importorskip("numpy")
    import derive_truth  # noqa: E402
    # 1,000 rows tie at the cutoff, far more than the 3 spare slots: the answer must still be the lowest ids, across several blocks
    base = np.ones((1010, 2), dtype=np.float32)
    base[:5] = [2, 1]  # the five best
    base[5:] = [1, 1]
    queries = np.array([[1, 1]], dtype=np.float32)
    ids, _, _ = derive_truth.derive(base, queries, 1010, 8, "ip", 3, block=100, qblock=1)
    assert ids.tolist() == [list(range(8))]
    # the ties sit later in the file than the block that first filled the pool
    base = np.ones((600, 2), dtype=np.float32)
    ids, _, _ = derive_truth.derive(base[::-1].copy(), queries, 600, 4, "ip", 2, block=50, qblock=1)
    assert ids.tolist() == [[0, 1, 2, 3]]


def test_derive_truth_small_prefix_has_no_placeholder_slots():
    np = pytest.importorskip("numpy")
    import derive_truth  # noqa: E402
    base = np.array([[2, 0], [1, 0]], dtype=np.float32)
    queries = np.array([[1, 0]], dtype=np.float32)
    ids, _, _ = derive_truth.derive(base, queries, 2, 2, "ip", 200)
    assert ids.tolist() == [[0, 1]]
    ids, _, _ = derive_truth.derive(base[::-1].copy(), queries, 2, 2, "ip", 200)
    assert ids.tolist() == [[1, 0]]
    with pytest.raises(ValueError):
        derive_truth.derive(base, queries, 2, 3, "ip", 200)
    with pytest.raises(ValueError):
        derive_truth.derive(base, queries, 2, 0, "ip", 200)


def test_derive_truth_check_exit_status(tmp_path):
    np = pytest.importorskip("numpy")
    import derive_truth  # noqa: E402
    base = np.array([[3, 0], [2, 0], [1, 0], [0, 1]], dtype=np.float32)
    q = np.array([[1, 0]], dtype=np.float32)
    (tmp_path / "base.bin").write_bytes(struct.pack("<II", 4, 2) + base.tobytes())
    (tmp_path / "q.bin").write_bytes(struct.pack("<II", 1, 2) + q.tobytes())
    good = tmp_path / "good"
    derive_truth.write_truth(good, np.array([[0, 1]], dtype=np.uint32), np.array([[-3, -2]], dtype=np.float32))
    bad = tmp_path / "bad"
    derive_truth.write_truth(bad, np.array([[2, 3]], dtype=np.uint32), np.array([[-1, 0]], dtype=np.float32))
    args = [str(tmp_path / "base.bin"), str(tmp_path / "q.bin"), str(tmp_path / "out"), "--rows", "4", "--k", "2", "--margin", "1"]
    assert derive_truth.main(args + ["--check", str(good)]) == 0
    assert derive_truth.main(args + ["--check", str(bad)]) == 3
    nan = tmp_path / "nan"
    derive_truth.write_truth(nan, np.array([[0, 1]], dtype=np.uint32), np.array([[np.nan, -2]], dtype=np.float32))
    assert derive_truth.main(args + ["--check", str(nan)]) == 3
    assert derive_truth.main(args) == 0
