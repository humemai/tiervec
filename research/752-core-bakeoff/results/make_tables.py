#!/usr/bin/env python3
"""Write ../RESULTS.md from the run files results/<kit>/<run>.json and the lines results/<kit>/<run>.jsonl (humemai/tiervec#799). Standard library only.

    uv run --no-project python research/752-core-bakeoff/results/make_tables.py          # write RESULTS.md
    uv run --no-project python research/752-core-bakeoff/results/make_tables.py --check  # fail when it is not up to date

A run that lands later is added with import_run.py, which writes its file and then calls this script.
"""

import json
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
sys.path.insert(0, str(HERE))
import clean  # noqa: E402  (the clean round has its own files and tables)
import pick  # noqa: E402  (the rule that picks the setting of each library)
import summarize  # noqa: E402  (the rows of `beside` and `filtered` lines are made there)

OUT = HERE.parent / "RESULTS.md"

# The order of the stored-form tables. A form that is not listed here is added at the end.
FORMS = [
    "8-bit codes only",
    "8-bit codes, 16-bit recheck",
    "8-bit codes, 32-bit recheck",
    "32-bit floats only",
    "16-bit floats only",
    "4-bit codes, no recheck",
    "4-bit codes, 16-bit recheck",
    "4-bit codes, 8-bit recheck",
    "4-bit codes, 32-bit recheck",
    "4-bit PQ codes, 32-bit recheck",
    "1-bit codes, 32-bit recheck",
    "PQ codes, 32-bit recheck",
    "2-bit ASH codes, 32-bit recheck",
]
TITLES = {"write": "Write mix", "aging": "Aging"}
MAIN_N = {
    "write": 1_000_000,
    "aging": 100_000,
}  # the size of each test; a run of another size gets a section of its own
NAMES = {
    "diskann3": "DiskANN3",
    "faiss": "FAISS",
    "hnswlib": "hnswlib",
    "jvector": "JVector",
    "lance": "Lance",
    "lucene": "Lucene",
    "ngt": "NGT",
    "qdrant": "Qdrant (`qdrant-edge`)",
    "rabitq": "RaBitQ-Library",
    "scann": "ScaNN",
    "svs": "SVS",
    "tiervec": "tiervec",
    "usearch": "usearch",
    "vsag": "vsag",
}


def adapter_of(name):
    """The key of NAMES for the name that an adapter reports."""
    return next(a for a in NAMES if name.lower().startswith(a))


