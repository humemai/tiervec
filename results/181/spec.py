"""spec.py of the study chunk181 (humemai/tiervec#181): what study.py and report.py need to know about it. The arms, the workloads, the
figures, and the limits of PREREG.md. This file is in SHA256SUMS: a change is a new study."""

KIT = "chunk181"
HEADLINE = ("chunk181 (tiervec#181): write and search of a live graph. B = chunks of 64 slots (570cfcc) over A = chunks of 1,024 slots "
            "(9754ef8, its parent); Z = A again. Ratios above 1: B is slower.")

FAMS = ("j21", "j25")
ARMS = ("A", "B", "Z")
JVM_FLAGS = ["-Xms4g", "-Xmx4g", "-XX:+AlwaysPreTouch", "--add-modules", "jdk.incubator.vector"]

SLOTS_PER_CHUNK = {"A": 1024, "B": 64, "Z": 1024}
ROWS = {"rows10k": 10_000, "rows100k": 100_000}
BUILDS = {"rows10k": 2, "rows100k": 1}
VALUES = ("write_ns_per_row", "search_p50_ns")

# one workload per size; slots: runs of each arm in one unit
WORKLOADS = {
    "rows10k": {"main": "ai.humem.tiervec.GraphSize", "slots": {"smoke": 1, "main": 2}, "timeout": 900, "values": VALUES},
    "rows100k": {"main": "ai.humem.tiervec.GraphSize", "slots": {"smoke": 1, "main": 1}, "timeout": 2400, "values": VALUES},
}

# (figure, workload, VALUE name, unit of the table, divisor from nanoseconds)
FIGURES = (
    ("write10k", "rows10k", "write_ns_per_row", "us/row", 1000.0),
    ("search10k", "rows10k", "search_p50_ns", "us", 1000.0),
    ("write100k", "rows100k", "write_ns_per_row", "us/row", 1000.0),
    ("search100k", "rows100k", "search_p50_ns", "us", 1000.0),
)

PHASES = {
    "smoke": {"planned": 1, "cap": 1, "minc": 0},
    "main": {"planned": 18, "cap": 22, "minc": 15},
}

# the rules (PREREG.md section 5)
MARGIN = 1.03
AA_BAND = (0.97, 1.03)
WIDTH_ANY = 1.15
WIDTH_AT_MARGIN = 1.05
THROTTLE_SHARE = 0.01
RESAMPLES = 10_000
SEED = 1


def params(wl: str) -> dict:
    """The settings of a run, as -Dp.NAME=VALUE and as the PARAMS line that the harness must print back. The same in the smoke and in the study."""
    return {"rows": str(ROWS[wl]), "warm_rows": "10000", "builds": str(BUILDS[wl]), "queries": "1000", "warm_passes": "10",
            "timed_passes": "10", "k": "10", "ef": "100", "dim": "768"}


def states(wl: str, arm: str) -> list:
    """The STATE line a run must print: every row in the graph, and the chunk length of its arm, read from the graph object."""
    n = str(ROWS[wl])
    return [{"rows": n, "size": n, "chunk": str(SLOTS_PER_CHUNK[arm]), "tombstones": "0"}]


def fake_info(wl: str, arm: str) -> list:
    return ["INFO bytes_per_row=4000.0",
            "INFO write_last_tenth_ns_per_row=100000.0 build_gc_collections=1 build_gc_ms=5",
            "INFO search_samples=10000 search_p99_ns=200000 search_mean_ns=110000.0 search_gc_collections=0 search_gc_ms=0"]


def info_lines(fam: str, wl: str, by: dict, median) -> list:
    """Information only: medians over the runs of the clean rounds."""
    def m(arm: str, key: str) -> float:
        return median([float(r["data"]["info"][key]) for r in by[arm]])
    return [f"{fam} {wl} (medians over runs): bytes held per row A {m('A', 'bytes_per_row'):.0f}, B {m('B', 'bytes_per_row'):.0f}; "
            f"write of the last tenth of the rows us/row A {m('A', 'write_last_tenth_ns_per_row') / 1000:.1f}, "
            f"B {m('B', 'write_last_tenth_ns_per_row') / 1000:.1f}; collections in the builds A {m('A', 'build_gc_collections'):.0f}, "
            f"B {m('B', 'build_gc_collections'):.0f} (ms A {m('A', 'build_gc_ms'):.0f}, B {m('B', 'build_gc_ms'):.0f}); "
            f"search p99 us A {m('A', 'search_p99_ns') / 1000:.1f}, B {m('B', 'search_p99_ns') / 1000:.1f}; "
            f"mean us A {m('A', 'search_mean_ns') / 1000:.1f}, B {m('B', 'search_mean_ns') / 1000:.1f}"]


def decision_lines(labels: list) -> list:
    cost = [f"{f} {g}" for f, g, label in labels if label == "COST"]
    if cost:
        return ["DECISION by the rule of PREREG.md section 8: 64 slots does not pass as it is: COST in " + ", ".join(cost)
                + ". Another chunk size is a new study with its own rules."]
    return ["DECISION by the rule of PREREG.md section 8: no figure is COST, so 64 slots passes the timed condition of #181. "
            "This is a no-harm result, not a speed claim; the library tests of #181 are a separate condition."]
