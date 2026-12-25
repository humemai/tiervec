"""Made-up rows through summary.py: uv run --no-project python -I test_summary.py [-v]. No library runs, and no figure here is a measurement.

-v also prints what summary says of the places and the drop rule in each made-up case."""

import importlib.util
import json
import re
import struct
import subprocess
import sys
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location("summary", HERE / "summary.py")
summary = importlib.util.module_from_spec(spec)
spec.loader.exec_module(summary)
VERBOSE = "-v" in sys.argv[1:]


def row(search_ms=1.0, cpu=1.0, mib=1000, meets=True, kept_mib=0, saves=True, mapped_mib=0, at_target=1.0):
    """A result line. Its anonymous memory is mib, and its mapped file pages mapped_mib, in the build, the stream, and in normal use at the end. At equal
    recall at the end a search costs at_target times what it cost at the effort of the run."""
    kib, mapped = int(mib * 1024), int(mapped_mib * 1024)
    tenth = {"recall": 0.97, "idle_p50_us": search_ms * 1000, "idle_p99_us": search_ms * 2000, "label": "tenth", "op": 1, "quiet_wait_s": 0.5, "library": {"anon_kib": kib, "file_kib": mapped, "total_kib": kib + mapped}, "adapter_stats": {}}
    op = {"n": 10, "sched_p50_us": 500, "sched_p99_us": 900, "sched_max_us": 2000, "call_runq_wait_max_us": 0}
    peak = {"anon_kib": kib, "file_kib": mapped, "total_kib": kib + mapped}
    return {
        "result_version": 3, "setting": 64,
        "equal_recall_end": {"target_met": True, "used": {"p50_us": 400}, "hi": {"p50_us": 400}, "p50_us_at_target": search_ms * 1000 * at_target},
        "open_s": None, "load_cpu_s": 3.0, "live_files": {"end_bytes": None, "peak_bytes_sampled": None, "reason": "no file seen"},
        "cpu": {"sampler_thread_s": 0.5, "idle_polls_s": 0.25, "idle_polls_taken_out": True},
        "load_flush_s": None, "disk_io": {k: {"write_bytes": 3_000_000, "cancelled_write_bytes": 1_000_000} for k in ("load", "save", "stream", "save_end")},
        "cgroup_stream": {k: {"cpu_stat": {"throttled_usec": v}} for k, v in (("start", 1_000_000), ("end", 3_500_000))}, "checkpoints": [tenth] * 10, "search_by_tenth": [{"sched_p50_us": search_ms * 1000}] * 10,
        "search": op, "add": op, "update": op, "delete": op, "load_s": 10.0, "cpu_s_per_1000_ops": cpu, "aborted_at_op": 0, "ops_done": 9, "ops": 9,
        "meets_limits": meets, "target_met": True, "probe_not_found": 0, "probe_checked": 1, "late_probe_not_found": 0, "late_probe_checked": 1,
        "vectors_caller_must_keep_bytes_end": kept_mib * 2**20, "size_after_load": 5_000_000 if saves else 0, "size_end": 6_000_000 if saves else 0,
        "maintain": {"drain": {"complete": True, "wall_s": 0, "cpu_s": 0}, "full_cleanups": 0},
        "mem": {
            "driver_before_open": {"rss_anon_kib": 100, "rss_file_kib": 50}, **{f"library_peak_{p}": peak for p in ("load", "save", "tune", "stream", "end")},
            "library_end_anon_trimmed_kib": kib, "library_end": peak, "library_end_trimmed": peak,
        },
    }  # fmt: skip


