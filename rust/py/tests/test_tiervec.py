"""Tests of the Python binding: the API, the errors, and a golden directory that the Java build wrote."""

import array
import math
import shutil
import struct
import threading
import time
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


@pytest.mark.parametrize(
    "name", ["sealed-fp32-l2", "sealed-fp32-cosine", "sealed-sq8-dot", "multi-segment", "hidden-deletes"]
)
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
        want = [
            (int(a.split(":")[0]), struct.unpack("<f", struct.pack("<I", int(a.split(":")[1], 16)))[0])
            for a in answer.split(",")
            if a
        ]
        got = tier.search(vec(qseed, query, dim), k, ef=ef)
        assert [g[0] for g in got] == [w[0] for w in want], f"{name} query {query}"
        assert all(math.isclose(g[1], w[1], rel_tol=1e-5, abs_tol=1e-6) for g, w in zip(got, want))
        checked += 1
    assert checked > 0
    tier.close()


def test_version_is_the_wheel_metadata_version():
    from importlib.metadata import version

    assert tiervec.__version__ == version("tiervec")


def run_with_timeout(fn, seconds=20):
    """Runs fn on a daemon thread; a hang fails the test instead of blocking the run."""
    box = {}

    def target():
        try:
            box["result"] = fn()
        except BaseException as e:  # noqa: BLE001
            box["error"] = e

    t = threading.Thread(target=target, daemon=True)
    t.start()
    t.join(seconds)
    assert not t.is_alive(), "deadlock: the call did not return"
    if "error" in box:
        raise box["error"]
    return box.get("result")


def make_indexes():
    flat = FlatIndex(2)
    ivf = IvfIndex(2, train_at=1000000)
    tier = TieredIndex.create(2)
    for idx in (flat, ivf, tier):
        idx.add(1, [0.0, 1.0])
        idx.add(2, [1.0, 0.0])
    return flat, ivf, tier


@pytest.mark.parametrize("which", [0, 1, 2])
def test_a_filter_that_calls_its_own_index_raises_instead_of_hanging(which):
    idx = make_indexes()[which]

    def search_with(call):
        def f(ident):
            call(ident)
            return True

        return lambda: idx.search([0.0, 0.0], 1, filter=f)

    for call in (idx.delete, lambda i: idx.add(9, [0.0, 0.0]), lambda i: len(idx), lambda i: idx.search([0.0, 0.0], 1)):
        with pytest.raises(TiervecError, match="inside a filter callback"):
            run_with_timeout(search_with(call))
    # the index is usable afterwards; another index is refused too (two filters on two indexes could wait for each other)
    assert len(idx) == 2
    other = FlatIndex(2)
    with pytest.raises(TiervecError, match="inside a filter callback"):
        run_with_timeout(lambda: idx.search([0.0, 0.0], 1, filter=lambda i: other.add(i, [0.0, 0.0]) is None))


def test_filters_that_delete_on_each_others_index_do_not_deadlock():
    # thread 1 searches A with a filter that deletes on B, thread 2 searches B with a filter that deletes on A; the barrier holds both inside
    # their filters (each holding its own index's read lock) before either calls delete
    a, b = FlatIndex(2), FlatIndex(2)
    for idx in (a, b):
        idx.add(1, [0.0, 1.0])
    barrier = threading.Barrier(2, timeout=10)

    def search_with(own, other):
        def f(ident):
            try:
                barrier.wait()
            except threading.BrokenBarrierError:
                pass
            other.delete(ident)
            return True

        return lambda: own.search([0.0, 0.0], 1, filter=f)

    results = {}

    def run(name, fn):
        try:
            results[name] = fn()
        except TiervecError as e:
            results[name] = e

    threads = [
        threading.Thread(target=run, args=("a", search_with(a, b)), daemon=True),
        threading.Thread(target=run, args=("b", search_with(b, a)), daemon=True),
    ]
    for t in threads:
        t.start()
    for t in threads:
        t.join(20)
    assert not any(t.is_alive() for t in threads), "deadlock: the searches did not return"
    # the call from inside a filter is refused, so both searches end with an error and nothing is deleted
    assert all(isinstance(r, TiervecError) for r in results.values())
    assert len(a) == 1 and len(b) == 1


