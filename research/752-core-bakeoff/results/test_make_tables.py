"""Tests of make_tables.py and import_run.py (humemai/tiervec#799): uv run --no-project python research/752-core-bakeoff/results/test_make_tables.py"""

import sys
from pathlib import Path

sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parent))
import import_run  # noqa: E402
import make_tables as m  # noqa: E402


def test_stored_form_comes_from_params_and_adapter_defaults():
    assert m.stored_form("tiervec", {"graph.sq8": True, "graph.fp16": True}) == "8-bit codes, 16-bit recheck"
    assert m.stored_form("tiervec", {"graph.sq8": True, "graph.sq8Only": True}) == "8-bit codes only"
    assert m.stored_form("tiervec", {}) == "32-bit floats only"
    assert m.stored_form("faiss", {"index": "hnswsq"}) == "8-bit codes, 32-bit recheck"
    assert m.stored_form("faiss", {"index": "hnswsq", "rerank_k": 0}) == "8-bit codes only"
    assert m.stored_form("diskann3", {"repr": "scalar", "bits": 8}) == "8-bit codes, 16-bit recheck"
    assert m.stored_form("qdrant", {}) == "8-bit codes, 32-bit recheck"
    assert m.stored_form("lucene", {"format": "sq", "encoding": "UNSIGNED_BYTE"}) == "8-bit codes, 32-bit recheck"
    assert m.stored_form("scann", {"reorder": "int8"}) == "4-bit codes, 8-bit recheck"


def test_status_is_judged_from_the_due_moment():
    op = {"sched_max_us": 10, "sched_p99_us": 10}
    result = {"aborted_at_op": 0, "recall_min": 0.96, "meets_limits": True, "maintain": {}}
    result |= {k: dict(op) for k in ("search", "add", "update", "delete")}
    run = {"kit": "k", "run": "r", "stop_reason": None, "result": result}
    assert m.status(run) == ("met", "yes")
    result["update"]["sched_max_us"] = 2_000_000
    result["meets_limits"] = False
    assert m.status(run) == ("missed", "no: slowest operation 2.0 s")
    assert m.status(run | {"stop_reason": "out of memory", "result": None}) == ("stopped", "stopped: out of memory")


def test_paths_are_made_neutral():
    given = {"a": ["/bulk/someone/work/mapped"], "b": '{"dir":"/home/someone/x/y"}'}
    assert import_run.neutral(given) == {"a": ["<path>/mapped"], "b": '{"dir":"<path>/y"}'}


def test_every_run_file_has_the_status_that_its_figures_give():
    runs = m.load()
    assert runs
    for run in runs:
        assert run["status"] == m.status(run)[1], f"{run['kit']}/{run['run']}"


def test_every_row_has_a_cell_for_every_column():
    for run in m.load():
        assert len(m.row(run, run["test"])) == len(m.columns(run["test"])), f"{run['kit']}/{run['run']}"


def test_no_table_mixes_stored_forms_or_cores():
    text = m.render(m.load())
    forms = {(r["test"], m.stored_form(r["adapter"], r["params"]), r["cores"]) for r in m.load()}
    assert text.count("| Library | Run and settings |") == len(forms)


if __name__ == "__main__":
    for name, fn in list(globals().items()):
        if name.startswith("test_"):
            fn()
    print("ok")