def say(cases, env=None):
    """summary.py on a made-up kit. cases: (name, size) -> {"write": row, "aging": row}; a test that is left out has no run. Instead of a row, a list of
    three: one for each run, a row or the text of a run without a result (RAN)."""
    with tempfile.TemporaryDirectory() as tmp:
        kit = Path(tmp)
        names = []
        for (name, size), tests in cases.items():
            line = f"{name} {size}"
            names.append(f"{name}\t{size}\t{line}\n")
            for test, r in tests.items():
                for i, one in enumerate(r if isinstance(r, list) else [r] * (5 if size == "100k" else 3), 1):
                    d = kit / "results" / f"{name}-{size}-{test}-p-r{i}"
                    d.mkdir(parents=True)
                    failed = isinstance(one, str)
                    (d / "RAN").write_text(f"{one if failed else 'result'}\n")
                    (d / "LINE").write_text(line + "\n")
                    (d / "HOST").write_text("made-up\n")
                    (d / "env.txt").write_text("resources: made up\n")
                    (d / "console.txt").write_text("error: boom in the last step\nCLEAN FAIL x: no result row\n" if failed and one == "program failed" else "" if failed or not one["size_after_load"] else "saved after the load: 5000000 bytes in 1.5s\n")
                    (d / "result.jsonl").write_text("" if failed else json.dumps(one) + "\n")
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
    assert "Not in the order: tiervec: two or more runs of the write and the aging test miss a limit." in out
    assert "**The lead fails a limit**" in out and "**Places: tiervec-a, faiss.**" in out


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
    assert "Not in the order: vsag (dropped at 100k)." in places and "**Places: faiss, tiervec.**" in places
    assert "Dropped at 100k, one a line in `dropped-100k.txt` once this is final: vsag." in out and "**Not final**" not in places
    assert "- vsag: dropped at 100k, no more runs asked" in out and "vsag (dropped at 100k) |" in part(out, "### Memory at 1m")


def test_missing_aging_run():
    cases = {("tiervec", "100k"): both(), ("faiss", "100k"): both(search_ms=2), ("vsag", "100k"): {"write": row()}}
    out = part(say(cases), "### Places in the database test from 100k")
    show("a missing aging run", out)
    assert "**Not final**, nothing is picked from an unfinished step: runs are due for vsag." in out
    assert "vsag: waits: no aging run." in out and "**Places: tiervec, faiss.**" in out


def test_the_limits_threshold():
    """One numeric miss stays, two in one test are out, one crash or deleted row is out: the same for the lead and a library."""
    ok, miss = row(), row(meets=False)
    scenarios = {
        "one numeric miss": ({"write": [miss, ok, ok], "aging": ok}, None),
        "two misses in one test": ({"write": [miss, miss, ok], "aging": ok}, "two or more runs of the write test miss a limit"),
        "one miss in each test": ({"write": [miss, ok, ok], "aging": [ok, miss, ok]}, None),
        "one crash": ({"write": ok, "aging": [ok, "program failed", ok]}, "a run crashed, was killed by its memory limit, or returned a deleted row"),
        "one memory kill": ({"write": ["killed by the memory limit", ok, ok], "aging": ok}, "a run crashed, was killed by its memory limit, or returned a deleted row"),
        "one deleted row": ({"write": ok, "aging": [ok, ok, "a deleted row came back"]}, "a run crashed, was killed by its memory limit, or returned a deleted row"),
    }  # fmt: skip
    for title, (tests, why) in scenarios.items():
        for who in ("tiervec", "faiss"):
            other = "faiss" if who == "tiervec" else "tiervec"
            out = say({(who, "100k"): tests, (other, "100k"): both(search_ms=2), ("vsag", "100k"): both(search_ms=3, mib=3000)})
            places = part(out, "### Places in the database test from 100k")
            drops = part(out, "### Drop rule at 100k")
            show(f"{title}: {who}", part(places, "### Places")[-900:])
            placed_line = next(x for x in places.splitlines() if x.startswith("**Places:"))
            if why is None:
                assert who in placed_line, (title, who, places)
                assert "misses a limit**" in places and f"| {who} | **dropped**" not in drops, (title, who, places, drops)
                assert "**The lead fails a limit**" not in places
            else:
                assert who not in placed_line and f"{who}: {why}" in places, (title, who, places)
                assert f"| {who} | **dropped**: {why} |" in drops, (title, who, drops)
                assert ("**The lead fails a limit**" in places) == (who == "tiervec"), (title, who, places)
                assert "Dropped at 100k, one a line in `dropped-100k.txt` once this is final: " in places and who in places.split("once this is final: ")[1].split("\n")[0]