def test_len_does_not_deadlock_with_a_filtered_search_and_a_writer():
    flat = FlatIndex(2)
    for i in range(50):
        flat.add(i, [float(i), 0.0])
    started = threading.Event()

    def slow(ident):
        started.set()
        time.sleep(0.01)
        return True

    searcher = threading.Thread(target=lambda: flat.search([0.0, 0.0], 5, filter=slow), daemon=True)
    searcher.start()
    assert started.wait(10)
    writer = threading.Thread(target=lambda: flat.add(1000, [0.0, 0.0]), daemon=True)
    writer.start()
    time.sleep(0.05)
    n = run_with_timeout(lambda: len(flat))
    assert n >= 50
    for t in (searcher, writer):
        t.join(20)
        assert not t.is_alive()
    assert len(flat) == 51


def test_a_filter_cannot_close_its_tier():
    tier = make_indexes()[2]

    def f(ident):
        tier.__exit__(None, None, None)
        return True

    with pytest.raises(TiervecError, match="inside a filter callback"):
        run_with_timeout(lambda: tier.search([0.0, 0.0], 1, filter=f))
    with pytest.raises(TiervecError, match="inside a filter callback"):
        run_with_timeout(lambda: tier.search([0.0, 0.0], 1, filter=lambda i: tier.close()))
    assert len(tier) == 2
    tier.close()


def test_tier_maintenance_and_metrics():
    with TieredIndex.create(8, "dot") as tier:
        assert tier.health() == "ok" and tier.last_error() is None
        for i in range(300):
            tier.add(i, vec(1, i, 8))
        assert tier.seal_now() is True
        tier.maintain()
        assert tier.await_idle(30) is True
        assert tier.await_capacity(30) is True
        m = tier.metrics()
        assert all(isinstance(k, str) and isinstance(v, int) for k, v in m.items())
        assert m["tiervec.adds"] == 300 and m["tiervec.seals"] == 1
        with pytest.raises(ValueError):
            tier.await_idle(-1)
    assert tier.await_idle(0.01) is True  # a closed tier with nothing due is idle, as in Java
    with pytest.raises(ClosedError):
        tier.add(1, vec(1, 1, 8))


SEAL_CFG = {"tailLimit": "40", "smallLimit": "0", "tailAgeMs": "0"}


def test_tier_worker_seals_without_seal_now():
    # a standalone tier seals through its own worker thread: no seal_now(), a full tail is sealed by the worker
    with TieredIndex.create(8, "dot", SEAL_CFG) as tier:
        for i in range(40):
            tier.add(i, vec(1, i, 8))
        tier.maintain()
        assert tier.await_idle(30) is True
        assert tier.metrics()["tiervec.seals"] >= 1 and tier.health() == "ok"
    assert tier.health() != "failed"  # a worker stopped by close is not a failure


def test_close_stops_a_running_merge_and_then_frees_the_directory(tmp_path):
    d = tmp_path / "index"
    # at 100 rows a second, the merge of the 4,000 rows takes about 40 seconds
    cfg = {"maxSegments": "1", "mergeRatePerSec": "100", "tailAgeMs": "0", "tailLimit": "100000"}
    tier = TieredIndex.create(8, "dot", cfg)
    for i in range(2000):
        tier.add(i, vec(1, i, 8))
    assert tier.seal_now() is True
    tier.checkpoint(d)
    for i in range(2000, 4000):
        tier.add(i, vec(1, i, 8))
    assert tier.seal_now() is True
    time.sleep(1)  # the worker has started the merge
    assert tier.await_idle(0.05) is False and tier.metrics()["tiervec.merges"] == 0
    with pytest.raises(LockedError):
        TieredIndex.open(d)
    start = time.monotonic()
    tier.close()
    assert time.monotonic() - start < 10
    with TieredIndex.open(d) as again:
        assert len(again) == 2000


def test_opened_tier_has_a_worker(tmp_path):
    d = tmp_path / "index"
    with TieredIndex.create(8, "dot", SEAL_CFG) as tier:
        for i in range(10):
            tier.add(i, vec(1, i, 8))
        tier.seal_now()
        tier.checkpoint(d)
    with TieredIndex.open(d, SEAL_CFG) as tier:
        for i in range(100, 140):
            tier.add(i, vec(1, i, 8))
        tier.maintain()
        assert tier.await_idle(30) is True
        assert tier.metrics()["tiervec.seals"] >= 1 and tier.health() == "ok"
    assert tier.health() != "failed"


def test_a_tier_dropped_without_close_stops_its_worker_and_frees_the_directory(tmp_path):
    d = tmp_path / "index"
    tier = TieredIndex.create(8, "dot", SEAL_CFG)
    for i in range(40):
        tier.add(i, vec(1, i, 8))
    tier.checkpoint(d)
    del tier  # the worker is joined without the GIL, then the tier releases the lock of its directory
    with TieredIndex.open(d, SEAL_CFG) as again:
        assert len(again) == 40
