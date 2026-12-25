"""Made-up rows through summary.py: uv run --no-project python -I test_summary.py [-v]. No library runs, and no figure here is a measurement.

-v also prints what summary says of the places and the drop rule in each made-up case."""

import importlib.util
import json
import subprocess
import sys
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location("summary", HERE / "summary.py")
summary = importlib.util.module_from_spec(spec)
spec.loader.exec_module(summary)
VERBOSE = "-v" in sys.argv[1:]


def row(search_ms=1.0, cpu=1.0, mib=1000, meets=True, kept_mib=0, saves=True):
    """A result line. Its peak memory is mib in the build, the stream, and at the last checkpoint."""
    kib = int(mib * 1024)
    tenth = {"recall": 0.97, "idle_p50_us": search_ms * 1000, "idle_p99_us": search_ms * 2000, "label": "tenth", "op": 1, "mem": {"rss_anon_kib": kib + 100}, "adapter_stats": {}}
    op = {"n": 10, "sched_p50_us": 500, "sched_p99_us": 900, "sched_max_us": 2000, "call_runq_wait_max_us": 0}
    peak = {"anon_kib": kib, "file_kib": 0}
    return {
        "result_version": 2, "setting": 64, "checkpoints": [tenth] * 10, "search_by_tenth": [{"sched_p50_us": search_ms * 1000}] * 10,
        "search": op, "add": op, "update": op, "delete": op, "load_s": 10.0, "cpu_s_per_1000_ops": cpu, "aborted_at_op": 0, "ops_done": 9, "ops": 9,
        "meets_limits": meets, "target_met": True, "probe_not_found": 0, "probe_checked": 1, "late_probe_not_found": 0, "late_probe_checked": 1,
        "vectors_caller_must_keep_bytes_end": kept_mib * 2**20, "size_after_load": 5_000_000 if saves else 0, "size_end": 6_000_000 if saves else 0,
        "maintain": {"drain": {"complete": True, "wall_s": 0, "cpu_s": 0}, "full_cleanups": 0},
        "mem": {
            "driver_before_open": {"rss_anon_kib": 100}, "library_peak_load": peak, "library_peak_save_and_tune": peak, "library_peak_stream": peak,
            "library_end_anon_trimmed_kib": kib,
        },
    }  # fmt: skip


def say(cases, env=None):
    """summary.py on a made-up kit. cases: (name, size) -> {"write": row, "aging": row}; a test that is left out has no run."""
    with tempfile.TemporaryDirectory() as tmp:
        kit = Path(tmp)
        names = []
        for (name, size), tests in cases.items():
            line = f"{name} {size}"
            names.append(f"{name}\t{size}\t{line}\n")
            for test, r in tests.items():
                for i in (1, 2, 3):
                    d = kit / "results" / f"{name}-{size}-{test}-p-r{i}"
                    d.mkdir(parents=True)
                    (d / "RAN").write_text("result\n")
                    (d / "LINE").write_text(line + "\n")
                    (d / "HOST").write_text("made-up\n")
                    (d / "env.txt").write_text("resources: made up\n")
                    (d / "console.txt").write_text("saved after the load: 5000000 bytes in 1.5s\n" if r["size_after_load"] else "")
                    (d / "result.jsonl").write_text(json.dumps(r) + "\n")
        (kit / "names.tsv").write_text("".join(names))
        (kit / "chosen.tsv").write_text("")
        cmd = [sys.executable, "-I", str(HERE / "summary.py"), tmp, str(kit / "names.tsv"), "drv", "adp", str(kit / "chosen.tsv")]
        done = subprocess.run(cmd, capture_output=True, text=True, env=env)
        assert done.returncode == 0, done.stderr
        return done.stdout


def part(text, heading):
    """One section of the output, from its heading to the next."""
    at = text.index(heading)
    end = text.find("\n##", at + len(heading))
    return text[at : None if end < 0 else end]


def show(title, text):
    if VERBOSE:
        print(f"===== {title}\n{text.strip()}\n")


def both(**kw):
    return {"write": row(**kw), "aging": row(**kw)}


def scores(**names):
    """name -> (search, CPU, peak, score) from (score, peak)."""
    return {n.replace("_", "-"): (0, 0, peak, score) for n, (score, peak) in names.items()}


def placed(s, count):
    return [n for n, _ in summary.places(s, count)]


def test_tie_chain():
    # b is within 10% of a and c within 10% of b, not of a: the best one left decides who is equal, so the chain does not carry over
    s = scores(faiss=(1.00, 900), vsag=(1.09, 800), qdrant=(1.18, 700), rabitq=(2.0, 100))
    assert placed(s, 4) == ["vsag", "faiss", "qdrant", "rabitq"], placed(s, 4)
    assert placed(s, 3) == ["vsag", "faiss", "qdrant"]


def test_three_versions_near_the_top():
    s = scores(tiervec=(1.00, 500), tiervec_a=(1.01, 400), tiervec_b=(1.02, 300), faiss=(2.0, 900), vsag=(3.0, 900))
    # two versions at most; the lead then takes the place of the second one
    assert placed(s, 4) == ["tiervec-b", "tiervec", "faiss", "vsag"], placed(s, 4)
    assert placed(s, 3) == ["tiervec-b", "tiervec", "faiss"]
    # a lead far behind still has a place, instead of the second version, and the library keeps its own
    far = scores(tiervec=(5.0, 500), tiervec_a=(1.0, 400), tiervec_b=(1.05, 300), faiss=(2.0, 900), vsag=(3.0, 900))
    assert placed(far, 3) == ["tiervec-b", "tiervec", "faiss"], placed(far, 3)
    # one version placed, the only library last: the library stays
    one = scores(tiervec=(9.0, 500), tiervec_a=(1.0, 400), faiss=(2.0, 900))
    assert placed(one, 2) == ["tiervec", "faiss"], placed(one, 2)
    # a lead that is not in the order (it fails a limit) is not forced in
    del far["tiervec"]
    assert placed(far, 3) == ["tiervec-b", "tiervec-a", "faiss"]