def stored_form(adapter, p, clean=False):
    """What the index keeps of each vector, from the params and the defaults in the adapter's source (../adapters). `clean`: the adapters of
    the clean round, where Qdrant's and RaBitQ-Library's defaults differ and some codes are read in two steps: a 1-bit look, then more bits."""

    def codes(bits, exact, kind=""):
        head = f"{bits}-bit {kind}codes"
        return f"{head} only" if exact is None else f"{head}, {exact}-bit recheck"

    widths = {"f32": 32, "full": 32, "fp32": 32, "float32": 32, "f16": 16, "fp16": 16, "bfloat16": 16, "int8": 8}
    if adapter == "hnswlib":
        return "32-bit floats only"
    if adapter == "usearch":
        d = p.get("dtype", "f32")
        return {"f32": "32-bit floats only", "f16": "16-bit floats only", "i8": "8-bit codes only"}[d]
    if adapter in ("diskann3", "svs", "jvector"):
        r = p.get("repr", "full")
        if r in ("full", "f32"):
            return "32-bit floats only"
        if r == "f16":
            return "16-bit floats only"
        if r == "sq8":
            return "8-bit codes only"
        if r == "pq" and adapter == "jvector":
            return "PQ codes, 32-bit recheck"
        if r == "ash":
            return f"{p.get('ash_bits', 2)}-bit ASH codes, 32-bit recheck"
        if r in ("scalar", "spherical"):
            bits = p.get("bits", 8 if r == "scalar" else 4)
            return codes(bits, None if p.get("rerank", "f16") == "none" else 16)
    if clean:

        def two_step(bits, exact=None):
            return f"1-bit look, {bits}-bit codes" + (f", {exact}-bit recheck" if exact else "")

        if adapter == "faiss" and p["index"] == "hnswrabitq":
            return two_step(p.get("nb_bits", 8), 32 if p.get("rerank_k", 100) > 0 else None)
        if adapter == "vsag" and p.get("base") == "rabitq8":
            return two_step(8)
        if adapter == "rabitq":
            bits = p.get("nbits", 8)
            return two_step(bits) if bits > 1 else codes(1, None)
        if adapter == "qdrant":
            kind = p.get("quantization", "tq8")
            if kind == "none":
                return "32-bit floats only"
            if kind == "tq1tq8":
                return two_step(8) if p.get("rescore", True) else codes(1, None)
            return codes(8, 32 if p.get("rescore", False) else None)
    if adapter == "faiss":
        index = p["index"]
        if index in ("hnswflat", "ivfflat"):
            return "32-bit floats only"
        exact = 32 if p.get("rerank_k", 100) > 0 else None
        if index == "hnswsq":
            return codes(8, exact)
        if index == "ivfpqfs":
            return codes(4, exact, "PQ ")
        if index in ("ivfrabitq", "ivfrabitqfs"):
            return codes(p.get("rabitq_bits", 1), exact)
    if adapter == "lucene":
        if p.get("format", "hnsw") == "hnsw":
            return "32-bit floats only"
        bits = {"UNSIGNED_BYTE": 8, "SEVEN_BIT": 7, "PACKED_NIBBLE": 4, "DIBIT_QUERY_NIBBLE": 2}
        bits["SINGLE_BIT_QUERY_NIBBLE"] = 1
        return codes(bits[p.get("encoding", "UNSIGNED_BYTE")], 32 if p.get("rescore", True) else None)
    if adapter == "tiervec":
        code = p.get("graph.codes")
        bits = int(code.removeprefix("rabitq")) if code else (8 if p.get("graph.sq8") else 32)
        if bits == 32:
            return "16-bit floats only" if p.get("graph.fp16") else "32-bit floats only"
        if p.get("graph.sq8Only"):
            return codes(bits, None)
        return codes(bits, 16 if p.get("graph.fp16") else 32)
    if adapter in ("qdrant", "lance"):
        if p.get("quantization", "sq8") == "none":
            return "32-bit floats only"
        return codes(8, 32 if p.get("rescore", True) else None)
    if adapter == "vsag":
        base, rerank = p.get("base", "sq8"), p.get("rerank", "fp16")
        if base in widths:
            return f"{widths[base]}-bit floats only"
        return codes(int(base.removeprefix("sq").split("_")[0]), None if rerank == "none" else widths[rerank])
    if adapter == "ngt":
        o = p.get("object", "f16")
        return {"f32": "32-bit floats only", "f16": "16-bit floats only", "qsuint8": "8-bit codes only"}[o]
    if adapter == "rabitq":
        return codes(p.get("nbits", 4), None)
    if adapter == "scann":
        return codes(4, widths[p.get("reorder", "float32")])
    raise ValueError(f"no stored form for {adapter} {p}")


def links(adapter, p):
    """Links per row on the base layer of the graph, with the adapter's default."""
    if adapter == "faiss":
        return "-" if p["index"].startswith("ivf") else str(2 * p.get("M", 32))
    if adapter in ("hnswlib", "lucene"):
        return str(2 * p.get("M", 16))
    if adapter == "usearch":
        return str(2 * p.get("connectivity", 16))
    if adapter == "tiervec":
        return str(2 * p.get("graph.M", 16))
    if adapter in ("qdrant", "lance"):
        return str(2 * p.get("m", 16))
    if adapter == "rabitq":
        return str(2 * p.get("M", 16))
    if adapter == "diskann3":
        return str(p["max_degree"]) if p.get("max_degree") else f"{p.get('R', 64)} + slack"
    if adapter == "svs":
        return str(p.get("R", 64))
    if adapter == "vsag":
        return str(p.get("max_degree", 32))
    if adapter == "ngt":
        return f"about {2 * p.get('edges', 16)}"
    if adapter == "jvector":
        return str(p.get("M", 32))
    return "-"