def test_a_miss_drops_nobody():
    # the better one has one numeric miss: it keeps its place and drops nobody
    ok, miss = row(), row(meets=False)
    out = say({("faiss", "100k"): {"write": [miss, ok, ok], "aging": ok}, ("vsag", "100k"): both(search_ms=3, cpu=3, mib=3000)})
    assert "| vsag | stays |" in part(out, "### Drop rule at 100k"), out


def test_a_library_always_has_a_place():
    # the lead beats every library in every measure
    cases = {("tiervec", "100k"): both(search_ms=0.1, cpu=0.1, mib=100), ("faiss", "100k"): both(), ("vsag", "100k"): both(search_ms=3, mib=3000)}
    out = say(cases)
    places = part(out, "### Places in the database test from 100k")
    assert "| faiss | **dropped**" in part(out, "### Drop rule at 100k")
    assert "**Places: tiervec, faiss.**" in places and "stays in the order as the first other library" in places, places
    assert "once this is final: vsag." in places, places


def test_100k_is_not_final_before_all_five_runs():
    three = {"write": [row()] * 3, "aging": row()}
    out = say({("tiervec", "100k"): both(), ("faiss", "100k"): three})
    assert "runs are due for faiss." in out and "- faiss: 3 of its 5 runs, 2 to go" in out, out
    assert "3 runs are enough" not in out


def test_1m_is_not_final_while_100k_runs_are_due():
    cases = {(n, size): both() for n in ("tiervec", "faiss") for size in ("100k", "1m")}
    cases["faiss", "100k"] = {"write": row()}
    places = part(say(cases), "### Places in the database test from 1m")
    assert "**Not final**, nothing is picked from an unfinished step: runs are due for faiss (100k)." in places, places


def test_kept_vectors_change_the_places():
    cases = {("tiervec", "100k"): both(mib=500), ("rabitq", "100k"): both(mib=100, cpu=0.9, kept_mib=2000), ("faiss", "100k"): both(mib=300)}
    out = say(cases)
    places = part(out, "### Places in the database test from 100k")
    show("kept vectors: the two views", part(out, "### Memory at 100k") + places)
    assert "**Places: faiss, tiervec, rabitq.**" in places and "would be: rabitq, faiss, tiervec." in places


def test_mapped_files_count_and_are_named():
    # qdrant holds little anonymous memory and maps much: it wins only on the anonymous figure
    cases = {("tiervec", "100k"): both(mib=500, search_ms=2), ("faiss", "100k"): both(mib=300, search_ms=1.2), ("qdrant", "100k"): both(mib=100, mapped_mib=900),
             ("vsag", "100k"): both(mib=600, search_ms=1.3), ("diskann3", "100k"): both(mib=700, search_ms=1.3)}  # fmt: skip
    out = say(cases)
    places = part(out, "### Places in the database test from 100k")
    show("mapped files", part(out, "### Memory at 100k") + places)
    assert "| qdrant | 1000 | 1000 | 1000 | 1000 | 2000 | 1000 | 100 | 0 |" in out, part(out, "### Memory at 100k")
    assert "**Places: faiss, tiervec, vsag, diskann3.**" in places, places
    # only those that would go in or out are named, not those that would only change places
    assert "**Decided in the database test under equal memory: diskann3, qdrant, vsag.**" in places, places
    # without mapped files nobody is named
    plain = say({("tiervec", "100k"): both(mib=500), ("faiss", "100k"): both(mib=300)})
    assert "Decided in the database test under equal memory" not in plain


def test_pick_names_what_the_anonymous_figure_would_change():
    spec = importlib.util.spec_from_file_location("pick", HERE / "pick.py")
    pick = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(pick)

    def settings_run(mib, mapped_mib):
        r = row(mib=mib, mapped_mib=mapped_mib)
        r["violations_deleted_returned"], r["maintain"]["error"] = 0, None
        return r

    # a version of another design qualifies only when it beats base somewhere: here only in the anonymous memory, not with the pages it maps
    runs = [("base", settings_run(500, 0)), ("mapped", settings_run(100, 900))]
    design = {"base": "segments", "mapped": "bulk"}
    large = {v: (0.97, 1.0, 1.0, 10, 500) for v in design}
    ranked = pick.rank_versions(runs, {v: (0.97, 1.0) for v in design}, large)
    assert pick.entered(pick.by_design(ranked, design, runs, large), design, 5) == ["base"]
    note = pick.anonymous_note(ranked, design, runs, large, 5)
    assert note.startswith("Pick of the versions: mapped decided in the database test under equal memory"), note
    assert pick.MEMORY == "total_kib"
    assert pick.anonymous_note(ranked[:1], design, runs[:1], large, 5) == ""


