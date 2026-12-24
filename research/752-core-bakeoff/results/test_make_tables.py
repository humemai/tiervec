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
    assert m.stored_form("diskann3", {"repr": "scalar", "bits": 8}) == "8-bit codes, 16-bit recheck"
    assert m.stored_form("qdrant", {}) == "8-bit codes, 32-bit recheck"
    assert m.stored_form("lucene", {"format": "sq", "encoding": "UNSIGNED_BYTE"}) == "8-bit codes, 32-bit recheck"
    assert m.stored_form("scann", {"reorder": "int8"}) == "4-bit codes, 8-bit recheck"


def test_stored_form_of_the_clean_round():
    def form(adapter, p):
        return m.stored_form(adapter, p, clean=True)

    assert form("qdrant", {}) == form("qdrant", {"quantization": "tq8", "rescore": False}) == "8-bit codes only"
    assert form("qdrant", {"quantization": "tq1tq8"}) == "1-bit look, 8-bit codes"
    assert form("qdrant", {"quantization": "none"}) == "32-bit floats only"
    assert form("faiss", {"index": "hnswrabitq", "rerank_k": 0}) == "1-bit look, 8-bit codes"
    assert form("faiss", {"index": "hnswsq", "rerank_k": 0}) == "8-bit codes only"
    assert form("vsag", {"base": "rabitq8", "rerank": "none"}) == "1-bit look, 8-bit codes"
    assert form("vsag", {"base": "sq8_uniform", "rerank": "none"}) == "8-bit codes only"
    assert form("rabitq", {}) == "1-bit look, 8-bit codes"
    assert form("tiervec", {"graph.sq8": True, "graph.sq8Only": True}) == "8-bit codes only"
    # the earlier rounds ran adapters with other defaults and keep their names
    assert m.stored_form("qdrant", {}) == "8-bit codes, 32-bit recheck"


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
    assert import_run.run_parts("faiss-r2", kit) == (
        "faiss",
        "write",
        "faiss-r2-write",
        kit / "results/pick/picked.tsv",
    )
    assert import_run.run_parts("tv-sq8-lean-write", kit) == (
        "tv-sq8-lean",
        "write",
        "tv-sq8-lean-write",
        kit / "settings.tsv",
    )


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
    r = {
        "cpu_s_per_1000_ops": cpu,
        "mem": {"peak_load": peak, "peak_stream": {"anon_kib": 1}},
        "recall_min": recall,
        "maintain": {"error": failed},
    }
    return r | {
        "aborted_at_op": aborted,
        "meets_limits": met,
        "target_met": target,
        "violations_deleted_returned": deleted,
    }


def test_the_picked_setting_is_the_cheapest_and_near_ties_go_to_memory_then_order():
    assert pick.pick([("a", result(2.0, 10)), ("b", result(1.0, 90))])[0] == "b"
    assert pick.pick([("a", result(1.04, 10)), ("b", result(1.0, 90))])[0] == "a"
    assert pick.pick([("a", result(1.06, 10)), ("b", result(1.0, 90))])[0] == "b"
    assert pick.pick([("a", result(1.0, 10)), ("b", result(1.0, 10))])[0] == "a"


def test_a_setting_that_misses_is_not_picked_while_another_is_eligible():
    misses = [
        result(0.1, 1, met=False),
        result(0.1, 1, target=False),
        result(0.1, 1, deleted=1),
        result(0.1, 1, aborted=5),
    ]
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
    assert (
        pick.pick(
            [("ok", result(9, 1, recall=0.94, met=False)), ("bad", result(1, 1, recall=0.94, met=False, failed="x"))]
        )[0]
        == "ok"
    )
    # nor one below the recall limit while another one is above it
    assert (
        pick.pick([("over", result(9, 1, recall=0.952, met=False)), ("under", result(1, 1, recall=0.948, met=False))])[
            0
        ]
        == "over"
    )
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
    hung = json.loads(json.dumps(runs[0])) | {
        "run": "tiervec-s7-write",
        "result": None,
        "stop_reason": "it hung",
        "n": 100_000,
    }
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
    parts = [
        (k / "run_ab.sh").read_text().split("\none() {")[1].split("\n# the final's order")[0] for k in (first, final)
    ]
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
    line["sizes"][0]["search"] |= {
        "sched_p50_us": 9_000_000,
        "sched_p99_us": 9_000_000,
        "work_p50_us": 2000,
        "work_p99_us": 3000,
    }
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
        assert "--cores" in refused(
            lambda: import_run.build_side(side_run(tmp, "b-random", {"kind": "filtered"}, "label x cpus 0-7"))
        )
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


# --- the clean round, with made-up result lines ---

DRIVER, ADAPTERS, TIERVEC = "a" * 40, "b" * 40, "c" * 40