def status(run):
    """(state, text): state is "met", "missed" or "stopped"."""
    r = run.get("result")
    if run.get("stop_reason"):
        return "stopped", f"stopped: {run['stop_reason']}"
    if r is None:
        raise ValueError(f"{run['kit']}/{run['run']}: no result and no stop_reason")
    if r["aborted_at_op"]:
        return "stopped", (
            f"stopped: more than 30 s behind the stream after {r['ops_done']:,} of {r['ops']:,} operations"
        )
    missed = []
    if r["recall_min"] < 0.95:
        missed.append(f"lowest recall {r['recall_min']:.3f}")
    p99 = r["search"]["sched_p99_us"]
    if p99 > 100_000:
        missed.append(f"search p99 {p99 / 1000:.0f} ms")
    slowest = max(r[k]["sched_max_us"] for k in ("search", "add", "update", "delete"))
    if slowest > 1_000_000:
        missed.append(f"slowest operation {slowest / 1e6:.1f} s")
    if (r.get("maintain") or {}).get("error"):
        missed.append("maintenance failed")
    if bool(missed) == bool(r["meets_limits"]):
        raise ValueError(f"{run['kit']}/{run['run']}: meets_limits disagrees with the figures: {missed}")
    return ("missed", "no: " + ", ".join(missed)) if missed else ("met", "yes")


def ms(us):
    v = us / 1000
    if v >= 1000:
        return f"{v:,.0f}"
    return f"{v:.2f}" if v < 10 else f"{v:.1f}"


def lat(c, q):
    """Work time, with the time from the due moment behind it when the two differ much."""
    work, due = c[f"work_{q}_us"], c[f"sched_{q}_us"]
    if due > 1.25 * work and due - work > 1000:
        return f"{ms(work)} (due {ms(due)})"
    return ms(work)


def gib(kib, test):
    return f"{kib / 1024**2:.{1 if test == 'write' else 2}f}"


def peak_kib(run):
    r = run.get("result")
    if r is None:
        return float("inf")
    return max(r["mem"]["peak_load"]["anon_kib"], r["mem"]["peak_stream"]["anon_kib"])


NOT_MEASURED = "not measured"


def effort(r):
    """The chosen effort, with what a reader has to know about it: it is the top of its grid, or the tuning target was not reached."""
    at_top = r.get("effort_at_grid_top")
    if at_top is None:  # an older line: the grid is the adapter's
        grid = (r.get("adapter") or {}).get("effort_grid")
        at_top = bool(grid) and r["setting"] >= grid[-1]
    marks = [m for m, on in (("top of the grid", at_top), ("tuning target missed", r.get("target_met") is False)) if on]
    return f"{r['setting']:g}" + (f" ({', '.join(marks)})" if marks else "")


def written(r, phase):
    """GiB the process wrote to disk in one phase; in brackets what was cancelled before it got there."""
    w = (r.get("disk_io") or {}).get(phase)
    if not w:
        return NOT_MEASURED
    c = w["cancelled_write_bytes"]
    return f"{w['write_bytes'] / 1024**3:.2f}" + (f" ({c / 1024**3:.2f} cancelled)" if c >= 1024**3 / 200 else "")


def full_vectors(r):
    b = r.get("size_end_full_vector_bytes")
    return NOT_MEASURED if b is None else f"{b / 1024**3:.2f}"


def library(run):
    name = NAMES.get(run["adapter"], run["adapter"])
    lib = run["library"]
    if run["adapter"] == "tiervec":
        return f"{name} `{lib['commit'][:8]}`"
    return f"{name} {lib['version'].removeprefix('v')}"


def setting(run):
    skip = {"capacity", "capacity_hint", "heap_mb", "index"}
    parts = []
    for k, v in run["params"].items():
        if k == "mappedDir":
            parts.append("fp16 in a mapped file")
        elif k == "index":
            continue
        elif k not in skip:
            parts.append(f"{k.removeprefix('graph.')}={str(v).lower() if isinstance(v, bool) else v}")
    if run["adapter"] == "faiss":
        parts.insert(0, run["params"]["index"])
    path = f"results/{run['kit']}/{run['run']}.json"
    name = run["run"].removesuffix("-write").removesuffix("-aging")
    return f"[`{name}`]({path})" + (": " + ", ".join(parts) if parts else "")