def test_memory_and_save():
    cases = {("tiervec", "100k"): both(mib=500), ("diskann3", "100k"): both(mib=300, saves=False)}
    out = say(cases)
    show("memory, save, and open", part(out, "### Memory at 100k") + part(out, "### Save and open at 100k"))
    assert "| tiervec | 500 | 500 | 500 | 500 | 1000 | 500 | 500 | 0 |" in out
    assert "| tiervec | 1.5 | 5.0 | 6.0 | measured in the database test |" in out
    assert "| diskann3 | cannot save | cannot save | cannot save | cannot save |" in out


def timed_run(oom, oom_kill, rc, stop=False, older=False, throttle_ms=0, counter=True):
    """timed() of run_ab.sh, its own text, around a made-up run that raises memory.events by these counts and ends with rc. Returns (exit, RAN)."""
    function = re.search(r"^timed\(\) \{.*?^\}$", (HERE / "run_ab.sh").read_text(), re.M | re.S).group(0)
    with tempfile.TemporaryDirectory() as tmp:
        d = Path(tmp)
        (d / "heat.py").write_bytes((HERE / "heat.py").read_bytes())
        if counter:
            (d / "heat").write_text("100\n")
        (d / "cg").mkdir()
        (d / "cg" / "memory.events").write_text("low 0\nhigh 0\nmax 0\noom 1\noom_kill 1\n")  # counts from before the run do not count
        (d / "run.sh").write_text(f"""set -euo pipefail
KIT_HEAT_FILE={tmp}/heat
R={tmp} HERE={tmp} cg={tmp}/cg OUT=x HOST_LABEL=h DRIVER_SHA=d ADAPTERS_SHA=a allowed=0 CORE=p WORK={tmp} D=/dev/null EXTRA=()
refuse() {{ echo "$1" >&2; exit "${{2:-4}}"; }}
fail() {{ refuse "$1" "${{2:-3}}"; }}
so_of() {{ echo /dev/null; }}; version_3() {{ :; }}; in_work() {{ :; }}; watch_load() {{ :; }}; snap() {{ :; }}; other_cores() {{ :; }}; deleted_back() {{ return 1; }}
run_one() {{
    printf 'oom %s\\noom_kill %s\\n' {1 + oom} {1 + oom_kill} > {tmp}/cg/memory.events
    {'kill -TERM $$' if stop else ':'}
    printf '{{"stream_start_unix_s":%s}}\\n' "$(date +%s.%N)" >> {tmp}/result.jsonl
    sleep 1
    [ ! -f {tmp}/heat ] || echo $((100 + {throttle_ms})) > {tmp}/heat
    return {rc}
}}
{function}
timed line name params 2
""")
        if older:  # a counted run of this label made with another line
            (d / "RAN").write_text("result\n")
            (d / "LINE").write_text("older line\n")
            (d / "result.jsonl").write_text("older\n")
            (d / "console.txt").write_text("said before\n")
        done = subprocess.run(["bash", str(d / "run.sh")], capture_output=True, text=True)
        ran = (d / "RAN").read_text().strip() if (d / "RAN").exists() else None
        if older:
            kept = list((d / "results" / "old").glob("x-*/result.jsonl"))
            assert len(kept) == 1 and kept[0].read_text() == "older\n" and "stream_start" in (d / "result.jsonl").read_text(), (done, kept)
        return done.returncode, ran


