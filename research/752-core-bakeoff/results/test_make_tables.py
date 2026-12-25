"""Tests of make_tables.py and import_run.py (humemai/tiervec#799): uv run --no-project python research/752-core-bakeoff/results/test_make_tables.py"""

import json
import sys
import tempfile
from pathlib import Path

sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parent))
import import_run  # noqa: E402
import make_tables as m  # noqa: E402
import pick  # noqa: E402


def test_stored_form_comes_from_params_and_adapter_defaults():
    assert m.stored_form("tiervec", {"graph.sq8": True, "graph.fp16": True}) == "8-bit codes, 16-bit recheck"
    assert m.stored_form("tiervec", {"graph.sq8": True, "graph.sq8Only": True}) == "8-bit codes only"
    assert m.stored_form("tiervec", {}) == "32-bit floats only"
    assert m.stored_form("faiss", {"index": "hnswsq"}) == "8-bit codes, 32-bit recheck"
    assert m.stored_form("faiss", {"index": "hnswsq", "rerank_k": 0}) == "8-bit codes only"
    assert m.stored_form("faiss", {"index": "hnswrabitq", "nb_bits": 8, "rerank_k": 0}) == "8-bit codes only"
    assert m.stored_form("vsag", {"base": "rabitq8"}) == "8-bit codes only"
    assert m.stored_form("diskann3", {"repr": "scalar", "bits": 8}) == "8-bit codes, 16-bit recheck"
    assert m.stored_form("qdrant", {}) == "8-bit codes, 32-bit recheck"
    assert m.stored_form("qdrant", {"quantization": "tq8only", "rescore": False}) == "8-bit codes only"
    assert m.stored_form("qdrant", {"quantization": "tq8only"}) == "8-bit codes only"
    assert m.stored_form("qdrant", {"quantization": "tq1tq8", "oversampling": "beam"}) == "1-bit codes, 8-bit recheck"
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


def test_a_field_that_an_old_run_lacks_is_not_measured():
    old = {"setting": 64, "target_met": True, "adapter": {"effort_grid": [32, 64, 128]}}
    assert m.effort(old) == "64"
    assert m.written(old, "load") == m.full_vectors(old) == "not measured"
    assert m.effort(old | {"setting": 128, "target_met": False}) == "128 (top of the grid, tuning target missed)"


def test_new_fields_are_shown():
    new = {"setting": 2000, "target_met": False, "effort_at_grid_top": True, "size_end_full_vector_bytes": 1024**3}
    new["disk_io"] = {"load": {"write_bytes": 2 * 1024**3, "cancelled_write_bytes": 1024**3}, "stream": None}
    assert m.effort(new) == "2000 (top of the grid, tuning target missed)"
    assert m.written(new, "load") == "2.00 (1.00 cancelled)"
    assert m.written(new, "stream") == "not measured"
    assert m.full_vectors(new) == "1.00"
    assert m.full_vectors(new | {"size_end_full_vector_bytes": 0}) == "0.00"


def test_a_run_of_the_final_round_is_a_write_run_of_the_picked_setting():
    kit = Path("k")
    assert import_run.run_parts("faiss-r2", kit) == ("faiss", "write", "faiss-r2-write", kit / "results/pick/picked.tsv")
    assert import_run.run_parts("tv-sq8-lean-write", kit) == ("tv-sq8-lean", "write", "tv-sq8-lean-write", kit / "settings.tsv")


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
    forms = {(r["test"], m.size(r), m.stored_form(r["adapter"], r["params"]), r["cores"]) for r in m.load()}
    assert text.count("| Library | Run and settings |") == len(forms)


def result(cpu, anon, recall=0.96, aborted=0, met=True, target=True, deleted=0, failed=None):
    peak = {"anon_kib": anon}
    r = {"cpu_s_per_1000_ops": cpu, "mem": {"peak_load": peak, "peak_stream": {"anon_kib": 1}}, "recall_min": recall, "maintain": {"error": failed}}
    return r | {"aborted_at_op": aborted, "meets_limits": met, "target_met": target, "violations_deleted_returned": deleted}


def test_the_picked_setting_is_the_cheapest_and_near_ties_go_to_memory_then_order():
    assert pick.pick([("a", result(2.0, 10)), ("b", result(1.0, 90))])[0] == "b"
    assert pick.pick([("a", result(1.04, 10)), ("b", result(1.0, 90))])[0] == "a"
    assert pick.pick([("a", result(1.06, 10)), ("b", result(1.0, 90))])[0] == "b"
    assert pick.pick([("a", result(1.0, 10)), ("b", result(1.0, 10))])[0] == "a"


def test_a_setting_that_misses_is_not_picked_while_another_is_eligible():
    misses = [result(0.1, 1, met=False), result(0.1, 1, target=False), result(0.1, 1, deleted=1), result(0.1, 1, aborted=5)]
    misses += [result(0.1, 1, failed="no space"), None]
    for bad in misses:
        assert pick.pick([("bad", bad), ("good", result(9.0, 900))])[0] == "good"