def test_lead_fails_a_limit():
    cases = {("tiervec", "100k"): both(meets=False, mib=100), ("tiervec-a", "100k"): both(mib=500), ("faiss", "100k"): both(search_ms=2, mib=600)}
    out = part(say(cases), "### Places in the database test from 100k")
    show("the lead fails a limit", out)
    assert "Not in the order: tiervec: does not meet every limit." in out
    assert "**The lead fails a limit.**" in out and "Places (both views): tiervec-a, faiss." in out


def test_dropped_at_100k_with_1m_rows():
    # vsag is worse than faiss in every measure at 100k (dropped), and has 1m rows from an early start
    sizes = {"tiervec": dict(search_ms=1.0, cpu=1.0, mib=1000), "faiss": dict(search_ms=0.9, cpu=0.9, mib=900), "vsag": dict(search_ms=3, cpu=3, mib=3000)}
    cases = {(n, size): both(**kw) for n, kw in sizes.items() for size in ("100k", "1m")}
    cases["vsag", "1m"] = both(search_ms=0.1, cpu=0.1, mib=10)  # the best of all at 1m, and still in no ranking
    out = say(cases)
    show("dropped at 100k, with 1m rows: drop rule and places at 1m", part(out, "### Drop rule at 1m") + part(out, "### Places in the database test from 1m"))
    assert "| vsag | **dropped**: tiervec beats it in both tests |" in part(out, "### Drop rule at 100k")
    assert "## 1m, write stream" in out and "| | tiervec | faiss | vsag (dropped at 100k) |" in part(out, "## 1m, write stream")
    assert "| vsag | dropped at 100k: shown, in no ranking |" in part(out, "### Drop rule at 1m")
    assert "| faiss | stays |" in part(out, "### Drop rule at 1m"), "a candidate dropped at 100k drops nobody at 1m"
    places = part(out, "### Places in the database test from 1m")
    assert "Not in the order: vsag (dropped at 100k)." in places and "Places (both views): faiss, tiervec." in places
    assert "Dropped at 100k, one a line in `dropped-100k.txt` once this is final: vsag." in out and "**Not final**" not in places
    assert "- vsag: dropped at 100k, no more runs asked" in out and "vsag (dropped at 100k) |" in part(out, "### Memory at 1m")


def test_missing_aging_run():
    cases = {("tiervec", "100k"): both(), ("faiss", "100k"): both(search_ms=2), ("vsag", "100k"): {"write": row()}}
    out = part(say(cases), "### Places in the database test from 100k")
    show("a missing aging run", out)
    assert "**Not final**, nothing is picked from an unfinished step: runs are due for vsag." in out
    assert "vsag: waits: no aging run." in out and "Places (both views): tiervec, faiss." in out


def test_1m_is_not_final_while_100k_runs_are_due():
    cases = {(n, size): both() for n in ("tiervec", "faiss") for size in ("100k", "1m")}
    cases["faiss", "100k"] = {"write": row()}
    places = part(say(cases), "### Places in the database test from 1m")
    assert "**Not final**, nothing is picked from an unfinished step: runs are due for faiss (100k)." in places, places


def test_kept_vectors_change_the_places():
    cases = {("tiervec", "100k"): both(mib=500), ("rabitq", "100k"): both(mib=100, kept_mib=2000), ("faiss", "100k"): both(mib=300)}
    out = say(cases)
    places = part(out, "### Places in the database test from 100k")
    show("kept vectors: the two views", part(out, "### Memory at 100k") + places)
    assert "**The two views differ.** Without the kept vectors: rabitq, faiss, tiervec. With them: faiss, tiervec, rabitq." in places


def test_memory_and_save():
    cases = {("tiervec", "100k"): both(mib=500), ("diskann3", "100k"): both(mib=300, saves=False)}
    out = say(cases)
    show("memory, save, and open", part(out, "### Memory at 100k") + part(out, "### Save and open at 100k"))
    assert "| tiervec | 500 | 500 | 500 | 1000 | 500 | 0 |" in out
    assert "| tiervec | 1.5 | 5.0 | 6.0 | not measured by the driver |" in out
    assert "| diskann3 | cannot save | cannot save | cannot save | cannot save |" in out


def test_own_memory_limit_of_one_library():
    env = {"MEM_1m_aging": "5", "MEM_1m_aging_rabitq": "8"}
    got = summary.os.environ.copy()
    summary.os.environ.update(env)
    try:
        read = summary.as_table_claim("rabitq", f"memory.max {8 * 2**30}, memory_gb 8, expect_gb 3", "1m", "aging")
        assert read == f"memory.max {5 * 2**30}, memory_gb 5, expect_gb 3", read
        assert summary.as_table_claim("faiss", "memory_gb 8", "1m", "aging") == "memory_gb 8"  # not its limit: stays apart
        assert summary.as_table_claim("rabitq", "memory_gb 8.0, expect_gb 3", "1m", "aging") == "memory_gb 5, expect_gb 3"
        assert summary.as_table_claim("faiss", "memory_gb 5.0, expect_gb 3", "1m", "aging") == "memory_gb 5, expect_gb 3"
    finally:
        summary.os.environ.clear()
        summary.os.environ.update(got)


for name, test in list(globals().items()):
    if name.startswith("test_"):
        test()
        print(f"ok {name}")