def data_step(peer=None, peer_run=False, local_run=False, after=False, pool_rows=40):
    """OUT=data of a copy of the kit, with data.py replaced by one that checks nothing and small files as the pool and the queries. peer: f(name, this
    host's text) -> peers/mini/data/<name> for OK and FILES. after: the peer comes after this host's check has passed.
    Returns (exit, results/data/OK or None, what it printed, whether a run would still take the check)."""
    disk = Path.home() / "build-scratch"  # WORK may not be in memory, where /tmp often is
    with tempfile.TemporaryDirectory(dir=disk if disk.is_dir() else "/var/tmp") as tmp:
        kit = Path(tmp) / "kit"
        kit.mkdir()
        files = ["README.txt", "config.env", "run_ab.sh", "data.py", "heat.py", "order.py", "pick.py", "pins.sh", "second.tsv", "settings.tsv", "summary.py", "warm.py"]
        for f in [*files, "versions.tsv", "tiervec-aging.tsv", "tiervec-1m.tsv"]:
            (kit / f).write_bytes((HERE / f).read_bytes())
        (kit / "data.py").write_text("print('checked')\n")
        sums = subprocess.run(["sha256sum", *files], cwd=kit, capture_output=True, text=True, check=True).stdout
        (kit / "SHA256SUMS").write_text(sums)
        env = {k: v for k, v in summary.os.environ.items() if not k.startswith("KIT_")}
        env |= {"OUT": "data", "KIT_WORK": str(Path(tmp) / "work")}
        # a pool of 40 rows of 2 numbers, of which the kit uses rows 10 to 29
        (Path(tmp) / "pool.bin").write_bytes(struct.pack("<II", 40, 2) + (bytes(range(256)) * 2)[: pool_rows * 8])
        (Path(tmp) / "queries.bin").write_text("queries")
        env |= {"KIT_POOL_SOURCE": str(Path(tmp) / "pool.bin"), "KIT_QUERIES_SOURCE": str(Path(tmp) / "queries.bin"), "KIT_NEW_START": "10", "KIT_NEW_ROWS": "20"}

        def run():
            done = subprocess.run(["bash", str(kit / "run_ab.sh")], capture_output=True, text=True, env=env)
            ok = kit / "results" / "data" / "OK"
            return done.returncode, ok.read_text() if ok.exists() else None, done.stdout + done.stderr

        def a_run(folder):
            (kit / folder / "faiss-100k-write-p-r1").mkdir(parents=True)
            (kit / folder / "faiss-100k-write-p-r1" / "RAN").write_text("result\n")

        def still_checked():
            """data_checked of run_ab.sh, its own text: what truth-* and every main run ask."""
            text = (kit / "run_ab.sh").read_text()
            functions = text[text.index("data_line() {") : text.index("\n", text.index("data_checked() {"))]
            script = f'set -a; . ./config.env; set +a; HERE={kit}\n{functions}\ndata_checked'
            done = subprocess.run(["bash", "-c", f'refuse() {{ echo "$1"; exit 4; }}\n{script}'], cwd=kit, env=env, capture_output=True, text=True)
            # when it refuses for another host's data, it names the folder
            assert done.returncode in (0, 1) or "peers/mini" in done.stdout, done
            return done.returncode == 0

        first = run()
        if pool_rows < 30:
            return (*first, False)
        assert first[0] == 0, first
        if peer:
            (kit / "peers" / "mini" / "data").mkdir(parents=True)
            for name in ("OK", "FILES"):
                (kit / "peers" / "mini" / "data" / name).write_text(peer(name, (kit / "results" / "data" / name).read_text()))
        if peer_run:
            a_run("peers/mini")
        if local_run:
            a_run("results")
        taken = still_checked()
        if after:
            return (*first, taken)
        if not local_run:
            for name in ("OK", "FILES"):
                (kit / "results" / "data" / name).unlink()
        return (*run(), taken)