def clean_line(n=100_000, search_us=500, cpu=2.0, **extra):
    op = {"n": 10, "sched_p50_us": 900, "sched_p99_us": 2000, "sched_max_us": 9000}
    mem = {
        f"library_peak_{p}": {"anon_kib": 102_400, "file_kib": 1024, "total_kib": 103_424}
        for p in ("load", "save_and_tune", "stream")
    }
    line = {
        "result_version": 2,
        "adapter": {"name": "faiss", "version": "1.16.1", "commit": "d" * 40},
        "n": n,
        "ops": 100,
        "ops_done": 100,
        "aborted_at_op": 0,
        "setting": 96,
        "meets_limits": True,
        "target_met": True,
        "load_s": 12.0,
        "cpu_s_per_1000_ops": cpu,
        "checkpoints": [
            {"recall": 0.97, "idle_p50_us": search_us, "idle_p99_us": 800},
            {"recall": 0.96, "idle_p50_us": search_us, "idle_p99_us": 800},
        ],
        "mem": mem,
        "vectors_caller_must_keep_bytes_end": 0,
        "size_end": 5_000_000,
        "probe_not_found": 1,
        "probe_checked": 50,
        "late_probe_not_found": 0,
        "late_probe_checked": 40,
        "violations_deleted_returned": 0,
        "work_dir": "/home/someone/work/x",
        "maintain": {"full_cleanups": None, "drain": {"wall_s": 1.5, "cpu_s": 0.5, "complete": True}},
    }
    return line | {k: dict(op) for k in ("search", "add", "update", "delete")} | extra


def clean_kit(tmp):
    kit = Path(tmp) / "fair-752-clean-20990101"
    (kit / "results").mkdir(parents=True)
    (kit / "config.env").write_text(f"# pins\nDRIVER_SHA={DRIVER}\nADAPTERS_SHA={ADAPTERS}\n")
    return kit


def clean_run(
    kit,
    folder,
    line,
    params='{"index":"hnswsq","rerank_k":0}',
    state="result",
    host="ex63",
    name=None,
    driver=DRIVER,
    override="",
    under="results",
    rest=None,
):
    name = name or folder.split("-")[0]
    said = (
        f"{name} {TIERVEC} {params} driver {driver}"
        if name == "base"
        else f"{name} {params} driver {driver} adapters {ADAPTERS}"
    )
    d = kit / under / folder
    d.mkdir(parents=True)
    (d / "LINE").write_text(said + (rest or (" n 100000 ops default" if folder.count("-") == 2 else " size x")) + "\n")
    (d / "HOST").write_text(host + "\n")
    resources = "resources: cpu 2, core type p, cpu.max 200000 100000, memory.max 1, memory_gb 5, expect_gb 2.5, threads 2, WORK /bulk/x/y on device 9"
    quota = "quota before the run: nr_periods 1 nr_throttled 2 throttled_usec 1000000\nquota after the run: nr_periods 9 nr_throttled 5 throttled_usec 3000000"
    (d / "env.txt").write_text(
        f"date\nsomehost\n{resources}\nKIT overrides: {override}\n{quota}\nother cores during the run: mean 3.50, loadavg after 1\n"
    )
    if state:
        (d / "RAN").write_text(state + "\n")
    if line:
        (d / "result.jsonl").write_text(json.dumps(line) + "\n")
    return d


def test_the_clean_round_is_imported_whole_and_shown_by_size_test_host_and_core():
    with tempfile.TemporaryDirectory() as tmp:
        kit, out = clean_kit(tmp), Path(tmp) / "out"
        for r, us in enumerate((500, 600, 500, 500, 500), 1):
            clean_run(kit, f"faiss-100k-write-p-r{r}", clean_line(search_us=us))
        clean_run(
            kit, "base-100k-write-p-r1", clean_line(aborted_at_op=7), params='{"graph.sq8":true,"graph.sq8Only":true}'
        )
        clean_run(kit, "vsag-100k-write-p-r1", None, params='{"base":"sq8","rerank":"none"}', state="program failed")
        clean_run(
            kit,
            "faiss-100k-aging-e-r1",
            clean_line(aging={"fresh_control": {"aged_minus_fresh": -0.0123}}),
            host="tk-mini",
            under="peers/mini",
        )
        clean_run(kit, "faiss-s1-write", clean_line(), name="faiss-s1")
        clean_run(kit, "faiss-s2-write", None, state="program failed", name="faiss-s2", rest=" n 1000000 ops default")
        (kit / "results" / "pick").mkdir()
        (kit / "results" / "pick" / "picked.tsv").write_text("faiss-s1\tfaiss\t{}\n")
        rabitq = clean_line(adapter_stats_load={"rebuilds": 1}, adapter_stats_end={"rebuilds": 14})
        clean_run(kit, "rabitq-100k-write-p-r1", rabitq, params='{"nbits":8}')
        written, skipped = import_run.import_clean(kit, results=out)
        assert not skipped and len(written) == 11, (written, skipped)
        stored = json.loads((out / kit.name / "ex63" / "faiss-100k-write-p-r1.json").read_text())
        assert (
            stored["result"]["work_dir"] == "<path>/x"
            and stored["env"]["throttled_s"] == 2.0
            and "WORK" not in stored["env"]["resources"]
        )
        assert "somehost" not in (out / kit.name / "ex63" / "faiss-100k-write-p-r1.json").read_text()
        # the earlier tables do not see these files
        assert m.load(out) == [] and m.load_side(out) == []
        text = "\n".join(m.clean.render(out, m.library, m.stored_form))
        assert (
            "### 100k, write mix, EX63, performance cores" in text and "### 100k, aging, mini, efficiency cores" in text
        )
        write = text.split("### 100k, write mix, EX63")[1].split("### ")[0]
        assert "0.500 (0.500 to 0.600) **varies**" in write and "met the limits in 5 of 5" in write
        # a failed one and one that stopped early keep their rows, in every table
        assert "**failed** in 1 of 1: program failed" in write and "**stopped early** in 1 of 1" in write
        assert write.count("\n| `vsag` |") == 5 and write.count("\n| `base` |") == 5
        assert "1 of 50" not in write and "| not reported |" in write and "Equal resources: yes, all 8 runs" in write
        assert "| 13 rebuilds |" in write
        # a candidate without a run on this table is there too
        aging = text.split("### 100k, aging, mini")[1].split("### ")[0]
        assert "-0.0123" in aging and "| `vsag` | - |" in aging and "no counted run" in aging
        assert (
            "Settings runs at 100k on EX63" in text
            and "| picked |" in text
            and "they do not compare the libraries" in text
        )
        import_run.clean.main_drop(out, kit.name, "faiss", "100k", 3, "another is no worse")
        assert "no candidate vsga" in refused(
            lambda: import_run.clean.main_drop(out, kit.name, "vsga", "100k", 3, "typo")
        )
        # --host does not move a run whose HOST file names its host
        import_run.import_clean(kit, "mini", out)
        assert (out / kit.name / "ex63" / "faiss-100k-write-p-r1.json").exists()
        assert not (out / kit.name / "mini" / "faiss-100k-write-p-r1.json").exists()
        dropped = "\n".join(m.clean.render(out, m.library, m.stored_form))
        assert "**dropped after round 3**: another is no worse" in dropped and "0.500 (0.500 to 0.600)" in dropped


