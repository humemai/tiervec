"""Tests of the kit's scripts on made-up data: uv run --no-project --with pytest pytest test_kit.py"""

import json
import struct
import subprocess
import sys
from pathlib import Path

import heat
import order
import pytest
import summary

HERE = Path(__file__).parent
LIBS = "diskann3 faiss-flat faiss hnswlib jvector lance lucene ngt qdrant rabitq scann svs usearch vsag".split()
HEAVY = "lucene jvector svs scann".split()


def row(**over):
    mem = {f"library_peak_{p}": {"total_kib": 1024 * 100} for p in summary.PHASES}
    op = {"n": 10, "p50_us": 700, "p99_us": 1500, "sched_p50_us": 1000, "sched_p99_us": 2000, "sched_max_us": 3000}
    r = {
        "checkpoints": [{"recall": 0.98, "idle_p50_us": 500, "idle_p99_us": 900}],
        "search": op, "add": op, "update": op, "delete": op, "mem": mem, "cpu_s_per_1000_ops": 1.0, "load_s": 5.0,
        "size_end": 1e6, "probe_not_found": 0, "violations_deleted_returned": 0, "recall_min": 0.98,
        "aborted_at_op": 0, "ops_done": 10, "ops": 10, "target_met": True,
    }  # fmt: skip
    return r | over


def run(results, label, result=None, ran="result"):
    d = results / label
    d.mkdir()
    (d / "RAN").write_text(ran + "\n")
    if result:
        (d / "result.jsonl").write_text(json.dumps(result) + "\n")


def plain(text):
    return text.replace("\u00a0", " ")


def test_halves_split_the_heavy_libraries_and_keep_every_library():
    for groups in order.rounds(LIBS, HEAVY, "1m"):
        assert sorted(x for g in groups for x in g) == sorted(LIBS)
        assert [len(set(g) & set(HEAVY)) for g in groups] == [2, 2]
        assert abs(len(groups[0]) - len(groups[1])) <= 1
    assert all(len(g) == 1 and len(g[0]) == len(LIBS) for g in order.rounds(LIBS, HEAVY, "100k"))


def test_missed_limits_and_events_are_shown(tmp_path):
    run(tmp_path, "a-100k-write-r1", row(recall_min=0.9))
    run(tmp_path, "b-100k-write-r1", ran="killed by the memory limit")
    text, due = summary.full_table(summary.counted([tmp_path]), ["a", "b", "c"], "100k", "write")
    text = plain(text)
    assert "recall below 0.95" in text and "killed by the memory limit" in text and "| c | 0 | none | not run |" in text
    assert "| b | 1 (0 with a result) | none | killed by the memory limit |" in text
    assert due[0] == "a-100k-write-r2 a-100k-write-r3"


def test_vectors_left_with_the_test_program_are_counted():
    marks = [{"recall": 1.0}, *({"recall": 1.0, "adapter_stats": {"borrowed_bytes": x << 20}} for x in (30, 50, 40))]
    r = row(
        checkpoints=marks,
        adapter_stats_load={"borrowed_bytes": 20 << 20},
        adapter_stats_end={"borrowed_bytes": 40 << 20},
    )
    r["mem"]["library_end_trimmed"] = {"total_kib": 1024 * 60}
    assert summary.at_end(r) == 100
    assert summary.peak("load")(r) == 120 and summary.peak(*summary.PHASES)(r) == 150
    assert summary.peak("load")(row()) == 100


def test_only_a_limit_missed_in_some_runs_asks_for_five(tmp_path):
    for i, (load, recall) in enumerate(((5.0, 0.98), (5.0, 0.98), (6.0, 0.94)), 1):
        run(tmp_path, f"a-1m-aging-r{i}", row(load_s=load))
        run(tmp_path, f"b-1m-aging-r{i}", row(recall_min=recall))
        run(tmp_path, f"c-1m-aging-r{i}", row(recall_min=0.9))
    full, due = summary.full_table(summary.counted([tmp_path]), ["b", "c", "a"], "1m", "aging")
    assert due == ["b-1m-aging-r4 b-1m-aging-r5"]
    full = plain(full)
    assert "| b | 3 | none | recall below 0.95 (1 of 3 runs) |" in full
    assert "| c | 3 | none | recall below 0.95 |" in full
    assert full.index("| a |") < full.index("| b |")  # a library that met every limit comes first