def test_data_after_another_hosts_runs():
    def elsewhere(name, text):  # the same files in another host's folder
        return re.sub(r"(pool|queries) \S*/", r"\1 /home/other/data/", text)

    for kw in ({}, {"peer": elsewhere}, {"peer": elsewhere, "peer_run": True}):
        code, ok, said, taken = data_step(**kw)
        assert code == 0 and ok and taken, (kw, said)
    other = {
        "OK": lambda name, text: elsewhere(name, text).replace("rows 10+", "rows 11+"),
        "FILES": lambda name, text: re.sub("rows sample sha256 [0-9a-f]{8}", "rows sample sha256 00000000", text),
    }
    for name, change in other.items():
        code, ok, said, taken = data_step(peer=change, peer_run=True)
        assert code == 4 and ok is None and f"(peers/mini/data/{name})" in said and not taken, said
        # a differing copy that arrives after the check: no run takes the check any more
        assert not data_step(peer=change, after=True)[3]
    code, ok, said, taken = data_step(peer_run=True)
    assert code == 4 and ok is None and "has main runs and no data/OK" in said and not taken, said
    code, ok, said, _ = data_step(pool_rows=20)  # the file ends before the rows the kit uses
    assert code == 3 and ok is None and "the file ends before the rows" in said, said
    code, ok, said, _ = data_step(local_run=True)
    assert code == 4 and "main runs exist" in said, said


def test_order_search_at_equal_recall():
    # equal in every figure but one: faiss needs twice the effort time for the same recall at the end of the run
    cases = {("tiervec", "100k"): both(mib=500), ("faiss", "100k"): both(mib=500, at_target=2.0), ("vsag", "100k"): both(mib=500)}
    out = say(cases)
    places = part(out, "### Places in the database test from 100k")
    assert "| faiss | 2.000 |" in places and "| vsag | 1.000 |" in places, places
    assert "| faiss-100k-aging-p-r1 | not measured | not measured | 2.5 | not measured |" in out
    assert "bytes written during the stream and its drain (MB) | 2.0" in out


def test_a_failed_equal_recall_search_is_left_out():
    failed = row()
    failed["equal_recall_end"] = {"error": "boom"}
    out = say({("tiervec", "100k"): both(mib=500), ("faiss", "100k"): {"write": row(), "aging": failed}})
    assert "the search at equal recall failed (boom)" in out
    assert "faiss: waits: the search at equal recall failed in every aging run" in part(out, "### Places in the database test from 100k")


def test_a_one_thread_room_row_is_one_thread():
    spec = importlib.util.spec_from_file_location("pick", HERE / "pick.py")
    pick = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(pick)
    assert [pick.one_thread_row(n) for n in ("a-s1", "a-s1-t1", "a-s1-t1-room", "a-s1-room")] == [False, True, True, False]


def test_kept_view_decides_the_drop():
    # rabitq beats faiss without the vectors it makes its caller keep, and not with them: the view with them decides, and faiss stays
    cases = {("tiervec", "100k"): both(search_ms=5, cpu=5, mib=5000), ("rabitq", "100k"): both(mib=100, cpu=0.5, kept_mib=2000), ("faiss", "100k"): both(mib=300)}
    line = next(x for x in part(say(cases), "### Drop rule at 100k").splitlines() if x.startswith("| faiss |"))
    says, without, with_them = (c.strip() for c in line.split("|")[2:5])
    assert "**dropped**" in without and says == with_them == "stays", line


def test_other_result_versions_are_refused():
    old = row()
    old["result_version"] = 2
    try:
        say({("faiss", "100k"): {"write": old}})
    except AssertionError as e:
        assert "result_version 2, the kit reads 3 only" in str(e), e
    else:
        raise AssertionError("an older result was read")


def test_an_older_run_is_kept():
    assert timed_run(0, 0, 0, older=True) == (0, "result")


def test_gen_moves_the_tuning_answers():
    text = (HERE / "run_ab.sh").read_text()
    function = re.search(r"^gen\(\) \{.*?^\}$", text, re.M | re.S).group(0)
    with tempfile.TemporaryDirectory() as tmp:
        d = Path(tmp)
        (d / "D").write_text('#!/bin/bash\nwhile [ "$1" != --out ]; do shift; done; echo truth > "$2"; echo tune > "$2.tune"\n')
        (d / "D").chmod(0o755)
        script = f"set -euo pipefail\nR={tmp} D={tmp}/D\n{function}\ngen p q 1 '' write 3 {tmp}/t.bin"
        subprocess.run(["bash", "-c", script], check=True)
        assert (d / "t.bin").read_text() == "truth\n" and (d / "t.bin.tune").read_text() == "tune\n" and not (d / "t.bin.tmp.tune").exists()


