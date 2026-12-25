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
    e = {
        "file": path.name,
        "kind": kind,
        "bytes": len(raw),
        "sha256": hashlib.sha256(raw).hexdigest(),
        "header_count": count,
        "header_dim": dim,
    }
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
    ids, scores, _ = derive_truth.derive(base, queries, 5, 3, "ip")
    assert ids.tolist() == [[3, 0, 2]]
    assert scores.tolist() == [[-2.0, -1.0, -1.0]]
    ids, _, _ = derive_truth.derive(base, queries, 3, 2, "ip")  # a prefix of 3 rows never sees rows 3 and 4
    assert ids.tolist() == [[0, 2]]
    ids, scores, _ = derive_truth.derive(base, queries, 5, 2, "l2")
    assert ids.tolist() == [[0, 2]] and scores.tolist() == [[0.0, 0.0]]
    out = tmp_path / "t"
    derive_truth.write_truth(out, ids, scores)
    t_ids, t_scores, nq, k = vectors.read_truth(out)
    assert (nq, k, list(t_ids)) == (1, 2, [0, 2])


def test_derive_truth_cutoff_ties_keep_the_lowest_ids():
    np = pytest.importorskip("numpy")
    import derive_truth  # noqa: E402

    base = np.ones((1010, 2), dtype=np.float32)
    base[:5] = [2, 1]
    queries = np.array([[1, 1]], dtype=np.float32)
    ids, _, _ = derive_truth.derive(base, queries, 1010, 8, "ip", block=100, qblock=1)
    assert ids.tolist() == [list(range(8))]
    ids, _, _ = derive_truth.derive(
        np.ones((600, 2), dtype=np.float32)[::-1].copy(), queries, 600, 4, "ip", block=50, qblock=1
    )
    assert ids.tolist() == [[0, 1, 2, 3]]


def test_derive_truth_float32_ties_do_not_hide_the_true_best():
    np = pytest.importorskip("numpy")
    import derive_truth  # noqa: E402

    # float32 products of 1e8 + 2, + 1 and + 3 collapse to the same value: only the exact rescoring sees row 300 is the best
    base = np.zeros((301, 2), dtype=np.float32)
    base[:100] = [1e8, 2]
    base[100:300] = [1e8, 1]
    base[300] = [1e8, 3]
    queries = np.array([[1, 1]], dtype=np.float32)
    ids, _, biggest = derive_truth.derive(base, queries, 301, 100, "ip", block=64, qblock=1)
    assert ids.tolist() == [[300] + list(range(99))]
    assert biggest >= 100


def test_derive_truth_small_prefix_has_no_placeholder_slots():
    np = pytest.importorskip("numpy")
    import derive_truth  # noqa: E402

    base = np.array([[2, 0], [1, 0]], dtype=np.float32)
    queries = np.array([[1, 0]], dtype=np.float32)
    ids, _, _ = derive_truth.derive(base, queries, 2, 2, "ip")
    assert ids.tolist() == [[0, 1]]
    ids, _, _ = derive_truth.derive(base[::-1].copy(), queries, 2, 2, "ip")
    assert ids.tolist() == [[1, 0]]
    with pytest.raises(ValueError):
        derive_truth.derive(base, queries, 2, 3, "ip")
    with pytest.raises(ValueError):
        derive_truth.derive(base, queries, 2, 0, "ip")


def test_derive_truth_check_exit_status(tmp_path):
    np = pytest.importorskip("numpy")
    import derive_truth  # noqa: E402

    base = np.array([[3, 0], [2, 0], [1, 0], [0, 1]], dtype=np.float32)
    q = np.array([[1, 0]], dtype=np.float32)
    (tmp_path / "base.bin").write_bytes(struct.pack("<II", 4, 2) + base.tobytes())
    (tmp_path / "q.bin").write_bytes(struct.pack("<II", 1, 2) + q.tobytes())
    args = [str(tmp_path / "base.bin"), str(tmp_path / "q.bin"), str(tmp_path / "out"), "--rows", "4", "--k", "2"]

    def truth(name, ids, scores):
        path = tmp_path / name
        derive_truth.write_truth(path, np.array([ids], dtype=np.uint32), np.array([scores], dtype=np.float32))
        return str(path)

    assert derive_truth.main(args + ["--check", truth("good", [0, 1], [-3, -2])]) == 0
    assert derive_truth.main(args + ["--check", truth("bad", [2, 3], [-1, 0])]) == 3
    assert derive_truth.main(args + ["--check", truth("nan", [0, 1], [np.nan, -2])]) == 3
    assert (
        derive_truth.main(args + ["--check", truth("swapped", [1, 0], [-3, -2])]) == 3
    )  # same set, but each id has the other's score
    assert (
        derive_truth.main(args + ["--check", truth("neartie", [1, 0], [-2, -3])]) == 0
    )  # order differs, scores per id agree
    assert derive_truth.main(args) == 0


