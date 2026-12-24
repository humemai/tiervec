"""One markdown table per size from run folders (result.jsonl, open.json, and host.json) of this kit:
    uv run --no-project python -I summarize.py [--smoke OPS | --each] DIR [DIR ...]

With --each a cell of several runs is the median and then every run, in the order of the folders given. A folder given as
`before:DIR` is a run of tiervec before the change that it is compared with: it has a column of its own.

A run of the arm vec1-ivf also has retrain.json (`vec1retrain`). A column is one arm, a row one measure; with several runs of an arm a cell is the median and, in brackets, the least and the largest.
`call` is the time of the call; `due` is from the moment the operation was due (the limits of #723 are on `due`: recall@10 at least 0.95
at every checkpoint, search p99 at most 100 ms, slowest operation at most 1 s; also no deleted row returned, every probed new row found,
the whole stream done, no error of the maintenance). A run without its figures is listed as incomplete. With --smoke the runs are also checked, and the program exits 1 when a check fails
or a run is incomplete."""
import json
import pathlib
import statistics
import sys

RECHECK = "8-bit codes, exact recheck from the host table"
CODES = "codes only"
FLAT = "vec1: exact, no training"
IVF = "vec1: 64-byte OPQ codes, 200 candidates reranked by the exact vectors in vec1's own table"
BEFORE = "tv-before"  # not an arm: a run given as before:DIR
ARMS = [  # arm of the program, column, group
    ("dkm", "DiskANN3 background", RECHECK),
    ("tv-segments-recheck", "tiervec segments recheck", RECHECK),
    ("tv-onegraph-t5000-recheck", "tiervec onegraph recheck", RECHECK),
    (BEFORE, "tiervec before the change", RECHECK),
    ("tv-segments", "tiervec segments", CODES),
    ("tv-onegraph-t5000", "tiervec onegraph", CODES),
    ("vec1-flat", "vec1 flat (HumemDB today)", FLAT),
    ("vec1-ivf", "vec1 IVF (trained by hand)", IVF),
]
VEC1 = ["vec1-flat", "vec1-ivf"]
# measures of vec1-ivf after the stream (retrain.json): printed only when a column has them
AFTER = [  # name, key, decimals
    ("after the stream: retrain, training s", "retrain_train_s", 1),
    ("after the stream: retrain, rebuild s (holds the write lock)", "retrain_rebuild_s", 1),
    ("recall@10 at the end of the stream, before the retrain", "recall_before_retrain", 3),
    ("recall@10 after the retrain", "recall_after_retrain", 3),
]