def test_warm_reads_a_range_and_says_what_is_in_memory():
    disk = Path.home() / "build-scratch"
    with tempfile.TemporaryDirectory(dir=disk if disk.is_dir() else "/var/tmp") as tmp:
        f = Path(tmp) / "pool.bin"
        f.write_bytes(struct.pack("<II", 1000, 4) + bytes(1000 * 16))
        run = lambda *a: subprocess.run([sys.executable, "-I", str(HERE / "warm.py"), *a], capture_output=True, text=True)  # noqa: E731
        assert run("need", f"{f}:10:100", f"{f}:0:all").stdout.strip() == str(1600 + 16000)
        done = run("warm", f"{f}:10:100")
        assert done.returncode == 0 and "1.0000 of it in memory" in done.stdout, done
        assert run("check", f"{f}:0:all").returncode == 0
        assert "ends before row" in run("check", f"{f}:900:200").stderr


def test_new_rows_and_the_pool_at_the_end():
    out = say({("faiss", "100k"): both()})
    assert "latencies above; its CPU is in the CPU figure (s) | 4.5" in out  # nine checkpoints after the first
    assert "| open (s), not in the load time | none |" in out and "| CPU over the build (s) | 3.0" in out
    assert "| files of its own while it ran, at their peak (MB) | none |" in out
    assert "left memory during the run" not in out


def test_claims_add_what_the_driver_holds():
    text = (HERE / "run_ab.sh").read_text()
    function = re.search(r"^claim_gb\(\) \{.*?^\}$", text, re.M | re.S).group(0)
    script = f"set -a; . {HERE}/config.env; set +a\n{function}\nclaim_gb faiss 100k write; claim_gb rabitq 100k aging; claim_gb tiervec 1m write; claim_gb rabitq 1m aginglong"
    out = subprocess.run(["bash", "-c", script], capture_output=True, text=True, check=True).stdout.split("\n")
    assert out[:4] == ["6 1.5", "7 3.5", "15 5", "25 16"], out


def test_a_run_without_a_result_line_shows_as_failed_with_its_reason():
    out = say({("faiss", "100k"): {"write": [row(), row(), "program failed"], "aging": row()}})
    assert "- faiss-100k-write-p-r3: FAILED, program failed (it said: error: boom in the last step)" in out
    assert "faiss: a run crashed" in part(out, "### Places in the database test from 100k")


def test_equal_resources_allows_what_the_rules_say():
    line = "resources: cpu 2, core type p, cpu.max 200000 100000, memory.max {m}, memory_gb {g}, expect_gb 2.5, threads {t}, WORK w on device 1\n"
    cell = lambda g, t=2: {"env": {f"r{g}{t}": (line.format(m=g, g=g, t=t).split(": ", 1)[1].strip(), 0, 0.0, 0.0, 0.0)}}  # noqa: E731
    import contextlib
    import io

    def said(cells):
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            summary.neighbourhood(cells, list(cells))
        return out.getvalue()

    assert "Equal resources: **yes**" in said({"faiss": cell(6), "vsag": cell(6, 1), "rabitq": cell(7)})
    assert "Equal resources: **NO**" in said({"faiss": cell(6), "vsag": cell(12), "rabitq": cell(7)})


def test_the_save_line_is_the_drivers():
    said = re.search(r'"(saved after the load: \{\} bytes[^"]*)"', (HERE.parents[1] / "src" / "driver.rs").read_text()).group(1)
    assert said == "saved after the load: {} bytes in {save_s:.1}s", said