def test_a_deleted_row_that_came_back_is_said_in_the_status():
    with tempfile.TemporaryDirectory() as tmp:
        kit, out = clean_kit(tmp), Path(tmp) / "out"
        clean_run(kit, "faiss-100k-write-p-r1", clean_line(violations_deleted_returned=37))
        import_run.import_clean(kit, results=out)
        assert "**returned 37 deleted rows**" in "\n".join(m.clean.render(out, m.library, m.stored_form))


def test_three_spread_runs_ask_for_two_more():
    with tempfile.TemporaryDirectory() as tmp:
        kit, out = clean_kit(tmp), Path(tmp) / "out"
        for r, cpu in enumerate((2.0, 2.3, 2.0), 1):
            clean_run(kit, f"faiss-1m-write-p-r{r}", clean_line(n=1_000_000, cpu=cpu))
        import_run.import_clean(kit, results=out)
        text = "\n".join(m.clean.render(out, m.library, m.stored_form))
        assert (
            "needs rounds 4 and 5 (CPU s per 1,000 ops)" in text and "**varies**" not in text.split("Candidate |")[-1]
        )


def test_the_clean_round_refuses_what_it_must_not_count():
    with tempfile.TemporaryDirectory() as tmp:
        kit, out = clean_kit(tmp), Path(tmp) / "out"
        clean_run(kit, "faiss-100k-write-p-r1", clean_line(result_version=1))
        clean_run(kit, "faiss-100k-write-p-r2", clean_line(), driver="e" * 40)
        clean_run(kit, "faiss-100k-write-p-r3", clean_line(), override="KIT_ANY_CPUS=1")
        clean_run(kit, "faiss-100k-write-p-r4", clean_line(), state=None)
        clean_run(kit, "faiss-100k-write-p-r5", clean_line(n=1_000_000))
        clean_run(kit, "faiss-200k-write-p-r1", None, state="program failed")
        written, skipped = import_run.import_clean(kit, results=out)
        assert not written and len(skipped) == 6
        why = dict(skipped)
        assert "result_version 1" in why["faiss-100k-write-p-r1"] and "pins" in why["faiss-100k-write-p-r2"]
        assert "KIT_" in why["faiss-100k-write-p-r3"] and "not counted" in why["faiss-100k-write-p-r4"]
    # and a line of version 2 is not read by the earlier tables
    assert "clean" in refused(lambda: import_run.refuse_new_version("x", {"result_version": 2}))


def test_summarize_prints_the_own_figures_of_a_version_2_line():
    row = dict(zip(m.summarize.V2_HEAD, m.summarize.v2_row(clean_line(arm="x")), strict=True))
    assert (
        row["own peak MiB"] == "100"
        and row["full cleanups"] == "not measured"
        and row["final drain s / CPU s"] == "1.5 / 0.5"
    )


def test_the_page_warns_above_the_earlier_tables():
    text = m.render(m.load(), m.load_side())
    head, rest = text.split("## Earlier rounds")
    assert "**Warning:" in head and "DiskANN3" in head and "\u2014" not in head
    assert "## Write mix at 1,000,000 vectors" in rest


if __name__ == "__main__":
    for name, fn in list(globals().items()):
        if name.startswith("test_"):
            fn()
    print("ok")