def measures(r, o, h):
    """name -> (value, decimals); a value that is None has no meaning for the arm"""
    tv = r["kind"].startswith(("tv-", "vec1-"))  # the index is inside the database file
    bg = r["bg"]
    recall = min((c["recall"] for c in r["checkpoints"]), default=0.0)
    # a vec1 run that was stopped before the first checkpoint has no recall in the stream
    none_scored = r["kind"] in VEC1 and not r["checkpoints"]
    slow = max(r[k]["sched_max_us"] for k in ("search", "add", "update", "delete"))
    tuned = next(s["recall"] for s in r["sweep"] if s["setting"] == r["setting"])
    ok = (
        r["ops_done"] == r["ops"] and recall >= 0.95 and r["search"]["sched_p99_us"] <= 100_000 and slow <= 1_000_000
        and r["violations_deleted_returned"] == 0 and r["probe_not_found"] == 0 and bg["errors"] == 0
    )
    db = o["db_bytes"] / 1e6
    side = 0.0 if tv else o["snapshot_bytes"] / 1e6
    m = {
        "meets the limits": (int(ok), None),
        "lowest recall@10": (None if none_scored else recall, 3),
        "effort": (None if r["kind"] == "vec1-flat" else r["setting"], 0),
        "recall@10 when the effort was chosen": (tuned, 3),
        "that recall reached the target": (int(r["target_met"]), None),
    }
    for k, name in (("p50_us", "search p50 ms, call"), ("p99_us", "search p99 ms, call"),
                    ("sched_p50_us", "search p50 ms, due"), ("sched_p99_us", "search p99 ms, due")):
        m[name] = (r["search"][k] / 1000, 2)
    for op in ("add", "update", "delete"):
        for p in ("p50", "p99"):
            m[f"{op} {p} ms, call"] = (r[op][f"{p}_us"] / 1000, 2)
    m.update({
        "slowest write ms, call": (max(r[k]["max_us"] for k in ("add", "update", "delete")) / 1000, 0),
        "slowest operation ms, due": (slow / 1000, 0),
        "load s": (r["load_s"], 0),
        "peak MiB at load": (r["vmhwm_load_kib"] / 1024, 0),
        "peak MiB in the stream (sampled)": (r["rss_max_stream_kib"] / 1024, 0),
        "MiB at the end": ((r["rss_anon_end_kib"] + r["rss_file_end_kib"]) / 1024, 0),
        "of which anonymous": (r["rss_anon_end_kib"] / 1024, 0),
        "CPU s per 1,000 operations": (r["cpu_s_per_1000_ops"], 2),
        "kB written per changed row": (r["bytes_written_per_changed_row"] / 1000, 1),
        "open s, as the run left it": (o["open_ms"] / 1000, 2),
        "rows replayed at that open": (o.get("replayed_rows"), 0),
        "disk in total MB": (db + side, 0),
        "host rows read per search for the recheck": (bg["rows_per_search"], 1),
        "deleted rows returned": (r["violations_deleted_returned"], 0),
        "new rows not found": (r["probe_not_found"], 0),
        "cores that other programs used": (h.get("other_cores"), 1),
        "share of the time that all tasks waited for a disk, %": (h["disk_stall"] * 100 if h else None, 1),
    })
    return m


def cell(values):
    vs = [v for v, _ in values if v is not None]
    d = values[0][1]
    if not vs:
        return "none"
    if d is None:  # yes or no
        return f"{sum(vs)} of {len(vs)}" if len(vs) > 1 else ("yes" if vs[0] else "no")
    mid = f"{statistics.median(vs):.{d}f}"
    if each and len(vs) > 1:
        return f"{mid}: " + ", ".join(f"{v:.{d}f}" for v in vs)
    return mid if len(vs) == 1 else f"{mid} [{min(vs):.{d}f}, {max(vs):.{d}f}]"


args = sys.argv[1:]
smoke_ops, each = None, False
if args and args[0] == "--each":
    each, args = True, args[1:]
if args and args[0] == "--smoke":
    smoke_ops, args = int(args[1]), args[2:]

runs, problems, stopped, incomplete = {}, [], [], []  # (rows, ops) -> arm -> list of measures
disks = {}  # (rows, ops, arm) -> the disk of each run that names one
for arg in args:
    before = arg.startswith("before:")
    d = pathlib.Path(arg.removeprefix("before:"))
    f = d / "result.jsonl"
    results = [json.loads(x) for x in f.read_text().splitlines()] if f.exists() else []
    opens = [json.loads(x) for x in (d / "open.json").read_text().splitlines()] if (d / "open.json").exists() else []
    # a run of vec1-ivf that failed in its retrain leaves an empty retrain.json
    unfinished = (d / "retrain.json").exists() and not (d / "retrain.json").read_text().strip()
    if len(results) != 1 or len(opens) != 1 or unfinished:
        why = f"{len(results)} results, {len(opens)} open times" + (", no retrain" if unfinished else "")
        incomplete.append(f"{d.name}: incomplete, left out ({why})")
        continue
    r, o = results[0], opens[0]
    h = json.loads((d / "host.json").read_text()) if (d / "host.json").exists() else {}
    m = measures(r, o, h)
    after = json.loads((d / "retrain.json").read_text()) if (d / "retrain.json").exists() else {}
    m.update({name: (after.get(key), dec) for name, key, dec in AFTER})
    c = d / "open-clean.json"
    clean = json.loads(c.read_text().splitlines()[0]) if c.exists() and c.read_text().strip() else {}
    m["open s, after a clean close"] = (clean["open_ms"] / 1000 if clean else None, 2)
    m["rows replayed after a clean close"] = (clean.get("replayed_rows"), 0)
    arm = BEFORE if before else r["kind"]
    runs.setdefault((r["n"], r["ops"]), {}).setdefault(arm, []).append(m)
    if (d / "disk.json").exists():
        disks.setdefault((r["n"], r["ops"], arm), []).append(json.loads((d / "disk.json").read_text())["disk"])
    if r["kind"] in VEC1 and r["aborted_at_op"]:
        stopped.append(
            f"{d.name}: {r['kind']} aborted, too far behind, at operation {r['aborted_at_op']:,} of {r['ops']:,}; "
            "its figures are up to there."
        )
    if smoke_ops is not None:
        checks = {
            "every operation done": r["ops_done"] == smoke_ops and r["aborted_at_op"] == 0,
            "no deleted row returned": r["violations_deleted_returned"] == 0,
            "new rows found": r["probe_checked"] > 0 and r["probe_not_found"] == 0,
            "rows scored": len(r["checkpoints"]) == 10 and all(c["recall"] > 0 for c in r["checkpoints"]),
            "no maintenance error": r["bg"]["errors"] == 0,
            "a clean close saves": r["kind"] != "dkm" or clean.get("replayed_rows") == 0,
            "a seal and a merge": not r["kind"].startswith("tv-") or (r["bg"]["seals"] > 0 and r["bg"]["merges"] > 0),
        }
        problems += [f"{r['kind']}: failed: {k}" for k, v in checks.items() if not v]

