"""Every candidate side by side: uv run --no-project python -I summary.py <kit> <names.tsv> <driver sha> <adapter sha>.

One table for each size, test (write, aging), host, and core type: none of these is ever mixed. Also reads peers/<host>/, the results folder of another
host. A cell is the median of the counted runs of a name, with
the lowest and highest. The repeat rule (README.txt) is printed per name under each table. After the tables, for each size: memory, save and open,
the drop rule, and the order that fills the places of the database test. test_summary.py checks the rules on made-up rows.
"""

import json
import os
import re
import sys
from pathlib import Path
from statistics import mean, median
from math import prod

RESULT_VERSION = 3

# --- every field of a result line that the table reads: a driver that renames one is followed here and nowhere else ---
def paced(kind, q):
    """Latency from the scheduled start of each operation of the stream."""
    return lambda r: r[kind][f"sched_{q}_us"] / 1000 if r[kind]["n"] else None


def idle(q):
    """Back-to-back searches: the median over the checkpoints of each one's figure. The main search time."""
    return lambda r: median(c[f"idle_{q}_us"] for c in r["checkpoints"]) / 1000


def in_stream(r):
    """The aging test's search time: search p50 from the schedule inside the paced stream, the median of the last six tenths of the operations."""
    return median(t["sched_p50_us"] for t in r["search_by_tenth"][4:]) / 1000


def still_worse(r):
    """The safety rule of the 1m aging test: ((tenth 5, tenth 10) search p50 ms, (checkpoints 4 to 6, 8 to 10) mean recall, (tenth 5, tenth 10) own
    memory MiB, what is still worse), or None for a run that did not get to the end."""
    tenths = [c for c in r["checkpoints"] if c.get("label") == "tenth"]
    if stopped_early(r) or len(tenths) != 10:
        return None
    search = tuple(r["search_by_tenth"][i]["sched_p50_us"] / 1000 for i in (4, 9))
    recall = tuple(mean(c["recall"] for c in part) for part in (tenths[3:6], tenths[7:10]))
    memory = tuple(held_at(tenths[i]) for i in (4, 9))
    worse = [("search", search[1] > search[0] * WORSE_SEARCH), ("recall", recall[1] < recall[0] - TIE - 1e-9), ("memory", memory[1] > memory[0] * WORSE_MEMORY)]
    return search, recall, memory, [name for name, is_worse in worse if is_worse]


def kept(r):
    """Bytes of vectors that a borrowing library does not keep itself: the application has to hold them in memory and on disk. Shown, not in a rule."""
    return r["vectors_caller_must_keep_bytes_end"]


PHASES = ("load", "save", "stream", "end")  # the phases whose peaks are the library's figure; the effort sweep (tune) is ours and is shown apart


def library_peak(key):
    """MiB of the library's own peak, without what the driver held before the adapter opened: the largest of the load, the save, the stream, and the end."""
    return lambda r: max(r["mem"][f"library_peak_{p}"][key] for p in PHASES) / 1024


# the figure that the rules take: total_kib, the anonymous memory and the library's own mapped file pages, the largest sum at one time. anon_kib is used
# for one thing only: to name the candidates whose drop or place would be another without the mapped pages (anonymous_differs)
MEMORY = "total_kib"


def own_memory(r):
    return library_peak(MEMORY)(r)


def held_at(checkpoint):
    """MiB of its own at a checkpoint, without the driver's share (the driver's own count: anonymous memory, its own mapped file pages, shared memory)."""
    return checkpoint["library"][MEMORY] / 1024


def normal_use(r):
    """MiB of its own in normal use: after the last operation and the drain, after malloc_trim, so that freed memory that glibc holds is not counted."""
    return r["mem"]["library_end_trimmed"][MEMORY] / 1024


def order_search(r):
    """The search time of the order, ms: back to back at recall 0.97 at the end of the run (the driver's equal_recall_end.p50_us_at_target), so that a
    library whose recall fell during the stream does not count as faster. A library that does not reach 0.97 is given the time of its best tried effort.
    None when the search failed."""
    e = r["equal_recall_end"]
    if "error" in e:  # the driver records a failed search and keeps the run's other figures: not measured
        return None
    at_target = e["p50_us_at_target"] if e["p50_us_at_target"] is not None else e["hi"]["p50_us"]
    return at_target / 1000


def stream_throttled(r):
    """Seconds that the CPU quota held the run back during the stream (cpu.stat of the control group, throttled_usec), or None."""
    ends = r.get("cgroup_stream") or {}
    a, b = (((ends.get(k) or {}).get("cpu_stat") or {}).get("throttled_usec") for k in ("start", "end"))
    return None if a is None or b is None else (b - a) / 1e6


def written(*phases):
    """MB that the process wrote to disk in these phases of the run (/proc/self/io write_bytes less the cancelled ones)."""
    def get(r):
        io = [r["disk_io"].get(p) for p in phases]
        return None if any(x is None for x in io) else sum(x["write_bytes"] - x["cancelled_write_bytes"] for x in io) / 1e6

    return get


def calls(key, how=sum):
    """A count of the calls of the stream, over the four classes."""
    return lambda r: how(r[c][key] for c in ("search", "add", "update", "delete") if key in r[c])


def control(key):
    return lambda r: ((r.get("aging") or {}).get("fresh_control") or {}).get(key)


def recalls(r):
    return [c["recall"] for c in r["checkpoints"]]


def slowest(r):
    return max(r[k]["sched_max_us"] for k in ("search", "add", "update", "delete") if r[k]["n"]) / 1000


def slower_than_fresh(r):
    ratio = control("aged_over_fresh_search_time")(r)
    return None if ratio is None else (ratio - 1) * 100


def stopped_early(r):
    return bool(r["aborted_at_op"]) or r["ops_done"] < r["ops"]


def met_limits(r):
    return bool(r["meets_limits"])


def unfinished(r):
    """The driver stopped waiting for the maintenance owed at the end (its cap), so the CPU figure is a lower bound."""
    return not r["maintain"]["drain"]["complete"]


def missed_target(r):
    return r["target_met"] is False


EFFORT = ("effort", lambda r: r["setting"])
def reported(*path):
    """A figure of the result line that may be null with a reason: None then, and the table says `none`, never 0."""
    def get(r):
        for key in path:
            r = (r or {}).get(key)
        return r

    return get


def live_files(key):
    return lambda r: None if reported("live_files", key)(r) is None else r["live_files"][key] / 1e6


def checkpoint_wait(r):
    """Seconds that the driver waited at the checkpoints for the maintenance call that was running to end. The paced clock stands still in the wait, so
    that much of a library's maintenance is not beside the timed operations. None when the line does not say."""
    waits = [c.get("quiet_wait_s") for c in r["checkpoints"][1:]]
    return None if any(x is None for x in waits) else sum(waits)


NONE_ROWS = set()


def none_row(title, get, digits):
    NONE_ROWS.add(title)
    return (title, get, digits, "")


LOAD_S = ("load and build, without the flush (s)", lambda r: r["load_s"])
CPU = ("CPU s per 1,000 operations", lambda r: r["cpu_s_per_1000_ops"])
# 0: the adapter cannot save, so nothing was measured
DISK = ("disk at the end, blocks in use (MB)", lambda r: r["size_end"] / 1e6 if r["size_end"] else None)
NOT_FOUND = ("new rows not found", lambda r: r["probe_not_found"])
ASKED = ("of new rows asked", lambda r: r["probe_checked"])
AFTER_BURST = ("recall@10 after the burst", lambda r: (r.get("aging") or {}).get("recall_after_burst"))

