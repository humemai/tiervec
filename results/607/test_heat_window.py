"""Tests of heat_window.py: run with `uv run --no-project --with pytest python -m pytest -q results/607`."""
import json
import subprocess
import sys
from pathlib import Path

HELPER = Path(__file__).with_name("heat_window.py")


def run(tmp_path, times, counters, first, last):
    p = tmp_path / "samples.jsonl"
    p.write_text("\n".join(json.dumps({"t": t, "throttle_ms": c}) for t, c in zip(times, counters)) + "\n")
    r = subprocess.run([sys.executable, "-I", str(HELPER), str(first), str(last), str(p)], capture_output=True, text=True)
    return r.returncode, r.stdout


def test_finding_example_is_not_clean(tmp_path):
    # the counter grew between 120 and 186, around the rounds [181, 245]: the old helper looked only at 186 and 246
    rc, out = run(tmp_path, [0, 60, 120, 186, 246, 306, 366], [0, 0, 0, 10, 10, 10, 10], 181, 245)
    assert rc == 1 and "verdict=throttled" in out and "throttle_ms_grew=10" in out


def test_clean_when_bracketing_counters_equal(tmp_path):
    rc, out = run(tmp_path, [0, 60, 120, 186, 246, 306, 366], [0, 0, 10, 10, 10, 10, 10], 181, 245)
    assert rc == 0 and "verdict=clean" in out


def test_no_sample_after_end(tmp_path):
    rc, out = run(tmp_path, [0, 60, 120, 186], [0, 0, 0, 0], 181, 245)
    assert rc == 3 and "verdict=no-samples" in out


def test_no_sample_before_start(tmp_path):
    rc, out = run(tmp_path, [190, 250, 310], [0, 0, 0], 181, 245)
    assert rc == 3 and "verdict=no-samples" in out