def test_the_short_table_has_both_tests_and_a_library_passes_only_with_both(tmp_path):
    for i in (1, 2, 3):
        for lib, write, aging in (("a", 0.9, 0.98), ("b", 0.98, 0.98), ("c", 0.98, None)):
            run(tmp_path, f"{lib}-1m-write-r{i}", row(recall_min=write))
            if aging:
                run(tmp_path, f"{lib}-1m-aging-r{i}", row(recall_min=aging))
    lines = plain(summary.short_table(summary.counted([tmp_path]), ["a", "b", "c"], "1m")).splitlines()
    assert lines[0].count("write-heavy: ") == lines[0].count("sliding window: ") == 4
    assert [x.split(" | ")[0] for x in lines[2:]] == ["| b", "| a", "| c"]
    assert lines[2].startswith("| b | yes |") and lines[2].endswith("| 3 + 3 | none |")
    assert lines[3].startswith("| a | no |") and lines[3].endswith("| 3 + 3 | write-heavy: recall below 0.95 |")
    assert lines[4].startswith("| c | no |") and lines[4].endswith("| 3 + 0 | sliding window: not run |")


def test_a_stream_that_ended_before_its_first_search_is_shown_after_the_others(tmp_path):
    none = {"n": 0}
    for i in (1, 2, 3):
        run(tmp_path, f"a-1m-write-r{i}", row(search=none, add=none, update=none, delete=none, ops_done=0))
        run(tmp_path, f"b-1m-write-r{i}", row(recall_min=0.9))
    full, _ = summary.full_table(summary.counted([tmp_path]), ["a", "b"], "1m", "write")
    assert "stream not finished" in plain(full)
    assert full.index("| b |") < full.index("| a |")


def test_several_folders_are_read_as_one_and_a_label_counted_twice_is_an_error(tmp_path):
    old, new = tmp_path / "old", tmp_path / "new"
    old.mkdir()
    new.mkdir()
    run(old, "a-100k-write-r1", row())
    run(new, "b-100k-write-r1", row())
    (new / "a-100k-write-r1").mkdir()  # there, but without a counted run
    runs = summary.counted([old, new])
    assert runs["a-100k-write-r1"].parent == old and runs["b-100k-write-r1"].parent == new
    (new / "a-100k-write-r1" / "RAN").write_text("result\n")
    with pytest.raises(SystemExit, match="two folders"):
        summary.counted([old, new])


def test_tables_go_between_their_markers(tmp_path):
    results = tmp_path / "results"
    results.mkdir()
    run(results, "a-100k-write-r1", row())
    pages = {"table": tmp_path / "README.md", "full": tmp_path / "results.md"}
    names = {"table": ["100k", "1m"], "full": [f"{s}-{t}" for s, t in summary.TESTS]}
    for kind, page in pages.items():
        page.write_text("".join(f"<!-- {kind}:{x} -->\nold\n<!-- /table -->\n" for x in names[kind]))
    (tmp_path / "s.tsv").write_text("a\ta\t{}\treference\n")
    summary.main(
        [str(results), "--settings", str(tmp_path / "s.tsv"), *[x for p in pages.values() for x in ("--into", str(p))]]
    )
    text, full = (plain(p.read_text()) for p in pages.values())
    assert "old" not in text + full
    assert "| a (reference) | no | 0.9800 |" in text and "| a (reference) | 1 | none | none | 0.9800 |" in full
    twice = pages["full"].read_text().replace("full:1m-aging", "full:1m-write")  # one table twice, another one missing
    for wrong in ("no place", twice):
        pages["full"].write_text(wrong)
        with pytest.raises(SystemExit, match="needs one place"):
            summary.main([str(results), "--settings", str(tmp_path / "s.tsv"), "--into", str(pages["full"])])