def test_idle_polls_count_alike():
    spec = importlib.util.spec_from_file_location("pick", HERE / "pick.py")
    pick = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(pick)
    for count in (pick.count_idle_polls_alike, summary.count_idle_polls_alike):
        # 100 s of work, 3 s of polls of which 1 s is inside the library, 1,000 operations: 101 s for both ways of the driver
        for driver, out in ((100.0, True), (103.0, False)):
            r = {"ops_done": 1000, "cpu_s_per_1000_ops": driver, "cpu": {"idle_polls_s": 3.0, "idle_polls_taken_out": out}, "maintain": {"idle_poll_cpu_s": 1.0}}
            assert abs(count(r)["cpu_s_per_1000_ops"] - 101.0) < 1e-9
        # nothing to share out: no maintenance thread
        r = {"ops_done": 1000, "cpu_s_per_1000_ops": 5.0, "cpu": {"idle_polls_s": 0.0, "idle_polls_taken_out": True}, "maintain": {"idle_poll_cpu_s": None}}
        assert count(r)["cpu_s_per_1000_ops"] == 5.0
        # a call outlasted the wait after the stream: its CPU is in the poll figure, so nothing is taken out
        r = {"ops_done": 1000, "cpu_s_per_1000_ops": 103.0, "cpu": {"idle_polls_s": 3.0, "idle_polls_taken_out": False},
             "maintain": {"idle_poll_cpu_s": 1.0, "drain": {"wait_before_ended": False}}}
        assert count(r)["cpu_s_per_1000_ops"] == 103.0


def test_a_single_run_does_not_win_against_repeats():
    import pick

    assert pick.repeated({"s8": [1, 2, 3], "s9": [1]}) == ["s8"]
    assert pick.repeated({"s1": [1], "s2": [1]}) == ["s1", "s2"]


def test_the_b200_form_of_rabitq_has_its_memory():
    import contextlib
    import io

    said = "cpu 2, core type p, cpu.max 200000 100000, memory.max {m}, memory_gb {m}, expect_gb 5, threads 2"
    cells = {n: {"env": {f"{n}-r1": (said.format(m=m), 0, 0.0, 0.0, 0.0)}} for n, m in (("faiss", 15), ("rabitq", 17), ("rabitqb200", 17))}
    out = io.StringIO()
    with contextlib.redirect_stdout(out):
        summary.neighbourhood(cells, list(cells))
    assert "Equal resources: **yes**" in out.getvalue(), out.getvalue()


def test_the_heat_rule():
    # about 1 s of measured time: 0 ms counts, 5 ms is under 1%, 200 ms is over it and the run is not counted
    assert timed_run(0, 0, 0, throttle_ms=5) == (0, "result")
    assert timed_run(0, 0, 0, throttle_ms=200) == (4, None)
    assert timed_run(0, 0, 0, counter=False) == (4, None), "no counter: refused before the run, never zero"
    spec = importlib.util.spec_from_file_location("heat", HERE / "heat.py")
    heat = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(heat)
    # the counter between samples: half of the step before the stream started is not the run's
    assert heat.measured([(0, 0), (10, 1000), (110, 1000)], 5) == (0.5, 105)
    cells = {"faiss": {"env": {"a": ("r", 0, 0.0, 0.0, 0.0)}, "heat": {"a": summary.package_heat("package throttled in the measured time: 3.5 s of 400.0 s (0.88%)")}}}
    import contextlib
    import io

    out = io.StringIO()
    with contextlib.redirect_stdout(out):
        summary.neighbourhood(cells, ["faiss"])
    assert "| 3.5 |" in out.getvalue()


def test_memory_kill():
    killed = "killed by the memory limit"
    assert timed_run(1, 1, 137) == (3, killed), timed_run(1, 1, 137)  # the library's own failure, like a crash
    # the service manager stops the whole job after an out-of-memory kill: the script still writes RAN
    assert timed_run(1, 1, 143, stop=True) == (3, killed), timed_run(1, 1, 143, stop=True)
    assert timed_run(0, 0, 137) == (4, None), "killed from outside: not counted"
    assert timed_run(0, 1, 137) == (4, None), "the host ran out of memory, the run's own limit was not reached: not counted"
    assert timed_run(0, 0, 143, stop=True) == (4, None), "a stop: not counted"
    assert timed_run(0, 0, 0) == (0, "result")
    assert timed_run(0, 0, 1) == (3, "program failed")


for name, test in list(globals().items()):
    if name.startswith("test_"):
        test()
        print(f"ok {name}")