def test_a_library_without_an_eligible_setting_enters_with_the_cheapest_near_its_best_recall():
    runs = [("a", result(1, 1, recall=0.99, aborted=5, met=False)), ("b", result(9, 1, recall=0.93, met=False))]
    runs.append(("c", result(1, 1, recall=0.94, met=False)))
    setting, why = pick.pick(runs)
    assert setting == "c" and why.startswith("NONE ELIGIBLE")
    # near the highest recall the cheaper one enters, and one that meets the limits goes before one that does not
    same = [("dear", result(9, 1, recall=0.952, target=False)), ("cheap", result(2, 1, recall=0.950, target=False))]
    assert pick.pick(same)[0] == "cheap"
    # a cheaper one more than 0.005 below the highest recall does not
    assert pick.pick(same + [("low", result(1, 1, recall=0.946, target=False))])[0] == "cheap"
    assert pick.pick([("ok", result(9, 1, recall=0.94, met=False)), ("bad", result(1, 1, recall=0.94, met=False, failed="x"))])[0] == "ok"
    # nor one below the recall limit while another one is above it
    assert pick.pick([("over", result(9, 1, recall=0.952, met=False)), ("under", result(1, 1, recall=0.948, met=False))])[0] == "over"
    assert pick.pick(same + [("misses", result(1, 1, recall=0.949, target=False, met=False))])[0] == "cheap"


def test_a_run_of_another_size_gets_its_own_section():
    runs = [r for r in m.load() if r["test"] == "write" and r["result"]][:1]
    small = json.loads(json.dumps(runs[0]))
    small["result"]["n"] = 100_000
    text = m.render(runs + [small])
    main, rest = text.split("## Write mix at 100,000 vectors")
    assert main.count("\n| ") == rest.count("\n| ") and "## Write mix at 1,000,000 vectors" in main
    assert "They do not compare the libraries." in rest and "They do not compare the libraries." not in main


def test_the_tuning_runs_have_their_own_section_with_the_picked_settings():
    runs = [r for r in m.load() if r["kit"].startswith(m.TUNE_KITS)]
    text = m.render(runs)
    assert "## Tuning at 100,000 vectors" in text and "They do not compare the libraries." in text
    for name in ("tiervec-s4", "faiss-s1", "diskann3-s5", "rabitq-s6"):
        assert f"`{name}` (eligible)" in text
    for name in ("vsag-s6", "qdrant-s4"):
        assert f"`{name}` (no setting is eligible" in text
    # a run without a result line, one that hung, does not stop the page
    hung = json.loads(json.dumps(runs[0])) | {"run": "tiervec-s7-write", "result": None, "stop_reason": "it hung", "n": 100_000}
    assert "`tiervec-s4` (eligible)" in m.render(runs + [hung])


def test_a_stopped_run_of_another_size_stays_out_of_the_main_table():
    run = {"test": "write", "result": None}
    assert m.size(run) == 1_000_000
    assert m.size(run | {"n": 100_000}) == 100_000


def test_a_library_whose_runs_all_failed_enters_with_its_first_setting():
    setting, why = pick.pick([("a", None), ("b", result(1, 1, deleted=2))])
    assert setting == "a" and why.startswith("NONE ELIGIBLE")


def test_the_runs_of_one_library_can_come_from_another_kit():
    with tempfile.TemporaryDirectory() as tmp:
        tmp = Path(tmp)
        (tmp / "settings.tsv").write_text("a-s1\ta\t{}\na-s2\ta\t{1}\nb-s1\tb\t{}\nb-s2\tb\t{1}\n")
        for kit, cheap in (("one", "s1"), ("two", "s2")):
            for s in ("a-s1", "a-s2", "b-s1", "b-s2"):
                run = tmp / kit / f"{s}-write"
                run.mkdir(parents=True)
                (run / "RAN").write_text("result")
                (run / "result.jsonl").write_text(json.dumps(result(1 if s.endswith(cheap) else 2, 1)) + "\n")
        args = ["--settings", str(tmp / "settings.tsv"), "--results", str(tmp / "one"), "--out", str(tmp / "out.tsv")]
        assert pick.main([*args, "--results-of", f"b={tmp / 'two'}"]) == 0
        assert (tmp / "out.tsv").read_text() == "a\ta\t{}\nb\tb\t{1}\n"


def test_links_of_diskann3_are_its_hard_limit():
    assert m.links("diskann3", {"R": 32}) == "32 + slack"
    assert m.links("diskann3", {"R": 32, "max_degree": 40}) == "40"
    assert m.links("svs", {"R": 48}) == "48"


