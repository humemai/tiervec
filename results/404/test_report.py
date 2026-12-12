"""Tests of the rules of report.py (issue #404): uv run --no-project python results/404/test_report.py"""

import math
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import report  # noqa: E402


def test_nearest_is_by_count_not_by_logarithm():
    # budget 1000: 600 is 400 away and 1500 is 500 away, so 600; by logarithm it would be 1500
    assert report.nearest({"a": 600.0, "b": 1500.0}, 1000.0) == "a"


def test_budget_below_a_sweep_is_a_miss_and_is_kept():
    graph = [(400.0, 0.80), (1000.0, 0.95), (2000.0, 0.99)]
    ivf = [(800.0, 0.70), (1200.0, 0.90), (3000.0, 0.99)]
    d = report.budget_deltas(graph, ivf, 1000.0)
    assert len(d) == 3 and d[0] is None  # 500 is below the cheapest IVF point
    assert d[1] is not None and d[2] is not None
    # the graph side: the cheapest graph point costs 700, so 500 is below it as well
    assert (
        report.budget_deltas([(700.0, 0.8), (1000.0, 0.9), (2000.0, 0.99)], [(100.0, 0.5), (3000.0, 0.99)], 1000.0)[0]
        is None
    )
    assert report.at_budget(ivf, 700.0) is None
    assert report.at_budget(ivf, 5000.0) == 0.99  # above the sweep: the last point, no extrapolation
    assert math.isclose(report.at_budget([(100.0, 0.5), (400.0, 0.9)], 200.0), 0.7)


def test_inclusive_limits_take_rounding():
    assert 0.0200 - 0.0150 > report.LOST_SLACK  # the rounding that CodeRabbit named
    assert report.le(0.0200 - 0.0150, report.LOST_SLACK)
    assert not report.le(0.0051, report.LOST_SLACK)  # a real difference still fails
    assert report.le(0.0, 0.0) and not report.le(1e-6, 0.0)


def test_a_sweep_that_does_not_sweep_is_refused():
    def row(d):
        return {"distancesPerSearch": str(d), "tailPerSearch": "0.0"}

    ok = {"rows": {"hnsw-sq8-ef10": row(100), "hnsw-sq8-ef20": row(200)}}
    report.check_sweeps(ok)
    flat = {"rows": {"hnsw-sq8-ef10": row(100), "hnsw-sq8-ef20": row(100)}}
    try:
        report.check_sweeps(flat)
    except SystemExit:
        return
    raise AssertionError("a flat sweep was accepted")


if __name__ == "__main__":
    for name, f in list(globals().items()):
        if name.startswith("test_"):
            f()
            print("ok", name)