SPREAD = 0.05
SMALL_MS, SMALL_DIFF_MS = 0.1, 0.01
TIE = 0.005
WORSE_SEARCH, WORSE_MEMORY = 1.10, 1.10  # the safety rule: the end against the middle
BETTER = 1.3
NO_WORSE_ONE_RUN, NO_WORSE_MEDIANS = 1.10, 1.05
EQUAL_MS, EQUAL_DIFF_MS = 0.1, 0.02
PLACES = {"100k": 4, "1m": 3}  # places of the database test that each size of the library test fills
VERSIONS_PLACED = 2  # at most this many of them are versions of tiervec
EQUAL_SCORE = 1.10  # within 10% of the best one left: equal, and the lowest peak memory gets the place


# title, figure of a run, digits, kind: "" plain, "ms" a time that the repeat rule watches, "rule" another figure that it watches
ROWS = [
    ("recall@10 mean", lambda r: mean(recalls(r)), 4, "recall"),
    ("recall@10 min", lambda r: min(recalls(r)), 4, "recall"),
    (*EFFORT, 0, ""),
    ("search p50, back to back (ms)", idle("p50"), 3, "ms"),
    ("search p99, back to back (ms)", idle("p99"), 3, "ms"),
    ("add p50 (ms)", paced("add", "p50"), 3, "ms"),
    ("add p99 (ms)", paced("add", "p99"), 3, ""),
    ("update p50 (ms)", paced("update", "p50"), 3, "ms"),
    ("update p99 (ms)", paced("update", "p99"), 3, ""),
    ("delete p50 (ms)", paced("delete", "p50"), 3, ""),
    ("delete p99 (ms)", paced("delete", "p99"), 3, ""),
    ("slowest operation (ms), median and worst", slowest, 1, "worst"),
    ("wait for maintenance at checkpoints, off the paced clock of the latencies above; its CPU is in the CPU figure (s)", checkpoint_wait, 1, ""),
    (*LOAD_S, 1, "rule"),
    ("the adapter's own flush to disk in the build (s), not in the load time", lambda r: None if r["load_flush_s"] is None else r["load_flush_s"], 1, ""),
    (*CPU, 3, "rule"),
    ("peak own memory (MiB)", own_memory, 0, "rule"),
    ("of it anonymous: the largest anonymous peak (MiB)", library_peak("anon_kib"), 0, ""),
    ("its own file pages at their peak (MiB)", library_peak("file_kib"), 0, ""),
    ("peak during the effort sweep, in no rule (MiB)", lambda r: r["mem"]["library_peak_tune"][MEMORY] / 1024, 0, ""),
    none_row("open (s), not in the load time", reported("open_s"), 2),
    none_row("CPU over the build (s)", reported("load_cpu_s"), 1),
    none_row("files of its own while it ran, at their peak (MB)", live_files("peak_bytes_sampled"), 1),
    none_row("files of its own at the end of the stream (MB)", live_files("end_bytes"), 1),
    none_row("note: the driver's sampler thread, CPU taken out (s)", reported("cpu", "sampler_thread_s"), 1),
    none_row("note: maintenance calls that found no work, CPU inside the library, counted (s)", reported("maintain", "idle_poll_cpu_s"), 1),
    ("own memory in normal use: at the end after malloc_trim (MiB)", normal_use, 0, ""),
    ("of it anonymous (MiB)", lambda r: r["mem"]["library_end_trimmed"]["anon_kib"] / 1024, 0, ""),
    ("vectors the caller must keep, beside memory and disk (MiB)", lambda r: kept(r) / 2**20, 0, ""),
    (*DISK, 1, ""),
    ("bytes written during the load (MB)", written("load"), 1, ""),
    ("bytes written during the stream and its drain (MB)", written("stream"), 1, ""),
    ("bytes written by the saves (MB)", written("save", "save_end"), 1, ""),
    ("search p50 at equal recall at the end, back to back (ms)", lambda r: None if r["equal_recall_end"].get("p50_us_at_target") is None else r["equal_recall_end"]["p50_us_at_target"] / 1000, 3, ""),
    ("search time for the order (ms): at recall 0.97, or at the best effort when it is not reached", order_search, 3, ""),
    ("dead rows at the end of the stream", lambda r: (r["checkpoints"][-1].get("adapter_stats") or {}).get("dead_rows"), 0, ""),
    ("dead rows after the drain", lambda r: (r.get("adapter_stats_end") or {}).get("dead_rows"), 0, ""),
    ("maintenance still owed at the end (s)", lambda r: r["maintain"]["drain"]["wall_s"], 1, ""),
    ("its CPU (s)", lambda r: r["maintain"]["drain"]["cpu_s"], 1, ""),
    ("full cleanups", lambda r: r["maintain"]["full_cleanups"], 0, ""),
    ("capacity doublings (RaBitQ: its reserve outgrown)", lambda r: doublings(r), 0, ""),
    (*NOT_FOUND, 0, ""),
    (*ASKED, 0, ""),
    ("rows not found when asked again later", lambda r: r["late_probe_not_found"], 0, ""),
    ("of rows asked again", lambda r: r["late_probe_checked"], 0, ""),
]
AGING_ROWS = [
    ("aged minus fresh recall@10", control("aged_minus_fresh"), 4, "recall"),
    ("search time, aged against fresh (%)", slower_than_fresh, 1, ""),
    (*AFTER_BURST, 4, "recall"),
]
STREAM_ROW = ("search p50 in the stream, median of tenths 5 to 10 (ms)", in_stream, 3, "ms")


def rows_for(test):
    """The rows of a table. In the aging tests the search time of the rules and of the repeat rule is the one inside the stream; the back-to-back one is
    still shown."""
    if test == "write":
        return ROWS
    at = next(i for i, row in enumerate(ROWS) if "back to back" in row[0])
    rows = [(*row[:3], "") if "back to back" in row[0] else row for row in ROWS]
    return [*rows[:at], STREAM_ROW, *rows[at:], *AGING_ROWS]
# shown apart: the searches inside the paced stream. They never ask for more runs.
PACED_ROWS = [
    ("search p50 in the paced stream (ms)", paced("search", "p50"), 3, ""),
    ("search p99 in the paced stream (ms)", paced("search", "p99"), 3, ""),
    ("calls over 2 ms", calls("calls_over_2ms"), 0, ""),
    ("of them with a major page fault", calls("over_2ms_with_major_fault"), 0, ""),
    ("of them after more than 1 ms waiting for a CPU", calls("over_2ms_with_runq_wait_over_1ms"), 0, ""),
    ("major page faults in calls", calls("call_major_faults"), 0, ""),
    ("longest wait for a CPU in a call (ms)", lambda r: calls("call_runq_wait_max_us", max)(r) / 1000, 3, ""),
]


def over(values, kind):
    """The spread max/min - 1 when the repeat rule fires on these values, else None."""
    lo, hi = min(values), max(values)
    if kind == "ms" and median(values) < SMALL_MS and hi - lo < SMALL_DIFF_MS:
        return None
    if lo <= 0:
        return None if hi <= 0 else float("inf")
    spread = hi / lo - 1
    return spread if spread > SPREAD else None