def row(run, test):
    state = status(run)[1]
    if run.get("replaced_by"):
        state += f". Replaced by `{run['replaced_by']}`"
    if run.get("note"):
        state += f". {run['note']}"
    head = [library(run), setting(run), links(run["adapter"], run["params"])]
    r = run.get("result")
    width = len(columns(test))
    if r is None:
        return head + ["-"] * (width - len(head) - 1) + [state]
    mem = r["mem"]
    mapped = mem["peak_stream"]["file_kib"] - mem["pool_mapping_rss_kib"]
    cells = head + [
        effort(r),
        f"{r['recall_min']:.3f}",
        lat(r["search"], "p50"),
        lat(r["search"], "p99"),
        lat(r["add"], "p50"),
        lat(r["add"], "p99"),
        lat(r["update"], "p50"),
        lat(r["update"], "p99"),
        lat(r["delete"], "p50"),
        lat(r["delete"], "p99"),
        ms(max(r[k]["sched_max_us"] for k in ("search", "add", "update", "delete"))),
        f"{r['load_s']:,.0f}",
        gib(mem["peak_load"]["anon_kib"], test),
        gib(mem["peak_stream"]["anon_kib"], test),
        gib(r["rss_anon_end_kib"], test),
        gib(mapped, test) if mapped > 256 * 1024 else "-",
        f"{r['size_end'] / 1024**3:.2f}" if r["size_end"] else "-",
        full_vectors(r),
        written(r, "load"),
        written(r, "save_and_tune"),
        written(r, "stream"),
        f"{r['cpu_s_per_1000_ops']:.2f}",
        f"{r['probe_not_found']:,} of {r['probe_checked']:,}",
    ]
    if test == "aging":
        a = r["aging"]
        cells += [
            f"{a['recall_start']:.3f}",
            # a run that was stopped has no recall at the end
            *(
                "-" if a.get(k) is None else f"{a[k]:{f}}"
                for k, f in (("recall_end", ".3f"), ("aged_minus_fresh", "+.3f"))
            ),
            f"{a['renewals']:.2f}",
        ]
    return cells + [state]


def columns(test):
    cols = [
        "Library",
        "Run and settings",
        "Links",
        "Effort",
        "Lowest recall@10",
        "Search p50 ms",
        "Search p99 ms",
        "Add p50 ms",
    ]
    cols += ["Add p99 ms", "Update p50 ms", "Update p99 ms", "Delete p50 ms", "Delete p99 ms", "Slowest op ms"]
    cols += ["Build s", "Peak own GiB, build", "Peak own GiB, stream"]
    cols += ["Own GiB, end", "Mapped files GiB", "Disk GiB", "of it full vectors GiB"]
    cols += [
        "Written GiB, build",
        "Written GiB, save and tune",
        "Written GiB, stream",
        "CPU s per 1,000 ops",
        "New rows not found",
    ]
    if test == "aging":
        cols += ["Recall start", "Recall end", "Aged minus fresh", "Renewals"]
    return cols + ["Meets the limits"]


TITLE = """# Results of the core bake-off

<!-- Written by results/make_tables.py from results/*/*.json, *.jsonl, and results/fair-752-clean-*/*/*.json. Do not edit by hand. -->
"""

WARNING = """
> **Warning: do not compare libraries with the tables of the earlier rounds (1,000,000 vectors, 100,000 vectors, and aging).** Checks after those runs found faults, and a clean round on fixed code replaces them.
>
> - **DiskANN3, every figure of speed, CPU, and build time: void.** It was compiled for the baseline x86-64 instruction set, without AVX2. At 100,000 vectors a build for the right CPU made searches about 1.5 times as fast, and writes and the build 2 times or more. Recall was not affected.
> - **CPU s per 1,000 operations, every library: void.** It counted the test program's own checking searches, which favoured tiervec by an estimated 8 to 9% against FAISS and Qdrant, and it left out maintenance still owed at the end.
> - **RaBitQ-Library at 1,000,000 vectors: CPU and latency figures hold no cleanup.** The stream left 18.7% of the rows dead, under its limit of 20%, so it never rebuilt. This holds for every setting with such a limit. About 1.4 GiB of its build peak came from the way our adapter called it.
> - **Add p99, update p99, and the slowest operation, every library:** the timer included the test program's read of the vector from a mapped file, which can stall for about 9 ms.
> - **vsag, memory:** about 180 MB too much at 100,000 vectors, from a 128 MiB block size that we left at its default. The same blocks lengthened its slowest calls.
> - **FAISS, memory:** our adapter kept one more copy of up to 100,000 rows during the build, so its peak can be up to about 300 MB too high.
> - **Own memory, every library:** it left out mapped index files (such as Qdrant's graph) and the vectors that RaBitQ-Library reads from the test program (about 3 GB at 1,000,000).
> - **Recall, every library:** 100 queries at a checkpoint leave a noise of about 0.005, so "meets the limits" near 0.95 is uncertain.
"""