if smoke_ops is not None:
    seen = sorted(k for arms in runs.values() for k in arms)
    if seen not in (["dkm"], ["tv-segments-recheck"], sorted(["dkm", "tv-segments-recheck", *VEC1])):
        problems.append(f"the smoke has the runs {seen}, not dkm or tiervec alone, or the four arms")
for (n, ops), arms in sorted(runs.items()):
    cols = [(a, name, group) for a, name, group in ARMS if a in arms]
    if BEFORE in arms:  # the arm that the table is about first, then what it was before
        cols.sort(key=lambda c: {"tv-segments-recheck": 0, BEFORE: 1}.get(c[0], 2))
    print(f"\n{n:,} rows, {ops:,} operations. Compare only columns of one group.\n")
    print("| measure | " + " | ".join(name for _, name, _ in cols) + " |")
    print("|---|" + "---|" * len(cols))
    print("| group | " + " | ".join(group for _, _, group in cols) + " |")
    print("| runs | " + " | ".join(str(len(arms[a])) for a, _, _ in cols) + " |")
    on = [disks.get((n, ops, a), []) for a, _, _ in cols]
    if any(on):
        print("| runs on each disk | " + " | ".join(", ".join(f"{x} {v.count(x)}" for x in sorted(set(v))) or "not recorded" for v in on) + " |")
    for m in arms[cols[0][0]][0]:
        if m in [name for name, _, _ in AFTER] and all(run[m][0] is None for a, _, _ in cols for run in arms[a]):
            continue
        print(f"| {m} | " + " | ".join(cell([run[m] for run in arms[a]]) for a, _, _ in cols) + " |")
if any(a in VEC1 for arms in runs.values() for a in arms):
    print(
        "\nThe vec1 columns keep the vectors once, in vec1's own table (no base table). They are what the other engines are set "
        "against: read them beside either group, with the stored form in mind. A vec1 query uses one thread."
    )
print(
    "\nOpen s, as the run left it: the dkm runs end without the save that a close makes, so this open replays their unsaved changes, "
    "as after a crash (the runs of the layer before had no save at close). tiervec and vec1 closed normally before their open. "
    "After a clean close: dkm only."
)
if any(BEFORE in arms for arms in runs.values()):
    print(
        "\nTiervec segments recheck: the adapter that keeps the codes in chunks of their own (_tv_chunk, _tv_ref). Before the change: "
        "the one run of kit v, without them. Each cell of several runs: the median, then every run."
    )
for p in stopped + incomplete + problems:
    print(p)
if smoke_ops is not None:
    problems += incomplete
sys.exit(1 if problems else 0)