def run_env(env):
    """(resources, times held back, seconds held back, mean cores of other programs) of one run."""
    def delta(key):
        v = [int(x) for x in re.findall(rf"{key} (\d+)", env)]
        return v[-1] - v[-2] if len(v) >= 2 else None

    res = re.findall(r"^resources: (.*)$", env, re.M)
    others = re.findall(r"other cores during the run: mean ([0-9.]+)", env)
    usec = delta("throttled_usec")
    return (res[-1] if res else "not recorded", delta("nr_throttled"), None if usec is None else usec / 1e6, float(others[-1]) if others else None)


def package_heat(env):
    """Seconds that heat throttled the CPU package in the measured time of a run, as the kit recorded it (a run above 1% is not counted), or None."""
    said = re.findall(r"^package throttled in the measured time: ([0-9.]+) s", env, re.M)
    return float(said[-1]) if said else None


def neighbourhood(cells, names):
    """Whether the runs of a table had the same resources, and what each one ran into."""
    runs = {label: v for n in names if n in cells for label, v in cells[n]["env"].items()}
    # two differences are by the rules and are said apart: rabitq claims more memory (the driver keeps every row for it), and a setting picked with 1
    # thread runs with 1. Everything else, and the memory of all the others, must be one and the same
    memory = re.compile(r", memory\.max [^,]*, memory_gb [^,]*, expect_gb [^,]*")
    kinds, claims = set(), {}
    for n in names:
        for v in cells.get(n, {}).get("env", {}).values():
            said = memory.search(v[0])
            claims.setdefault("rabitq" if base_name(n) == "rabitq" else "every other", set()).add(said.group(0).lstrip(", ") if said else "")
            kinds.add(re.sub(r", threads \d+", "", memory.sub("", v[0])))
    threads = {n: sorted({m for v in cells[n]["env"].values() for m in re.findall(r", threads (\d+)", v[0])}) for n in names if n in cells}
    one = [n for n, t in threads.items() if t == ["1"]]
    mixed = len({x for n, t in threads.items() if n not in one for x in t}) > 1 or any(len(t) > 1 for t in threads.values())
    if len(kinds) == 1 and "not recorded" not in kinds and not mixed and all(len(c) == 1 for c in claims.values()):
        said = "; ".join(f"{who}: {next(iter(c))}" for who, c in sorted(claims.items()) if next(iter(c)))
        print(f"Equal resources: **yes**, all {len(runs)} runs had {next(iter(kinds))}. Memory by the rules: {said or 'not recorded'}."
              + (f" With 1 thread, as picked: {', '.join(one)}." if one else "") + "\n")
    else:
        print("Equal resources: **NO**: " + " / ".join(sorted({v[0] for v in runs.values()})) + "\n")
    hot = {label: v for n in names if n in cells for label, v in cells[n].get("heat", {}).items()}
    print("| run | times held back by the 2-core limit | seconds held back, whole run | seconds held back in the stream | other programs, mean cores | package throttled by heat, seconds |\n|---|---|---|---|---|---|")
    for label, (_, times, secs, others, in_the_stream) in runs.items():
        shown = ["not measured" if x is None else f"{x:.{d}f}" for x, d in ((times, 0), (secs, 1), (in_the_stream, 1), (others, 2))]
        shown.append("not measured" if hot.get(label) is None else f"{hot[label]:.1f}")
        print(f"| {label} | " + " | ".join(shown) + " |")
    print()


def why_it_failed(folder):
    """The last thing the program said before the kit recorded a failed run, from console.txt, as text to put after the state."""
    path = folder / "console.txt"
    said = path.read_text(errors="replace").splitlines() if path.is_file() else []
    said = [x.strip() for x in said if x.strip() and not x.startswith("CLEAN ")]
    return f" (it said: {said[-1][:300]})" if said else " (it said nothing)"


def count_idle_polls_alike(r):
    """The CPU figure of a result line, counted the same way for every library. The driver asks the adapter for maintenance about 1,000 times a second.
    Of the CPU of the calls that find no work, the part inside the adapter is the library's and stays in; the part of the driver's own loop goes out.
    The driver's figure took both out for five libraries and left both in for Qdrant. Both parts are in the result line. When a call was still running
    as the wait after the stream ended, the driver's poll figure holds the CPU of that call too, which is real work: the figure then stays as it is."""
    cpu, maintain = r["cpu"], r.get("maintain") or {}
    inside = maintain.get("idle_poll_cpu_s")
    if inside is None or not r["ops_done"] or (maintain.get("drain") or {}).get("wait_before_ended") is False:
        return r
    polls = cpu.get("idle_polls_s") or 0.0
    taken = polls if cpu.get("idle_polls_taken_out") else 0.0
    r["cpu_s_per_1000_ops"] += (taken - max(0.0, polls - inside)) * 1000 / r["ops_done"]
    return r


def read(kit, names):
    """(size, test, host, core) -> name -> the runs of it. names: (name, size) -> the line a run of it records; size "1mlong" for the long aging run."""
    groups, notes = {}, []
    for d in sorted((kit / "results").glob("*-r[1-5]")) + sorted((kit / "peers").glob("*/*-r[1-5]")):
        parts = d.name.rsplit("-", 4)
        if len(parts) != 5 or parts[2] not in ("write", "aging", "aginglong"):
            continue
        name, size, test, core, _ = parts
        key = (name, f"{size}long" if test == "aginglong" else size)
        if key not in names:
            continue
        if not (d / "RAN").exists():
            notes.append(f"{d.name}: not counted (still running, or stopped from outside): run it again")
            continue
        if (d / "LINE").read_text().strip() != names[key]:
            notes.append(f"{d.name}: made with other pins or another setting, left out")
            continue
        host = (d / "HOST").read_text().strip()
        cell = groups.setdefault((size, test, host, core), {}).setdefault(name, {"runs": [], "stopped": 0, "failed": [], "env": {}})
        state = (d / "RAN").read_text().strip()
        cell.setdefault("heat", {})[d.name] = package_heat((d / "env.txt").read_text())
        cell["env"][d.name] = (*run_env((d / "env.txt").read_text()), None)
        first_three = cell.setdefault("first", {})  # label -> result of rounds 1 to 3, None for one without a result
        if d.name.endswith(("-r1", "-r2", "-r3")):
            first_three[d.name] = None
        if state != "result":
            cell["failed"].append(f"{d.name}: FAILED, {state}{why_it_failed(d)}")
            continue
        r = count_idle_polls_alike(json.loads((d / "result.jsonl").read_text()))
        r["label"] = d.name
        cell["env"][d.name] = (*cell["env"][d.name][:4], stream_throttled(r))
        # the driver says how long the save after the load took on stderr only, which the run's console.txt holds
        console = (d / "console.txt").read_text(errors="replace") if (d / "console.txt").is_file() else ""
        said = re.findall(r"^saved after the load: \d+ bytes in ([0-9.]+)s$", console, re.M)
        r["save_s"] = float(said[-1]) if said else None
        if r.get("result_version") != RESULT_VERSION:
            sys.exit(f"summary: {d.name} on {host}: result_version {r.get('result_version')}, the kit reads {RESULT_VERSION} only")
        if "error" in r["equal_recall_end"]:
            notes.append(f"**WARNING** {d.name} on {host}: the search at equal recall failed ({r['equal_recall_end']['error']}): the run is left out of the order's search time")
        if "pool rows at the end of the run: LEFT" in (d / "env.txt").read_text():
            notes.append(f"**WARNING** {d.name} on {host}: rows of the pool left memory during the run: an add may hold a read from disk")
        if not r["maintain"]["drain"]["complete"]:
            notes.append(f"{d.name} on {host}: cleanup not finished: maintenance was still owed when the driver stopped waiting, so its CPU figure is a lower bound")
        if doublings(r):
            notes.append(f"**WARNING** {d.name} on {host}: capacity_doublings {doublings(r)}: the reserve was outgrown and the graph copied under the lock, a cost of our adapter's choice, not of the library")
        if d.name in first_three:
            first_three[d.name] = r
        if stopped_early(r):
            cell["stopped"] += 1
            notes.append(f"{d.name} on {host}: stopped early at {r['ops_done']} of {r['ops']} operations")
        else:
            cell["runs"].append(r)
    return groups, notes