INTRO = """
## Earlier rounds

This page lists the runs of the core bake-off ([#752](https://github.com/humemai/tiervec/issues/752)). It tests vector index libraries with one program and one stream of operations ([README](README.md)), on 768-dimensional text embeddings with cosine distance. The **write mix** loads 1,000,000 vectors and then runs 600,000 operations at 200 per second, mostly adds, updates, and deletes. The **aging** test holds 100,000 live vectors and replaces them about three times, in 810,000 operations at 300 per second. A run meets the limits when recall@10 is at least 0.95 at every checkpoint, the search p99 is at most 100 ms, no operation takes more than 1 second, and the run does not fall more than 30 seconds behind.

**These are single runs on a shared machine.** They are good for "meets the limits or not" and for large differences. They do not rank results that are close. The finalists run again alone, three times each.

How to read the tables:

- Each table of the write mix and of aging holds one stored form (what the index keeps of each vector) and one number of cores. Tables with 2 cores and tables with 4 cores cannot be compared.
- The sections on searches beside writes and on searches limited to one user's rows are different: their tables mix stored forms (the column says which), and their times count from the moment an operation was due.
- Rows that meet the limits come first, with the lowest peak of own memory first (the higher of the build and the stream). The other rows follow, each with the reason.
- **Own memory** is anonymous memory of the process. It includes about 0.1 GiB of the test program at 1,000,000 vectors. It does not include the mapped input file of vectors (about 3 GiB resident at 1,000,000).
- **Mapped files** is file-backed memory at the peak of the stream without the input file of vectors: index files that the library maps and that were in memory. A page mapped twice counts twice. The figure is approximate, and it is shown above 0.25 GiB.
- Latencies are work times. "due" adds the figure counted from the moment the operation was due, when it is much higher. The limits and the slowest operation are judged from the due moment.
- **Links** is the number of links per row on the base layer of the graph. Rows with different numbers are not on equal terms. "+ slack" (DiskANN3) means that a row may keep up to 1.3 times as many before its list is pruned.
- CPU time (of the earlier rounds) is for the whole process during the stream, so it includes merges, rebuilds, and the checks of the test program. The clean round counts it differently: see its section.
- **Effort** is the search effort that the test program chose: the least of its grid that reached recall 0.97 on queries that are not scored. "tuning target missed" means that no effort reached it: the latencies of the row are those of the effort with the best recall in the tuning, not of the target. In the fair round, they are those of the least effort within 0.002 of that best recall, and at least 0.95 when the best is. "top of the grid" means that the chosen effort is the highest that was tried.
- **Disk** is the size of a save at the end. "of it full vectors" is the part that is 16 or 32 bit vectors, where the adapter can tell; the rest is codes, graph, and ids.
- **Written** is what the process wrote to disk (`/proc/self/io`), for the build, for the save and the choice of the effort, and for the stream. A page counts when it is changed; "cancelled" bytes were removed again before they reached the disk. The test program writes no file in these windows.
- **Build** is the first load of all rows into an empty index. Every run builds with 3 threads, also on 2 cores.
- "-" means not measured or not there. A stopped run has figures only for the part that it ran.
"""


TUNE_KITS = "fair-752-tune-"  # the kits that choose the settings of the fair round
TUNED = ("tiervec", "faiss", "diskann3", "rabitq", "vsag", "qdrant")