def test_derive_truth_refuses_bad_shapes_and_aliases(tmp_path):
    np = pytest.importorskip("numpy")
    import derive_truth  # noqa: E402

    base = np.array([[3, 0], [2, 0], [1, 0], [0, 1]], dtype=np.float32)
    q = np.array([[1, 0], [0, 1]], dtype=np.float32)
    (tmp_path / "base.bin").write_bytes(struct.pack("<II", 4, 2) + base.tobytes())
    (tmp_path / "q.bin").write_bytes(struct.pack("<II", 2, 2) + q.tobytes())
    args = [str(tmp_path / "base.bin"), str(tmp_path / "q.bin"), str(tmp_path / "out"), "--rows", "4", "--k", "2"]
    short = tmp_path / "short"  # a one-query reference for two derived queries
    derive_truth.write_truth(short, np.array([[0, 1]], dtype=np.uint32), np.array([[-3, -2]], dtype=np.float32))
    assert derive_truth.main(args + ["--check", str(short)]) == 3
    wide = tmp_path / "wide"  # k=3 reference for k=2 answers
    derive_truth.write_truth(wide, np.zeros((2, 3), dtype=np.uint32), np.zeros((2, 3), dtype=np.float32))
    assert derive_truth.main(args + ["--check", str(wide)]) == 3
    with pytest.raises(SystemExit):  # the output is the reference
        derive_truth.main([*args[:2], str(short), *args[3:], "--check", str(short)])
    with pytest.raises(SystemExit):  # the output is the base file
        derive_truth.main([args[0], args[1], args[0], *args[3:]])
    (tmp_path / "trunc.bin").write_bytes(
        struct.pack("<II", 5000, 2) + q.tobytes()
    )  # a header of 5000 queries, 2 rows present
    with pytest.raises(SystemExit):
        derive_truth.main([args[0], str(tmp_path / "trunc.bin"), *args[2:]])


def test_a_derived_entry_is_rebuilt_and_verified(tmp_path, capsys):
    np = pytest.importorskip("numpy")
    import json

    import derive_truth  # noqa: E402

    base = np.array([[3, 0], [2, 0], [1, 0], [9, 9]], dtype=np.float32)  # row 3 is beyond the 3 rows of the source
    raw = struct.pack("<II", 4, 2) + base.tobytes()
    longer = tmp_path / "longer.bin"
    longer.write_bytes(raw)
    (tmp_path / "q.bin").write_bytes(struct.pack("<II", 1, 2) + np.array([1, 0], dtype=np.float32).tobytes())
    made = tmp_path / "made"
    derive_truth.main([str(longer), str(tmp_path / "q.bin"), str(made), "--rows", "3", "--k", "2"])
    nbytes = 8 + 3 * 2 * 4
    e = entry(made, kind="gt")
    e["source"] = {"bytes": nbytes, "sha256": hashlib.sha256(raw[:nbytes]).hexdigest()}
    manifest = tmp_path / "m.json"
    manifest.write_text(json.dumps({"entries": [], "derived": [e]}))
    args = [str(tmp_path), "made", "--manifest", str(manifest)]
    assert vectors.main(["verify", *args, "--source", str(longer)]) == 0

    changed = bytearray(raw)
    changed[9] ^= 1
    longer.write_bytes(bytes(changed))
    assert vectors.main(["verify", *args, "--source", str(longer)]) == 1
    assert "source sha256" in capsys.readouterr().out
    longer.write_bytes(raw[: nbytes - 8])
    assert vectors.main(["verify", *args, "--source", str(longer)]) == 1

    made.write_bytes(made.read_bytes()[:-4] + b"\0\0\0\0")
    assert vectors.main(["verify", *args]) == 1
    made.unlink()
    assert vectors.main(["verify", *args]) == 1
    assert vectors.main(["download", *args]) == 1
    everything = [str(tmp_path), "--manifest", str(manifest)]
    assert vectors.main(["verify", *everything]) == 0  # not named: no host serves it, so its absence is no difference
    assert vectors.main(["download", *everything]) == 0
    with pytest.raises(SystemExit):
        vectors.main(["verify", *everything, "--source", str(longer)])
    with pytest.raises(SystemExit):
        vectors.main(["verify", *args, "--source", str(longer), "--skip-missing"])


def test_the_derived_entry_of_the_manifest_agrees_with_its_sources():
    entries = {e["file"]: e for e in vectors.load_manifest()}
    (d,) = vectors.load_derived()
    src, query = d["source"], entries[d["query"]]
    one = entries["wiki-cohere-768/wikipedia_base_prefix1M.bin"]
    assert d["file"] not in entries and src["url"] == one["url"]
    assert src["bytes"] == 8 + src["rows"] * one["header_dim"] * 4 and src["range"] == [0, src["bytes"] - 1]
    assert d["header_count"] == query["header_count"] and d["bytes"] == 8 + 8 * d["header_count"] * d["header_dim"]
    text = " ".join(d["rebuild"])
    for part in (
        f"-r 0-{src['bytes'] - 1} ",
        f"--max-filesize {src['bytes']} ",
        src["url"],
        f"--rows {src['rows']} ",
        f"DIR/{d['file']}",
        d["tool"],
    ):
        assert part in text, part