def doublings(r):
    """The most capacity_doublings that the adapter reported at any point of a run, or None for an adapter that has no such count."""
    stats = [r.get("adapter_stats_load"), r.get("adapter_stats_end"), *(c.get("adapter_stats") for c in r["checkpoints"])]
    return max((s["capacity_doublings"] for s in stats if s and "capacity_doublings" in s), default=None)


def base_name(name):
    """The name at 100k of a name: without the b200 that its 1m form may carry."""
    return name.removesuffix("b200")


def marked(name, gone):
    return f"{name} (dropped at 100k)" if base_name(name) in gone else name


def table(cells, names, rows, counts_too=True, gone=()):
    shown = [n for n in names if n in cells]
    counts = {n: len(cells[n]["runs"]) + cells[n]["stopped"] + len(cells[n]["failed"]) for n in shown}
    print("| | " + " | ".join(marked(n, gone) for n in shown) + " |\n|---|" + "---|" * len(shown))
    if counts_too:
        print("| runs (all count) | " + " | ".join(str(counts[n]) for n in shown) + " |")
        print("| stopped early (not in the medians) | " + " | ".join(str(cells[n]["stopped"]) for n in shown) + " |")
        print("| crashed, killed by the memory limit, or returned a deleted row | " + " | ".join(str(len(cells[n]["failed"])) for n in shown) + " |")
        print("| runs with cleanup not finished | " + " | ".join(str(sum(unfinished(r) for r in cells[n]["runs"])) for n in shown) + " |")
        print("| runs that met the limits | " + " | ".join(f"{sum(met_limits(r) for r in cells[n]['runs'])} of {counts[n]}" for n in shown) + " |")
        print("| runs that missed the recall target of the effort rule | " + " | ".join(str(sum(missed_target(r) for r in cells[n]["runs"])) for n in shown) + " |")
    for title, get, digits, kind in rows:
        values = {n: [x for r in cells[n]["runs"] if (x := get(r)) is not None] for n in shown}
        medians = {n: median(v) for n, v in values.items() if v}
        ranked = {n: m for n, m in medians.items() if base_name(n) not in gone}
        best = max(ranked.values(), default=0)
        tied = [n for n, m in ranked.items() if best - m < TIE] if kind == "recall" else []
        out = []
        for n in shown:
            v = values[n]
            if not v:
                out.append("unknown" if title.startswith("dead rows") else "none" if title in NONE_ROWS else "not measured")  # qdrant exports no count: never 0
                continue
            if kind == "worst":
                out.append(f"{median(v):.{digits}f}, worst {max(v):.{digits}f}")
                continue
            text = f"{median(v):.{digits}f}"
            if len(v) > 1:
                text += f" ({min(v):.{digits}f} to {max(v):.{digits}f})"
            if n in tied and len(tied) > 1:
                text += " tie"
            if kind in ("ms", "rule") and counts[n] >= 5 and over(v, kind) is not None:
                text += " **varies**"
            if title == CPU[0] and any(unfinished(r) for r in cells[n]["runs"]):
                text = f"≥ {text}, cleanup not finished"
            out.append(text)
        print(f"| {title} | " + " | ".join(out) + " |")
    print()


def by_checkpoint(cells, names, gone=()):
    """recall@10 at each checkpoint of an aging table: the median of the runs, and the lowest run when they differ."""
    shown = [n for n in names if n in cells and cells[n]["runs"]]
    if not shown:
        return
    print("recall@10 at each checkpoint (median of the runs, the lowest run in brackets when lower):\n")
    print("| checkpoint | " + " | ".join(marked(n, gone) for n in shown) + " |\n|---|" + "---|" * len(shown))
    longest = max((r["checkpoints"] for n in shown for r in cells[n]["runs"]), key=len)
    for i, c in enumerate(longest):
        out = []
        for n in shown:
            v = [r["checkpoints"][i]["recall"] for r in cells[n]["runs"] if i < len(r["checkpoints"])]
            low = f" ({min(v):.4f})" if v and min(v) < median(v) else ""
            out.append(f"{median(v):.4f}{low}" if v else "not measured")
        print(f"| {i}: {c.get('label', 'tenth')} at operation {c['op']} | " + " | ".join(out) + " |")
    print()


def aging_end(cells, names, size, test, core, gone=()):
    """The safety rule, run by run, and at 1m who needs the long run."""
    shown = [n for n in names if n in cells and (cells[n]["runs"] or cells[n].get("first"))]
    if not shown:
        return
    print("The end of each run against its middle (the safety rule; tenth 5 to tenth 10, and checkpoints 4 to 6 against 8 to 10):\n")
    print("| run | search p50 in the stream (ms) | mean recall@10 | own memory (MiB) | still worse |\n|---|---|---|---|---|")
    need = []
    for n in shown:
        every = {**{r["label"]: r for r in cells[n]["runs"]}, **cells[n].get("first", {})}
        said = [(label, still_worse(r) if r else None) for label, r in sorted(every.items())]
        for label, x in said:
            if x is None:
                print(f"| {label} | did not get to the end | | | |")
                continue
            search, recall, memory, what = x
            print(f"| {label} | {search[0]:.3f} to {search[1]:.3f} | {recall[0]:.4f} to {recall[1]:.4f} | {memory[0]:.0f} to {memory[1]:.0f} | {', '.join(what) or 'no'} |")
        if sum(bool(x and x[3]) for label, x in said if label.endswith(("-r1", "-r2", "-r3"))) >= 2:
            if base_name(n) not in gone:
                need.append(n)
    print()
    if size == "1m" and test == "aging":
        labels = ", ".join(f"{n} (`{n}-1m-aginglong-{core}-r1`)" for n in need)
        print(f"**Needs the long run:** {labels}.\n" if need else "No name needs the long run by the runs so far.\n")


def repeat_state(cell, rows, size):
    """(whether more runs are due, what the repeat rule says) of one name in one table. At 100k every name gets five runs from the start."""
    count = len(cell["runs"]) + cell["stopped"] + len(cell["failed"])
    if size == "100k" and count < 5:
        return True, f"{count} of its 5 runs, {5 - count} to go"
    first = len(cell.get("first", {}))  # the counted runs of rounds 1 to 3, by label
    if first < 3:
        return True, f"{first} of the first 3 runs, {3 - first} to go"
    three = [r for r in cell["runs"] if r["label"].endswith(("-r1", "-r2", "-r3"))]  # by label: a later round never moves in
    why = []
    for title, get, _, kind in rows:
        if kind not in ("ms", "rule"):
            continue
        v = [x for r in three if (x := get(r)) is not None]
        if len(v) > 1 and (spread := over(v, kind)) is not None:
            why.append(f"{title} {spread * 100:.0f}%")
    if not why:
        return False, "has its 5 runs (the first three agree)" if size == "100k" else "3 runs are enough"
    if count < 5:
        return True, f"**needs r4 and r5** ({', '.join(why)})"
    return False, f"has its 5 runs (the first three spread in {', '.join(why)}); no more"


