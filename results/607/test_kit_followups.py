"""Tests of the #675 follow-ups (report.py cell set, env_txt.sh): run with `uv run --no-project --with pytest python -m pytest -q results/607`."""
import shutil
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).parent


def report(out):
    r = subprocess.run([sys.executable, "-I", str(HERE / "report.py"), str(out)], capture_output=True, text=True)
    return r.returncode, r.stdout


def test_report_full_ab_folder_passes(tmp_path):
    shutil.copytree(HERE / "ab" / "cells", tmp_path / "ab" / "cells")
    rc, _ = report(tmp_path / "ab")
    assert rc == 0


def test_report_incomplete_ab_folder_fails(tmp_path):
    shutil.copytree(HERE / "ab" / "cells", tmp_path / "ab" / "cells")
    shutil.rmtree(tmp_path / "ab" / "cells" / "real-1m-fp32")
    rc, out = report(tmp_path / "ab")
    assert rc == 1 and "real-1m-fp32" in out and "MISSING" in out


def test_report_smoke_keeps_its_two_cell_set(tmp_path):
    for c in ("rand-2k-sq8", "rand-2k-fp32"):
        shutil.copytree(HERE / "ab" / "cells" / c, tmp_path / "smoke" / "cells" / c)
    rc, _ = report(tmp_path / "smoke")
    assert rc == 0


def env(out, nproc):
    r = subprocess.run(["bash", str(HERE / "env_txt.sh"), str(out), str(nproc), "15", "500", "100", "7"], capture_output=True, text=True)
    return r.returncode, r.stderr


def test_resume_keeps_first_env_txt(tmp_path):
    tmp_path.joinpath("ab").mkdir()
    assert env(tmp_path / "ab", 4)[0] == 0
    first = (tmp_path / "ab" / "env.txt").read_text()
    assert "nproc=4" in first
    assert env(tmp_path / "ab", 4)[0] == 0
    assert (tmp_path / "ab" / "env.txt").read_text() == first


def test_resume_on_other_core_count_is_refused(tmp_path):
    tmp_path.joinpath("ab").mkdir()
    assert env(tmp_path / "ab", 4)[0] == 0
    first = (tmp_path / "ab" / "env.txt").read_text()
    rc, err = env(tmp_path / "ab", 8)
    assert rc == 2 and "resume refused" in err
    assert (tmp_path / "ab" / "env.txt").read_text() == first