def test_the_two_kits_share_the_script_and_the_settings():
    kits = Path(__file__).resolve().parents[1] / "kits"
    first, tune, final = (kits / f"fair-752-{x}" for x in ("tune-100k-20261224b", "tune-100k-20261224c", "1m-20261224"))
    for name in ("run_ab.sh", "settings.tsv"):
        assert (tune / name).read_bytes() == (final / name).read_bytes(), name
    assert (first / "settings.tsv").read_bytes() == (final / "settings.tsv").read_bytes()
    # five libraries keep their runs of the first kit: it must run a setting as the final does
    parts = [(k / "run_ab.sh").read_text().split("\none() {")[1].split("\n# the final's order")[0] for k in (first, final)]
    assert parts[0] == parts[1] and "\ntimed() {" in parts[0]
    rows = [line.split("\t") for line in (tune / "settings.tsv").read_text().splitlines()]
    assert len({r[0] for r in rows}) == 36
    for library in ("tiervec", "faiss", "qdrant", "diskann3", "vsag", "rabitq"):
        mine = [r[2] for r in rows if r[1] == library]
        assert len(mine) == len(set(mine)) == 6, library
        assert all(m.stored_form(library, json.loads(p)) == "8-bit codes only" for p in mine), library


def test_searches_beside_writes_and_with_a_filter_have_a_row_per_library():
    side = m.load_side()
    text = m.render([], side)
    beside, filtered = text.split("## Searches beside writes")[1].split("## Searches limited to one user's rows")
    libraries = {m.adapter_of(r["adapter"]["name"]) for r in side}
    assert libraries
    random, topic = filtered.split("### Users' rows close together")
    for part in (beside, random, topic):
        rows = [line for line in part.splitlines() if line.startswith("| ")]
        assert len(rows) == 1 + len(libraries)
        assert len({line.count(" | ") for line in rows}) == 1
    assert "0.1%: effort | 0.1%: lowest recall | 0.1%: p50 / p99 ms | 1%: effort" in random


def test_a_call_that_waited_shows_its_own_time_too():
    line = next(r for r in m.load_side() if r["kind"] == "filtered")
    line = json.loads(json.dumps(line))
    line["sizes"][0]["search"] |= {"sched_p50_us": 9_000_000, "sched_p99_us": 9_000_000, "work_p50_us": 2000, "work_p99_us": 3000}
    text = "\n".join(m.filtered_section([line]))
    assert "9,000" not in text and "9000.0 / 9000.0 (no wait 2.00 / 3.00)" in text
    assert "p99 from the due moment over the limit" in text


def refused(call):
    try:
        call()
    except (SystemExit, ValueError) as e:
        return str(e)
    raise AssertionError("not refused")


def side_run(tmp, name, line, label="label x sha y quota 4 cpus 0-7"):
    folder = Path(tmp) / "kit" / "results" / name
    folder.mkdir(parents=True)
    (folder / "env.txt").write_text(f"date\nhost\n{label}\ncpu.max 400000 100000\n7.50 9.00 11.00 4/481 59125\n")
    if line:
        (folder / "result.jsonl").write_text(json.dumps(line) + "\n")
    return folder


def test_a_side_run_takes_quota_and_load_from_env_and_needs_a_result_line():
    with tempfile.TemporaryDirectory() as tmp:
        folder = side_run(tmp, "a-topic", {"kind": "filtered"})
        line = import_run.build_side(folder)
        assert (line["cores"], line["env_loadavg"]) == (4, 7.5)
        assert import_run.build_side(folder, 2)["cores"] == 2
        assert "--cores" in refused(lambda: import_run.build_side(side_run(tmp, "b-random", {"kind": "filtered"}, "label x cpus 0-7")))
        assert "nothing to import" in refused(lambda: import_run.build_side(side_run(tmp, "c-beside", None)))


def test_a_second_line_of_a_library_and_layout_is_refused_and_leaves_nothing():
    line = next(r for r in m.load_side() if r["kind"] == "filtered")
    with tempfile.TemporaryDirectory() as tmp:
        first = Path(tmp) / "k1" / "a-topic.jsonl"
        import_run.add_side(line, first)
        import_run.add_side(line, first)
        second = Path(tmp) / "k2" / "b-topic.jsonl"
        assert "one run each" in refused(lambda: import_run.add_side(line | {"arm": "other"}, second))
        assert not second.parent.exists()


def test_a_deleted_row_beside_writes_is_no_yes_and_has_a_note():
    line = next(r for r in m.load_side() if r["kind"] == "beside")
    text = "\n".join(m.beside_section([line | {"violations_deleted_returned": 2, "meets_limits": True}]))
    assert "| no |" in text and "2 deleted rows returned" in text


def test_a_line_that_misses_says_why_in_a_note():
    line = next(r for r in m.load_side() if r["kind"] == "filtered" and r["arm"] == "tiervec")
    line = json.loads(json.dumps(line))
    assert "- tiervec" not in "\n".join(m.filtered_section([line]))
    line["meets_limits"] = False
    assert "does not meet the limits." in "\n".join(m.filtered_section([line]))
    line |= {"aborted_at_op": 500, "probe_not_found": 1, "maintain": {"error": "no space"}}
    text = "\n".join(m.filtered_section([line]))
    assert "stopped at operation 500" in text and "maintenance failed: no space" in text and "1 of " in text
    short = json.loads(json.dumps(line))
    short["adapter"]["name"] = "qdrant-edge"
    short["sizes"].pop()
    assert "shares" in refused(lambda: m.filtered_section([line, short]))


if __name__ == "__main__":
    for name, fn in list(globals().items()):
        if name.startswith("test_"):
            fn()
    print("ok")