def repeats(cells, names, rows, size, gone=()):
    print("Repeat rule:\n")
    for n in names:
        if base_name(n) in gone:
            print(f"- {n}: dropped at 100k, no more runs asked")
            continue
        print(f"- {n}: {repeat_state(cells.get(n, {'runs': [], 'stopped': 0, 'failed': []}), rows, size)[1]}")
    for n in names:
        for f in cells.get(n, {}).get("failed", []):
            print(f"- {f}")
    print()


PICK_RULE = (
    "Pick rule, the same for every library: among the settings that meet every limit, the lowest geometric mean of back-to-back search p50 and CPU per "
    "1,000 operations (the lowest CPU alone gave FAISS a weak graph that needed three times the search time at 1,000,000 rows). A pick with a build "
    "effort below 200 also enters round 1 of the 1m write test at 200, and the same rule chooses between the two for the rest of 1m. A library with repeated settings (those within 15% after one run) is decided between those only. A setting that reports cleanups and never cleans up in the "
    "write test is not chosen on it alone: it and its rival are compared on the write test and an aging run of each on development rows. tiervec enters with up to "
    f"{os.environ.get('TIERVEC_ENTER', '5')} versions, at most two of one design, chosen on development rows from the settings step, the version tests' aging runs, and a 1,000,000-row write test: the lead "
    "(`tiervec`) and the others. A version of another design than `segments` enters only when it also beats the best `segments` version in at least one main measure by more than the noise margin."
)
DROP_RULE = (
    "Drop rule: X is dropped when another candidate that meets all limits is, in the write test and in the aging test of the same size, no worse than X "
    "in every main measure and at least 1.3 times better in at least two. Main measures: lowest recall (no worse: within 0.005; not one of the two), "
    "search p50 (write test: the back-to-back searches at the checkpoints; aging test: inside the paced stream, the median of the last six tenths), add p50, update p50, CPU per 1,000 operations, peak own memory, disk, build time. CPU is the library's, its maintenance calls that found no work included and the driver's loop around them not, with the maintenance owed "
    "at the end; own memory is the largest sum at one time of its anonymous memory and its own mapped file pages, without the driver's share. No worse allows 10% when one of the two "
    "has one run, 5% on medians later; times under 0.1 ms are equal when they differ by less than 0.02 ms. A limit failed in the only run is repeated "
    "once. A candidate is dropped by its limits when two or more runs of one test miss one, or when any run crashed, was killed by its memory limit, or "
    "returned a deleted row. An index that cannot be saved has no disk figure: not a reason to drop. A run whose cleanup was not finished when the driver "
    "stopped waiting has a CPU figure that is a lower bound: its candidate drops nobody, its CPU counts as the highest in the order, and the pick takes "
    "its setting only when none finished. The vectors that a library makes its caller keep count as its memory and disk, and that view "
    "decides; the view without them is printed for information. Only the lead decides tiervec against the libraries: the "
    "other versions (tiervec-<version>) drop nobody; each is dropped by the same rule. A candidate dropped at 100k is shown at 1m, marked, and is in no "
    "ranking there."
)
ORDER_RULE = (
    "Order for the places of the database test. Out by its limits at a size: a candidate of which two or more runs of one test miss a numeric limit (recall, "
    "latency, or alike), or any run crashed, was killed by its own memory limit, or returned a deleted row; one miss alone keeps it in, and the table says so. "
    "In the order: the other candidates with runs of both tests that are not dropped by the drop rule, at that size "
    "or at 100k (the lead stays while its limits do not put it out), ordered by the geometric mean of three equal "
    "parts, the smaller the better. Search time: for each test, the back-to-back search p50 at recall 0.97 measured at the end of the run on the tuning queries against the rows "
    "then live (equal_recall_end.p50_us_at_target; the best tried effort when 0.97 is not reached); then the geometric mean of the two tests. CPU: the geometric mean of the CPU per 1,000 operations of both tests. Peak memory (anonymous memory and its own mapped file pages): the highest of normal use after aging (at the end, after malloc_trim), build peak, aging "
    "peak, and save and end peak (the peak memory figure is the largest of the load, save, stream, and end phases; the effort sweep is ours and not in it). A database that uses a library has to hold the vectors that the library makes its caller keep, so they are added to the peak memory, and that view "
    "decides the places; the view without them is printed for information. For each place all candidates within 10% of the best one left count as equal, and the one with the lowest peak memory gets it. At most two are "
    "versions of tiervec. The lead and the first other library always have a place while their limits do not put them out, also when the drop rule drops them (the library: when it leaves no other library in). 100k fills 4 places, 1m fills 3."
)
SAFETY_RULE = (
    "Safety rule of the 1m aging test (4,050,000 operations): a candidate of which at least two of the first three runs are still getting worse at the "
    "end also runs the long stream of 8,100,000 operations, once. Still worse: search p50 in the stream in tenth 10 more than 10% above tenth 5, or the "
    "mean recall of checkpoints 8 to 10 (of the ten at each tenth) more than 0.005 below that of 4 to 6, or own memory at tenth 10 more than 10% above "
    "tenth 5. The long run is shown in its own table and is in no other rule."
)
# main measures where less is better: title, figure of a run (the search time depends on the test), is a time in ms
MAIN = [
    ("search p50", None, True),
    ("add p50", paced("add", "p50"), True),
    ("update p50", paced("update", "p50"), True),
    ("CPU", CPU[1], False),
    ("own memory", own_memory, False),
    ("disk", DISK[1], False),
    ("build time", LOAD_S[1], False),
]


def figures(cell, test):
    """The medians of one name in one table, and what it failed."""
    runs = cell["runs"]
    failures = len(cell["failed"]) + cell["stopped"] + sum(not met_limits(r) for r in runs)
    total = len(runs) + cell["stopped"] + len(cell["failed"])
    out = {"runs": len(runs), "total": total, "failures": failures, "meets": bool(runs) and not failures}
    out["unfinished"] = any(unfinished(r) for r in runs)
    if runs:
        out["back-to-back"] = median(map(idle("p50"), runs))  # the pick rule's search time, in both tests
        out["recall"] = median(min(recalls(r)) for r in runs)
        for title, get, _ in MAIN:
            get = get or (idle("p50") if test == "write" else in_stream)
            v = [x for r in runs if (x := get(r)) is not None]
            out[title] = median(v) if v else None
        held = median(kept(r) for r in runs)  # the second view: the vectors that the caller must keep, in its memory and on its disk
        out["own memory, with kept"] = out["own memory"] + held / 2**20
        out["disk, with kept"] = None if out["disk"] is None else out["disk"] + held / 1e6
    return out


def view(title, with_kept):
    return f"{title}, with kept" if with_kept and title in ("own memory", "disk") else title


def beats(y, x, with_kept=False):
    """Whether y is, in one table, no worse than x in every main measure and BETTER times better in at least two."""
    margin = NO_WORSE_ONE_RUN if min(y["runs"], x["runs"]) == 1 else NO_WORSE_MEDIANS
    # y's CPU is a lower bound: that it is no worse than x cannot be shown, so y drops nobody. An x with a lower bound needs nothing else: a y that is
    # no worse than, or better than, the bound is so against the true figure too.
    if y.get("unfinished"):
        return False
    if y["recall"] < x["recall"] - TIE:
        return False
    better = 0
    for title, _, is_ms in MAIN:
        a, b = y[view(title, with_kept)], x[view(title, with_kept)]
        if a is None or b is None:  # an index that cannot be saved: no disk figure, no reason either way
            continue
        if is_ms and max(a, b) < EQUAL_MS and abs(a - b) < EQUAL_DIFF_MS:
            continue
        if a > b * margin:
            return False
        better += b >= a * BETTER
    return better >= 2