def tuning_intro(runs):
    """What stands above the tables of the tuning runs, with the setting of each library by the rule of pick.py."""
    lines = [r["result"] for r in runs if r.get("result")]
    ops = f" of {one_of(lines, 'ops'):,} operations" if lines else ""
    out = [
        "These are the tuning runs of the [fair round](README.md#the-fair-round-the-rules-written-before-its-runs): "
        f"one run of each setting, {len(runs):,} runs with the repeats, each{ops}, with up to two runs beside each other on a shared "
        "machine, and seed 2. **They are only for choosing the settings of each library. They do not compare the libraries.** "
        "A run that was repeated on newer code is marked as replaced.\n",
        "Picked by the rule of [`pick.py`](results/pick.py):\n",
    ]
    for adapter in TUNED:
        here = {r["run"]: r for r in runs if r["adapter"] == adapter and not r.get("replaced_by")}
        if not here:
            continue
        name, why = pick.pick([(k.removesuffix("-write"), here[k]["result"]) for k in sorted(here)])
        r = here[f"{name}-write"]["result"]
        if why.startswith("eligible"):
            said = "eligible"
        else:
            missed = []
            if r and r.get("target_met") is False:
                missed.append("it missed the tuning target of recall 0.97")
            if r and r["recall_min"] < pick.RECALL_LIMIT:
                missed.append(f"its lowest recall {r['recall_min']:.3f} is under the limit of {pick.RECALL_LIMIT}")
            state, text = status(here[f"{name}-write"])
            if not missed and state != "met":
                missed.append(text)
            said = "no setting is eligible" + (": " + " and ".join(missed) if missed else "")
        out.append(f"- {NAMES[adapter]}: `{name}` ({said}).")
    return out + [""]


def size(r):
    """The rows of the first load. A stopped run has no result line: its kit says it, or, in an older file, its test."""
    return (r.get("result") or {}).get("n") or r.get("n") or MAIN_N[r["test"]]


def side_library(r):
    """(library with its version, stored form) of a `beside` or `filtered` line."""
    adapter = adapter_of(r["adapter"]["name"])
    lib = {"version": r["adapter"]["version"], "commit": r["adapter"]["commit"]}
    return [library({"adapter": adapter, "library": lib}), stored_form(adapter, r["params"])]


def markdown(cols, rows):
    head = ["| " + " | ".join(cols) + " |", "|" + "---|" * len(cols)]
    return head + ["| " + " | ".join(r) + " |" for r in rows] + [""]


def bullets(notes):
    return [f"- {n}" for n in notes] + ([""] if notes else [])


def one_of(lines, key):
    values = {r[key] for r in lines}
    if len(values) != 1:
        raise ValueError(f"the lines differ in {key}: {values}")
    return values.pop()


def setup(lines):
    """What every line of a section has in common, and what else ran on the host."""
    loads = [r["env_loadavg"] for r in lines]
    return (
        f"One run of each library, {one_of(lines, 'n'):,} vectors, {one_of(lines, 'ops'):,} operations of the write mix, "
        f"{one_of(lines, 'cores')} cores. The host was not quiet: its 1-minute load average at the start of these runs was "
        f"{min(loads):.0f} to {max(loads):.0f}. Times count from the moment a search was due."
    )


def run_notes(who, r):
    """What a whole `beside` or `filtered` line has to say beyond its table."""
    notes = []
    if r["aborted_at_op"]:
        notes.append(f"{who}: stopped at operation {r['aborted_at_op']:,}, too far behind the stream.")
    if r["maintain"]["error"]:
        notes.append(f"{who}: maintenance failed: {r['maintain']['error']}.")
    return notes


def beside_section(lines):
    picked = {
        "Effort": "effort",
        "Lowest recall@10": "lowest recall@10",
        "Lock": "lock",
        "Search p50 / p99 / max ms, writes stopped": "search p50 / p99 / max ms, writes stopped",
        "Search p50 / p99 / max ms, beside writes": "search p50 / p99 / max ms, beside writes",
        "Write p99 ms alone": "write p99 ms alone",
        "Write p99 ms beside searches": "write p99 ms beside searches",
        "Overlap searches / writes": "overlap searches / writes",
        "Deleted returned / probes missed": "deleted returned / probes missed",
        "Meets the limits": "meets limits",
    }
    rows, notes = [], []
    for r in sorted(lines, key=lambda r: adapter_of(r["adapter"]["name"])):
        cells = dict(zip(summarize.BESIDE_HEAD, summarize.beside_row(r), strict=True))
        cells["effort"] = effort(r)
        row = side_library(r) + [cells[c] for c in picked.values()]
        s = r["search_beside"]
        row.insert(7, f"{ms(s['work_p50_us'])} / {ms(s['work_p99_us'])}")
        rows.append(row)
        said = run_notes(row[0], r)
        if r["violations_deleted_returned"]:
            said.append(f"{row[0]}: {r['violations_deleted_returned']:,} deleted rows returned.")
        if not r["meets_limits"]:
            if r["recall_min"] < 0.95:
                said.append(f"{row[0]}: lowest recall {r['recall_min']:.3f}, under the limit of 0.95.")
            if s["sched_p99_us"] > 100_000:
                said.append(f"{row[0]}: search p99 from the due moment over the limit of 100 ms.")
            if not said:
                said.append(
                    f"{row[0]}: does not meet the limits (an operation over 1 s, or a row that must not come back)."
                )
        notes += said
    cols = ["Library", "Stored form", *picked]
    cols.insert(7, "Beside writes without the wait, p50 / p99 ms")
    out = ["\n## Searches beside writes\n"]
    out.append(
        setup(lines)
        + ' One thread searches while a second one writes. Under "driver lock" the test program lets only one '
        "of the two call the library at a time ([README](README.md#searches-beside-writes-beside)).\n"
    )
    return out + markdown(cols, rows) + bullets(notes)


