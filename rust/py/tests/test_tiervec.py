"""Tests of the Python binding: the API, the errors, and a golden directory that the Java build wrote."""

import array
import math
import shutil
import struct
from pathlib import Path

import pytest

import tiervec
from tiervec import ClosedError, FlatIndex, IvfIndex, LockedError, TieredIndex, TiervecError

CONFORMANCE = Path(__file__).resolve().parents[3] / "conformance" / "cases"
MASK = (1 << 64) - 1


def mix(z):
    z = (z + 0x9E3779B97F4A7C15) & MASK
    z = ((z ^ (z >> 30)) * 0xBF58476D1CE4E5B9) & MASK
    z = ((z ^ (z >> 27)) * 0x94D049BB133111EB) & MASK
    return z ^ (z >> 31)


def vec(seed, ident, dim):
    """The vector of the conformance set: a pure function of a seed and an id (docs/CONFORMANCE.md)."""
    x = ((seed << 32) + ident) & MASK
    out = []
    for _ in range(dim):
        x = mix(x)
        out.append(((x >> 40) - (1 << 23)) / (1 << 23))
    return out


def bits(f):
    return struct.unpack("<I", struct.pack("<f", f))[0]


def test_flat_exact_scan_filter_delete_replace():
    flat = FlatIndex(4, "l2")
    for i in range(200):
        flat.add(i, vec(1, i, 4))
    assert len(flat) == 200 and flat.dim == 4 and flat.metric == "l2"
    q = vec(1, 42, 4)
    hits = flat.search(q, 5)
    assert hits[0] == (42, 0.0)
    assert [h[0] for h in flat.search(q, 5, filter=lambda i: i % 2 == 0)] == [
        h[0] for h in flat.search(q, 200) if h[0] % 2 == 0
    ][:5]
    assert flat.delete(42) is True and flat.delete(42) is False
    assert 42 not in [h[0] for h in flat.search(q, 5)]
    flat.add(7, [9.0, 9.0, 9.0, 9.0])
    assert len(flat) == 199
    assert flat.search([9.0, 9.0, 9.0, 9.0], 1)[0][0] == 7


def test_vectors_may_be_buffers_or_sequences():
    flat = FlatIndex(3, "dot")
    flat.add(1, [1.0, 0.0, 0.0])
    flat.add(2, array.array("f", [0.0, 1.0, 0.0]))
    flat.add(3, (0.0, 0.0, 1.0))
    assert flat.search(array.array("f", [0.0, 2.0, 0.0]), 1) == [(2, 2.0)]
    with pytest.raises(ValueError):
        flat.add(4, [1.0, 2.0])


def test_arguments_and_errors():
    with pytest.raises(ValueError, match="metric"):
        FlatIndex(3, "manhattan")
    with pytest.raises(ValueError):
        FlatIndex(0)
    with pytest.raises(OSError):
        FlatIndex.load("no-such-file.flat")
    assert issubclass(ClosedError, TiervecError) and issubclass(LockedError, TiervecError)


def test_a_filter_that_raises_raises_in_the_search():
    flat = FlatIndex(2, "l2")
    flat.add(1, [0.0, 0.0])

    def boom(_):
        raise KeyError("no")

    with pytest.raises(KeyError):
        flat.search([0.0, 0.0], 1, filter=boom)


@pytest.mark.parametrize("quant", ["none", "sq8", "binary"])
def test_flat_save_load(tmp_path, quant):
    flat = FlatIndex(16, "cosine", quant=quant)
    for i in range(700):
        flat.add(i, vec(2, i, 16))
    path = tmp_path / "a.flat"
    flat.save(path)
    back = FlatIndex.load(path)
    assert len(back) == 700
    q = vec(3, 0, 16)
    assert back.search(q, 10) == flat.search(q, 10)
    data = bytearray(path.read_bytes())
    data[-1] ^= 1
    path.write_bytes(bytes(data))
    with pytest.raises(TiervecError):
        FlatIndex.load(path)


def test_ivf_trains_itself_and_finds_a_vector():
    ivf = IvfIndex(8, "cosine", train_at=300, seed=7)
    for i in range(600):
        ivf.add(i, vec(1, i, 8))
    assert len(ivf) == 600 and ivf.nlist > 0
    hits = ivf.search(vec(1, 5, 8), 3, nprobe=ivf.nlist)
    assert hits[0][0] == 5
    assert ivf.delete(5)
    assert 5 not in [h[0] for h in ivf.search(vec(1, 5, 8), 3, nprobe=ivf.nlist)]
    ivf.retrain()
    ivf.compact()
    assert len(ivf) == 599


def test_tier_seal_checkpoint_close_open(tmp_path):
    with TieredIndex.create(8, "dot", {"graph.efSearch": "64"}) as tier:
        for i in range(500):
            tier.add(i, vec(1, i, 8))
        assert tier.seal_now() is True and tier.segment_count == 1 and len(tier) == 500
        assert tier.delete(3) is True
        hits = tier.search(vec(1, 9, 8), 5)
        assert len(hits) == 5 and all(h[0] != 3 for h in hits)
        assert len(tier.search(vec(1, 9, 8), 5, filter=lambda i: i < 100)) == 5
        tier.checkpoint(tmp_path / "index")
    with pytest.raises(ClosedError):
        tier.add(1, vec(1, 1, 8))
    reopened = TieredIndex.open(tmp_path / "index")
    assert len(reopened) == 499
    with pytest.raises(LockedError):
        TieredIndex.open(tmp_path / "index")
    reopened.close()
    with pytest.raises(ValueError):
        TieredIndex.create(8, "l2", {"nonsense": "1"})


def case_lines(name):
    return [line.split("\t") for line in (CONFORMANCE / name / "case.tsv").read_text().splitlines()]


@pytest.mark.parametrize("name", ["sealed-fp32-l2", "sealed-fp32-cosine", "sealed-sq8-dot", "multi-segment", "hidden-deletes"])
def test_the_golden_directories_of_java(tmp_path, name):
    """The directory that the Java build wrote opens here and answers as Java did (ids equal, scores within 1e-6: Java wrote them in the
    scalar summation order, this build adds in the order of the CPU)."""
    lines = case_lines(name)
    head = {line[0]: line[1] for line in lines if len(line) == 2}
    dim, qseed = int(head["dim"]), int(head["qseed"])
    shutil.copytree(CONFORMANCE / name / "index", tmp_path / "index")
    tier = TieredIndex.open(tmp_path / "index")
    checked = 0
    for line in lines:
        if line[0] != "exact" or line[4] != "none":
            continue
        k, ef, query, answer = int(line[1]), int(line[2]), int(line[5]), line[6]
        want = [(int(a.split(":")[0]), struct.unpack("<f", struct.pack("<I", int(a.split(":")[1], 16)))[0]) for a in answer.split(",") if a]
        got = tier.search(vec(qseed, query, dim), k, ef=ef)
        assert [g[0] for g in got] == [w[0] for w in want], f"{name} query {query}"
        assert all(math.isclose(g[1], w[1], rel_tol=1e-5, abs_tol=1e-6) for g, w in zip(got, want))
        checked += 1
    assert checked > 0
    tier.close()


def test_version():
    assert tiervec.__version__