def extra(name):
    """A version of tiervec beside the lead."""
    return name.startswith("tiervec-")


def out_by_limits(groups, size, name):
    """Why a name is out at a size by its limits, or None: any run that crashed, was killed by its own memory limit, returned a deleted row, or failed its
    maintenance; or two or more runs of one test that miss a limit (recall, latency, or a stop far behind the stream). One miss alone keeps it in."""
    cells = {test: pooled(groups, size, test, name) for test in ("write", "aging")}
    if any(c["failed"] or any(r["maintain"].get("error") for r in c["runs"]) for c in cells.values()):
        return "a run crashed, was killed by its memory limit, or returned a deleted row"
    if two := [test for test, c in cells.items() if misses(c) >= 2]:
        return f"two or more runs of the {' and the '.join(two)} test miss a limit"
    return None


def misses(cell):
    """The runs of a cell that miss a limit, those that stopped early among them."""
    return cell["stopped"] + sum(not met_limits(r) for r in cell["runs"])


def drop(size, groups, candidates):
    """name -> (what the drop rule says of it at this size, without the kept vectors, with them). The view with the kept vectors decides."""
    two = [drop_in_view(size, groups, candidates, with_kept) for with_kept in (False, True)]
    return {x: (two[1][x], two[0][x], two[1][x]) for x in candidates}


def drop_in_view(size, groups, candidates, with_kept):
    tables = {}
    for (s, test, host, core), cells in groups.items():
        if s == size and test in ("write", "aging"):
            tables.setdefault(test, []).append({n: figures(c, test) for n, c in cells.items() if n in candidates})
    said = {}
    for x in candidates:
        mine = [t[x] for ts in tables.values() for t in ts if x in t]
        if why := out_by_limits(groups, size, x):
            said[x] = f"**dropped**: {why}"
        elif any(f["failures"] and f["total"] == 1 for f in mine):
            said[x] = "repeat the run that failed a limit once"
        elif not mine or not all(any(x in t and t[x]["runs"] for t in tables.get(test, [])) for test in ("write", "aging")):
            said[x] = "waits: not yet measured in both tests"
        else:
            winner = next(
                (
                    y
                    for y in candidates
                    if y != x
                    and not extra(y)  # several tries on scored rows would favour tiervec: only the lead decides
                    and all(
                        (both := [t for t in tables[test] if x in t and t[x]["runs"] and y in t]) and all(t[y]["meets"] and beats(t[y], t[x], with_kept) for t in both)
                        for test in ("write", "aging")
                    )
                ),
                None,
            )
            said[x] = f"**dropped**: {winner} beats it in both tests" if winner else "stays"
    return said


def no_disk(groups, size):
    return sorted({n for (s, *_), cells in groups.items() if s == size for n, c in cells.items() if c["runs"] and DISK[1](c["runs"][0]) is None})


def asked(names, chosen, size):
    """The names the kit still runs at a size: no b200 outside 1m, and not the half of a pair that pick-1m did not choose."""
    here = [n for n, s in names if s == size]
    pairs = [n[:-4] for n in here if n.endswith("b200") and n[:-4] in chosen]
    gone = {base if chosen[base] != base else f"{base}b200" for base in pairs}
    return [n for n in here if n not in gone]


def better_than_lead(groups, size, names):
    """The other versions that meet every limit and score better than the lead by the pick rule, over the tables of a size that have both. names:
    the candidates of the size, so of a pair of build efforts only the chosen form."""
    lead = next((n for n in names if is_lead(n)), "tiervec")  # its b200 form when pick-1m chose that one
    out = []
    for n in names:
        if not extra(n):
            continue
        pairs = []
        for (s, test, *_), cells in groups.items():
            if s == size and test in ("write", "aging") and n in cells and lead in cells and cells[n]["runs"] and cells[lead]["runs"]:
                pairs.append((figures(cells[n], test), figures(cells[lead], test)))

        def score(f):
            return (f["back-to-back"] * f["CPU"]) ** 0.5

        # a CPU figure that is only a lower bound never wins, as in the pick rule
        if pairs and all(a["meets"] and not a["unfinished"] for a, _ in pairs) and prod(score(a) / score(b) for a, b in pairs) < 1:
            out.append(n)
    return out


def is_lead(name):
    return base_name(name) == "tiervec"


def is_tiervec(name):
    return is_lead(name) or extra(name)


def pooled(groups, size, test, name):
    """The runs of one name in one test of a size, over its tables (a size stays on one host, and a block on one core type: normally one table)."""
    out = {"runs": [], "stopped": 0, "failed": [], "first": {}}
    for (s, t, *_), cells in sorted(groups.items()):
        if s == size and t == test and name in cells:
            c = cells[name]
            out["runs"] += c["runs"]
            out["stopped"] += c["stopped"]
            out["failed"] += c["failed"]
            out["first"].update(c.get("first", {}))
    return out


def spared(groups, size, names, dropped):
    """The dropped names that stay in all the same, because the lead and the first other library always have a place while their limits do not put them
    out: the lead, and, when the drop rule has left no other library in, the best of them by the order."""
    out = {n for n in dropped if is_lead(n) and not out_by_limits(groups, size, n)}
    libraries = [n for n in names if not is_tiervec(n)]
    scores = scored(order_parts(groups, size, names), True)
    if not any(n in scores and n not in dropped for n in libraries):
        out |= {n for n, _ in places({n: scores[n] for n in libraries if n in scores}, 1)}
    return out


def judge(groups, names, chosen):
    """size -> (the names of the size, what is said of those outside the drop rule, the drop rule's verdicts, the names dropped at 100k).

    A candidate dropped at 100k is no candidate at a later size: it drops nobody there and is in no ranking. The lead is the exception while its limits do
    not put it out (out_by_limits), because it always has a place."""
    out, gone = {}, set()
    for size in dict.fromkeys(s for _, s in names):
        here = [n for n, s in names if s == size]
        said = {}
        for base in [n[:-4] for n in here if n.endswith("b200")]:
            if base in chosen:
                other = base if chosen[base] != base else f"{base}b200"
                said[other] = f"not a candidate at {size}: pick-1m chose {chosen[base]}"
            else:
                said[base] = said[f"{base}b200"] = "waits for pick-1m"
        before = set() if size == "100k" else gone
        said.update({n: "dropped at 100k: shown, in no ranking" for n in here if base_name(n) in before})
        judged = drop(size, groups, [n for n in here if n not in said])
        out[size] = (here, said, judged, before)
        if size == "100k":
            dropped = {n for n, v in judged.items() if "**dropped**" in v[0]}
            gone = dropped - spared(groups, size, list(judged), dropped)
    return out


def phase_peak(phase, key=None):
    return lambda r: r["mem"][f"library_peak_{phase}"][key or MEMORY] / 1024