def filtered_section(lines):
    at = summarize.FILTERED_HEAD.index
    out = ["\n## Searches limited to one user's rows\n"]
    out.append(
        setup(lines)
        + " Every row belongs to one user, and every search asks for the ten nearest rows of one user, with the "
        "library's own filter ([README](README.md#search-with-a-filter-filtered)). The column names give the share of all rows "
        "that the user has. One thread asks all four shares in turn, so a slow share also makes the p99 of the other shares "
        "worse, and the p50 too when the thread cannot keep up. Where the time from the due moment is much higher than the time "
        "of the call, the second is in brackets (no wait). A host can also scan the rows of a very small group exactly, which "
        "this test does not do.\n"
    )
    if any(r["filter"] != "the library's own" for r in lines):
        raise ValueError("a filtered line without the library's own filter: the text does not say that")
    returned = sum(r[f"violations_{k}"] for r in lines for k in ("other_user_returned", "deleted_returned", "repeated"))
    out.append(f"Rows of another user, deleted rows, or repeated rows returned, over these runs: {returned:,}.\n")
    for layout, title in (
        ("random", "Users' rows drawn at random"),
        ("topic", "Users' rows close together (by topic)"),
    ):
        here = sorted((r for r in lines if r["layout"] == layout), key=lambda r: adapter_of(r["adapter"]["name"]))
        if not here:
            continue
        if len({tuple(s["percent"] for s in r["sizes"]) for r in here}) != 1:
            raise ValueError(f"the `{layout}` lines differ in their shares of rows")
        shares = [f"{s['percent']:g}%" for s in here[0]["sizes"]]
        cols = ["Library", "Stored form"]
        for share in shares:
            cols += [f"{share}: effort", f"{share}: lowest recall", f"{share}: p50 / p99 ms"]
        rows, notes = [], []
        for r in here:
            row = side_library(r)
            before = len(notes)
            writes = max(r[k]["sched_max_us"] for k in ("add", "update", "delete"))
            for s, cells in zip(r["sizes"], summarize.filtered_rows(r), strict=True):
                q = s["search"]
                time = cells[at("search p50 / p99 ms")]
                if any("(due " in lat(q, p) for p in ("p50", "p99")):
                    time += f" (no wait {ms(q['work_p50_us'])} / {ms(q['work_p99_us'])})"
                # the grid of `filtered` goes on to 16,384 after the adapter's own (src/filtered.rs, WIDE_EFFORTS)
                top = max([16384, *r["adapter"]["effort_grid"]])
                row += [effort(s | {"effort_at_grid_top": s["setting"] >= top}), cells[at("lowest recall@10")], time]
                who = f"{row[0]} at {cells[at('rows of the user')]}"
                if s["recall_min"] < 0.95:
                    notes.append(f"{who}: lowest recall {s['recall_min']:.3f}, under the limit of 0.95.")
                if s["returned_fewer_than_ten"]:
                    notes.append(f"{who}: fewer than ten rows in {cells[at('fewer than ten')]} searches.")
                if q["sched_p99_us"] > 100_000:
                    notes.append(f"{who}: p99 from the due moment over the limit of 100 ms.")
                if q["sched_max_us"] > 1_000_000:
                    notes.append(f"{who}: slowest search {q['sched_max_us'] / 1e6:.1f} s, over the limit of 1 s.")
            rows.append(row)
            if writes > 1_000_000:
                notes.append(f"{row[0]}: slowest write {writes / 1e6:.1f} s, over the limit of 1 s.")
            notes += run_notes(row[0], r)
            bad = sum(r[f"violations_{k}"] for k in ("other_user_returned", "deleted_returned", "repeated"))
            if bad:
                notes.append(f"{row[0]}: {bad:,} rows returned that must not come back.")
            if r["probe_not_found"]:
                notes.append(
                    f"{row[0]}: {r['probe_not_found']:,} of {r['probe_checked']:,} new rows not found by their user right after the write."
                )
            failed = not r["meets_limits"] or not all(s["meets_limits"] for s in r["sizes"])
            if failed and len(notes) == before:
                notes.append(f"{row[0]}: does not meet the limits.")
        out.append(f"\n### {title}\n")
        out += markdown(cols, rows)
        out += bullets(notes)
    return out