def test_scored_and_effort_queries_must_not_overlap(tmp_path):
    for name, rows in (("pool", 20), ("queries", 20)):
        (tmp_path / name).write_bytes(struct.pack("<II", rows, 4) + bytes(rows * 16))
    base = [sys.executable, "-I", str(HERE / "data.py"), "--pool", str(tmp_path / "pool"), "--queries", str(tmp_path / "queries"),
            "--start", "0", "--rows", "20"]  # fmt: skip
    assert subprocess.run([*base, "--scored", "0:10", "--effort", "10:10"]).returncode == 0
    assert subprocess.run([*base, "--scored", "0:10", "--effort", "5:10"]).returncode != 0


def test_heat_up_to_five_percent_counts_and_is_shown_above_one(tmp_path):
    result = tmp_path / "result.jsonl"
    result.write_text(json.dumps({"stream_start_unix_s": 0}) + "\n")
    for throttled_ms, code in ((4000, 0), (6000, 1)):
        (tmp_path / "heat.tsv").write_text(f"0\t0\n100\t{throttled_ms}\n")
        assert heat.main([str(tmp_path / "heat.tsv"), str(result)]) == code
    run(tmp_path, "a-100k-write-r1", row())
    (tmp_path / "a-100k-write-r1" / "env.txt").write_text(
        "package throttled in the measured time: 2.0 s of 80.0 s (2.50%)\n"
    )
    assert summary.heat(summary.counted([tmp_path]), "a", "100k", "write") == "2.5%"


def test_runs_of_different_lines_are_not_mixed_and_trials_are_left_out(tmp_path):
    for i, line in ((1, "a x"), (2, "a y")):
        run(tmp_path, f"a-100k-write-r{i}", row())
        (tmp_path / f"a-100k-write-r{i}" / "LINE").write_text(line)
    text, due = summary.full_table(summary.counted([tmp_path]), ["a"], "100k", "write")
    assert "not comparable" in plain(text) and len(due) == 1 and "(r1, r2): run the older ones again" in due[0]
    (tmp_path / "a-100k-write-r2" / "env.txt").write_text("KIT overrides: KIT_ANY_MEM \n")
    text, due = summary.full_table(summary.counted([tmp_path]), ["a"], "100k", "write")
    assert "not comparable" not in text and due == ["a-100k-write-r2 a-100k-write-r3"]


def test_a_run_whose_searches_waited_for_the_disk_is_due_again(tmp_path):
    for i, waited in ((1, 1), (2, 2), (3, 0)):
        run(
            tmp_path,
            f"a-100k-write-r{i}",
            row(search=row()["search"] | {"n": 1000, "over_2ms_with_major_fault": waited}),
        )
    _, due = summary.full_table(summary.counted([tmp_path]), ["a"], "100k", "write")
    assert due == ["a-100k-write-r2"]
    d = tmp_path / "a-100k-write-r2"
    (d / "RAN").write_text("a deleted row came back\n")  # the library's own failure is counted all the same
    assert d.name in summary.counted([tmp_path])
    (d / "RAN").write_text("result\n")
    assert d.name not in summary.counted([tmp_path])
    (d / "env.txt").write_text("driver exit 0; memory.events: low 0 high 0 max 0 oom 0 \n")
    assert d.name not in summary.counted([tmp_path])
    (d / "env.txt").write_text(
        "driver exit 0; memory.events: low 0 high 0 max 7 oom 0 \n"
    )  # it was at its own memory limit
    assert d.name in summary.counted([tmp_path])


def test_a_library_passes_only_with_the_very_file_that_was_checked(tmp_path):
    text = (HERE / "run_ab.sh").read_text()
    start = text.index("passed() {")
    function = text[start : text.index("\n}\n", start) + 3]
    script = f'declare -A ADAPTER=([x]=x); BUILD={tmp_path}; so_of() {{ echo "{tmp_path}/x.so"; }}\n{function}passed x'

    def passed():
        return subprocess.run(["bash", "-c", script]).returncode == 0

    assert not passed()  # the build failed: neither file is there
    (tmp_path / "x.so").write_text("library")
    assert not passed()
    (tmp_path / "passed").mkdir()
    done = subprocess.run(["sha256sum"], input=b"library", capture_output=True, check=True).stdout.decode()
    (tmp_path / "passed" / "x").write_text(done)
    assert passed()
    (tmp_path / "x.so").write_text("another build")
    assert not passed()