def memory(groups, size, name):
    """The medians, in MiB: normal use after aging and aging peak (aging runs), build peak (the load: the higher of the two tests), and the vectors
    that the caller must keep. None where there is no run."""
    write, aging = (pooled(groups, size, test, name)["runs"] for test in ("write", "aging"))

    def mid(get, runs):
        return median(map(get, runs)) if runs else None

    builds = [mid(phase_peak("load"), runs) for runs in (write, aging) if runs]
    return {
        "normal": mid(normal_use, aging),
        "build": max(builds, default=None),
        "aging": mid(phase_peak("stream"), aging),
        "save_end": max((mid(phase_peak(p), runs) for p in ("save", "end") for runs in (write, aging) if runs), default=None),
        "anonymous": max((mid(phase_peak(p, "anon_kib"), runs) for p in PHASES for runs in (write, aging) if runs), default=None),
        "kept": mid(lambda r: kept(r) / 2**20, aging or write),
    }


def memory_table(groups, size, names, gone):
    print(f"### Memory at {size} (MiB, medians; its anonymous memory and its own mapped file pages, without the driver's share)\n")
    print(
        "| candidate | normal use after aging | build peak | aging peak | save and end peak | live rebuild (calculated: normal use + build peak) "
        "| highest of the four measured | of it anonymous: the highest anonymous figure | vectors the caller must keep, not in the columns before |\n|---|---|---|---|---|---|---|---|---|"
    )
    for n in names:
        m = memory(groups, size, n)
        if m["build"] is None:
            continue
        whole = m["normal"] is not None
        values = [m["normal"], m["build"], m["aging"], m["save_end"], m["normal"] + m["build"] if whole else None, max(m["normal"], m["build"], m["aging"], m["save_end"]) if whole else None, m["anonymous"], m["kept"]]
        print(f"| {marked(n, gone)} | " + " | ".join("not measured" if v is None else f"{v:.0f}" for v in values) + " |")
    print()


def save_table(groups, size, names, gone):
    print(f"### Save and open at {size} (medians of the runs of both tests)\n")
    print("| candidate | save after the load (s) | saved after the load (MB) | saved at the end (MB) | open the saved index again |\n|---|---|---|---|---|")
    for n in names:
        runs = [r for test in ("write", "aging") for r in pooled(groups, size, test, n)["runs"]]
        if not runs:
            continue
        if not any(r["size_after_load"] for r in runs):
            print(f"| {marked(n, gone)} | cannot save | cannot save | cannot save | cannot save |")
            continue
        seconds = [r["save_s"] for r in runs if r.get("save_s") is not None]
        cells = [f"{median(seconds):.1f}" if seconds else "not recorded"]
        cells += [f"{median(r[key] for r in runs) / 1e6:.1f}" for key in ("size_after_load", "size_end")]
        print(f"| {marked(n, gone)} | " + " | ".join(cells) + " | measured in the database test |")
    print()


def order_parts(groups, size, names):
    """name -> the parts of the order, or the reason why the name is not in it."""
    out = {}
    for n in names:
        cells = {test: pooled(groups, size, test, n) for test in ("write", "aging")}
        if why := out_by_limits(groups, size, n):
            out[n] = why
            continue
        if missing := [test for test, c in cells.items() if not c["runs"]]:
            out[n] = f"waits: no {' and no '.join(missing)} run"
            continue
        f = {test: figures(c, test) for test, c in cells.items()}
        m = memory(groups, size, n)
        searches = {test: [x for r in c["runs"] if (x := order_search(r)) is not None] for test, c in cells.items()}
        if failed := [test for test, x in searches.items() if not x]:
            out[n] = f"waits: the search at equal recall failed in every {' and every '.join(failed)} run"
            continue
        low = sum(not r["equal_recall_end"].get("target_met", True) for c in cells.values() for r in c["runs"])
        missed = [f"**1 {test} run misses a limit**" for test, c in cells.items() if misses(c)]
        missed += [f"{low} run(s) did not reach recall 0.97 at the end: its best tried effort counts"] if low else []
        out[n] = {
            "search": {test: median(x) for test, x in searches.items()},
            "cpu": {test: f[test]["CPU"] for test in f},
            "unfinished": [test for test in f if f[test]["unfinished"]],
            "peak": max(m["normal"], m["build"], m["aging"], m["save_end"]),
            "kept": m["kept"],
            "missed": ", ".join(missed) or "none",
        }
    return out


def scored(parts, with_kept):
    """name -> (search ms, CPU, peak MiB, geometric mean of the three) for the names that are in the order."""
    inside = {n: p for n, p in parts.items() if isinstance(p, dict)}
    highest = {test: max((p["cpu"][test] for p in inside.values()), default=0) for test in ("write", "aging")}
    out = {}
    for n, p in inside.items():
        search = prod(p["search"].values()) ** 0.5
        # a CPU figure that is a lower bound never wins a place: it counts as the highest of its test
        cpu = prod(highest[t] if t in p["unfinished"] else v for t, v in p["cpu"].items()) ** 0.5
        peak = p["peak"] + (p["kept"] if with_kept else 0)
        out[n] = (search, cpu, peak, (search * cpu * peak) ** (1 / 3))
    return out


def places(scores, count):
    """The names that get the places, in order, each with why. scores: name -> (.., peak, score)."""
    taken, left = [], dict(scores)
    while left and len(taken) < count:
        full = sum(is_tiervec(n) for n, _ in taken) >= VERSIONS_PLACED
        open_to = [n for n in left if not (full and is_tiervec(n))]
        if not open_to:
            break
        best = min(left[n][3] for n in open_to)
        equal = [n for n in open_to if left[n][3] <= best * EQUAL_SCORE]
        n = min(equal, key=lambda x: (left[x][2], left[x][3], x))
        taken.append((n, f"lowest peak of {len(equal)} within 10%" if len(equal) > 1 else "best one left"))
        del left[n]
    lead = next((n for n in scores if is_lead(n)), None)
    if lead and lead not in [n for n, _ in taken]:
        # the lead takes the place of the last version of tiervec when two are placed or the last place is the only library's; else the last place
        versions = [i for i, (n, _) in enumerate(taken) if is_tiervec(n)]
        only_library_last = len(versions) == len(taken) - 1 and not is_tiervec(taken[-1][0])
        at = versions[-1] if versions and (len(versions) >= VERSIONS_PLACED or only_library_last) else len(taken) - 1
        taken[at] = (lead, "the lead always has a place while its limits do not put it out")
    return taken


def not_final(groups, size, names):
    """The names whose runs of a size are not complete: the five rounds of 100k; at 1m the three rounds, and r4 and r5 where the repeat rule asks."""
    return [n for n in names if any(repeat_state(pooled(groups, size, test, n), rows_for(test), size)[0] for test in ("write", "aging"))]


def decide(groups, size, judgement):
    """The order of one size: the parts of each name, who is dropped and who stays in all the same, and the places without and with the kept vectors."""
    here, said, judged, _ = judgement[size]
    names = [n for n in here if n not in said]
    dropped = {n for n, v in judged.items() if "**dropped**" in v[0]}
    parts = order_parts(groups, size, names)
    stay = spared(groups, size, names, dropped)
    for n in dropped - stay:
        if isinstance(parts[n], dict):
            parts[n] = f"dropped at {size} by the drop rule"
    scores = [scored(parts, with_kept) for with_kept in (False, True)]
    return names, dropped, parts, stay, scores, [places(s, PLACES[size]) for s in scores]