def render(runs, side=(), results=None):
    """`results`: the folder whose clean-round kits are shown above the earlier rounds (None: none)."""
    out = [TITLE, WARNING]
    if results is not None:
        out += clean.render(results, library, stored_form)
    out.append(INTRO)
    returned = sum(r["result"]["violations_deleted_returned"] for r in runs if r.get("result"))
    returned += sum(r["violations_deleted_returned"] for r in side)
    out.append(f"Deleted rows that a search returned, over all runs: {returned:,}.\n")
    for r in runs:
        status(r)
    sections = {(r["test"], size(r)) for r in runs}
    for test, n in sorted(sections, key=lambda s: (list(TITLES).index(s[0]), s[1] != MAIN_N[s[0]], s[1])):
        here = [r for r in runs if (r["test"], size(r)) == (test, n)]
        tuning = test == "write" and n != MAIN_N[test] and all(r["kit"].startswith(TUNE_KITS) for r in here)
        out.append(f"\n## {'Tuning' if tuning else TITLES[test]} at {n:,} vectors\n")
        if tuning:
            out += tuning_intro(here)
        elif n != MAIN_N[test]:
            out.append(
                "These runs choose the settings of each library for the larger test. They do not compare the libraries.\n"
            )
        if test == "write":
            out.append("The lowest recall is over 100 queries at each checkpoint.\n")
        else:
            out.append(
                "The lowest recall is over 500 queries at each checkpoint. **Aged minus fresh** compares the recall at the "
                "end with a fresh index of the same rows (negative: the old index is worse).\n"
            )
        forms = {stored_form(r["adapter"], r["params"]) for r in here}
        for form in sorted(forms, key=lambda f: (FORMS.index(f) if f in FORMS else len(FORMS), f)):
            same = [r for r in here if stored_form(r["adapter"], r["params"]) == form]
            out.append(f"\n### {form}\n")
            if form.endswith("only") and any(r["adapter"] in ("qdrant", "lance") for r in same):
                out.append("Qdrant and Lance also keep the 32-bit rows on disk here. No search reads them.\n")
            for cores in sorted({r["cores"] for r in same}, reverse=True):
                group = [r for r in same if r["cores"] == cores]
                order = {"met": 0, "missed": 1, "stopped": 1}
                group.sort(key=lambda r: (order[status(r)[0]], peak_kib(r), r["kit"], r["run"]))
                cols = columns(test)
                out.append(f"\n**{cores} cores**\n")
                out.append("| " + " | ".join(cols) + " |")
                out.append("|" + "---|" * len(cols))
                out += ["| " + " | ".join(row(r, test)) + " |" for r in group]
                out.append("")
    for kind, section in (("beside", beside_section), ("filtered", filtered_section)):
        lines = [r for r in side if r["kind"] == kind]
        if len({(adapter_of(r["adapter"]["name"]), r.get("layout")) for r in lines}) != len(lines):
            raise ValueError(f"two `{kind}` lines of one library: the section shows one run each")
        if lines:
            out += section(lines)
    return "\n".join(out).rstrip() + "\n"


def load(folder=HERE):
    return [json.loads(f.read_text()) for f in sorted(folder.glob("*/*.json"))]


def load_side(folder=HERE):
    """The result lines of `beside` and `filtered` runs."""
    return [json.loads(f.read_text()) for f in sorted(folder.glob("*/*.jsonl"))]


def main(argv):
    text = render(load(), load_side(), HERE)
    if "--check" in argv:
        if not OUT.exists() or OUT.read_text() != text:
            print(f"{OUT.name} is not up to date: run research/752-core-bakeoff/results/make_tables.py")
            return 1
        return 0
    OUT.write_text(text)
    print(f"wrote {OUT}")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