def anonymous_differs(groups, names, chosen, judgement):
    """size -> the names that would be in or out another way (the drop rule, or a place) if the anonymous memory alone were the measure, without their
    mapped file pages. Another order among the same names is not named."""
    global MEMORY

    def outcome(j, size):
        _, dropped, _, _, _, got = decide(groups, size, j)
        here, _, _, gone = j[size]
        dropped = dropped | {n for n in here if base_name(n) in gone}  # out before this size is out all the same
        return dropped, {n: i for i, (n, _) in enumerate(got[1])}

    with_total = {size: outcome(judgement, size) for size in judgement if size in PLACES}
    MEMORY = "anon_kib"
    try:
        other = judge(groups, names, chosen)
        out = {}
        for size, (dropped, at) in with_total.items():
            dropped_2, at_2 = outcome(other, size)
            out[size] = sorted((dropped ^ dropped_2) | (set(at) ^ set(at_2)))
    finally:
        MEMORY = "total_kib"
    return out


def order_section(groups, size, judgement, mapped):
    here, said, judged, gone = judgement[size]
    names, dropped, parts, stay, scores, got = decide(groups, size, judgement)
    count = PLACES[size]
    print(f"### Places in the database test from {size} ({count} places)\n")
    # every name, the dropped ones too: the runs still due can change who is dropped
    waiting = not_final(groups, size, names)
    waiting += [n for n in here if said.get(n) == "waits for pick-1m"]
    if size != "100k" and "100k" in judgement:  # who is out at 100k decides who is in here
        at_100k = [n for n in judgement["100k"][0] if n not in judgement["100k"][1]]
        waiting += [f"{n} (100k)" for n in not_final(groups, "100k", at_100k)]
    if waiting:
        print(f"**Not final**, nothing is picked from an unfinished step: runs are due for {', '.join(waiting)}.\n")
    for title, s, p in zip(("With the vectors that the caller keeps (this view decides)", "Without them, for information"), scores[::-1], got[::-1]):
        print(f"{title}:\n")
        print("| candidate | search time (ms) | CPU s per 1,000 operations | peak memory (MiB) | geometric mean | place | limit misses |\n|---|---|---|---|---|---|---|")
        at = {n: f"{i} ({why})" for i, (n, why) in enumerate(p, 1)}
        for n in sorted(s, key=lambda x: s[x][3]):
            search, cpu, peak, score = s[n]
            print(f"| {n} | {search:.3f} | {cpu:.3f} | {peak:.0f} | {score:.3f} | {at.get(n, 'none')} | {parts[n]['missed']} |")
        print()
    out = [marked(n, gone) for n in here if base_name(n) in gone] + [f"{n}: {why}" for n, why in parts.items() if isinstance(why, str)]
    if out:
        print("Not in the order: " + "; ".join(out) + ".\n")
    for n in sorted(stay):
        who = "lead" if is_lead(n) else "first other library"
        print(f"The drop rule drops {n}; it stays in the order as the {who}, which always has a place while its limits do not put it out.\n")
    if size == "100k":
        lost = [n for n in names if n in dropped - stay]
        print(f"Dropped at 100k, one a line in `dropped-100k.txt` once this is final: {', '.join(lost) or 'none'}.\n")
    lead = next((n for n in names if is_lead(n)), None)
    if lead and (why := out_by_limits(groups, size, lead)):
        print(f"**The lead fails a limit** ({why}). Another version replaces it only after fresh runs on rows not used before.\n")
    without, decides = ([n for n, _ in p] for p in got)
    print(f"**Places: {', '.join(decides) or 'none'}.**\n")
    if without == decides:
        print("Without the kept vectors the places are the same.\n")
    else:
        print(f"For information, without the kept vectors the places would be: {', '.join(without) or 'none'}.\n")
    if mapped:
        print(
            f"**Decided in the database test under equal memory: {', '.join(mapped)}.** They would be in or out another way with the anonymous memory "
            "alone, without the file pages they map, which the kernel can take back under pressure.\n"
        )


def rules(groups, judgement, mapped):
    print(f"## Rules\n\n{PICK_RULE}\n\n{DROP_RULE}\n\n{ORDER_RULE}\n\n{SAFETY_RULE}\n")
    for size, (here, said, judged, gone) in judgement.items():
        print(f"## Results of the rules at {size}\n")
        print(f"### Drop rule at {size}\n\n| candidate | says | without the kept vectors | with them |\n|---|---|---|---|")
        for n in here:
            print(f"| {n} | " + " | ".join(judged[n] if n in judged else (said.get(n, "waits"), "", "")) + " |")
        if missing := no_disk(groups, size):
            print(f"\nNo disk figure (the index cannot be saved): {', '.join(missing)}.")
        for n in better_than_lead(groups, size, [n for n in here if n not in said]):
            print(f"\n{n} scores better than the lead at {size} (pick rule). Reported only: it may become the lead after fresh runs on rows not used so far.")
        print()
        memory_table(groups, size, here, gone)
        save_table(groups, size, here, gone)
        if size in PLACES:
            order_section(groups, size, judgement, mapped[size])


def main():
    kit = Path(sys.argv[1])
    lines = {(n, size): line for n, size, line in (x.split("\t") for x in Path(sys.argv[2]).read_text().splitlines())}
    names = {k: v for k, v in lines.items() if not k[1].endswith("long")}
    every = list(dict.fromkeys(n for n, _ in names))
    groups, notes = read(kit, lines)
    chosen = dict(x.split("\t") for x in Path(sys.argv[5]).read_text().splitlines())  # the choices of pick-1m made with the present pins
    print(f"Driver and tiervec adapter: `{sys.argv[3]}`. Adapters of the other libraries: `{sys.argv[4]}`.\n")
    judgement = judge(groups, names, chosen)
    # a drop at 100k stops the asking for more 1m runs only once every 100k run is there
    settled = "100k" in judgement and not not_final(groups, "100k", [n for n in judgement["100k"][0] if n not in judgement["100k"][1]])
    print(f"`tie`: within {TIE} of the highest recall of the row. `varies`: still more than 5% apart after 5 runs.\n")
    cores = {"p": "performance cores", "e": "efficiency cores"}

    def order(g):
        return (list(dict.fromkeys(s for _, s in names)).index(g[0][0]), g[0][1] != "write", g[0])

    for (size, test, host, core), cells in sorted(groups.items(), key=order):
        print(f"## {size}, {test} stream, {host}, {cores[core]}\n")
        gone = judgement[size.removesuffix("long")][3]
        table(cells, every, rows_for(test), gone=gone)
        if test != "write":
            by_checkpoint(cells, every, gone)
            aging_end(cells, every, size, test, core, gone if settled else ())
        print("Searches inside the paced stream, apart:\n")
        table(cells, every, PACED_ROWS, counts_too=False, gone=gone)
        if test != "aginglong":  # one run each
            repeats(cells, asked(names, chosen, size), rows_for(test), size, gone if settled else ())
        neighbourhood(cells, every)
    rules(groups, judgement, anonymous_differs(groups, names, chosen, judgement))
    note = kit / "results" / "pick" / "anon.txt"  # what the pick found of the same question
    if note.is_file() and note.read_text().strip():
        print(note.read_text())
    overridden = sorted(d.parent.name for d in [*(kit / "results").glob("*-r[1-5]/env.txt"), *(kit / "peers").glob("*/*-r[1-5]/env.txt")] if re.search(r"^KIT overrides: \S", d.read_text(), re.M))
    if overridden:
        print(f"**Runs made with KIT_ overrides, not to be compared:** {', '.join(overridden)}\n")
    if notes:
        print("\n".join(f"- {n}" for n in notes))


if __name__ == "__main__":
    main()
