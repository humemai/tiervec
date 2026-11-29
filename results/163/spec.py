"""spec.py of the study snap163 (humemai/tiervec#163): what study.py and report.py need to know about it. The arms, the workloads, the figures,
and the limits of PREREG.md. This file is in SHA256SUMS: a change is a new study."""

KIT = "snap163"
HEADLINE = ("snap163 (tiervec#163): single-thread search of a tier that receives no writes. B = snapshot-reads-163 (1254364) over A = 38bd427, "
            "before the series; Z = A again. Ratios above 1: B is slower.")

FAMS = ("j21", "j25")
ARMS = ("A", "B", "Z")
JVM_FLAGS = ["-Xms1g", "-Xmx1g", "-XX:+AlwaysPreTouch", "--add-modules", "jdk.incubator.vector"]

SEGS, SEG_ROWS, HIDE_EVERY, TAIL_ROWS = 5, 2000, 10, 1999
STATES = ("clean-empty", "clean-tail", "hidden-empty", "hidden-tail")

# one workload per state of the tier; slots: runs of each arm in one unit
WORKLOADS = {s: {"main": "ai.humem.tiervec.TierSearch", "slots": {"smoke": 1, "main": 2}, "timeout": 300, "values": ("search_p50_ns",)}
             for s in STATES}

# (figure, workload, VALUE name, unit of the table, divisor from nanoseconds)
FIGURES = tuple((s, s, "search_p50_ns", "us", 1000.0) for s in STATES)

PHASES = {
    "smoke": {"planned": 1, "cap": 1, "minc": 0},
    "main": {"planned": 24, "cap": 28, "minc": 20},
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
    return {"state": wl, "segs": str(SEGS), "seg_rows": str(SEG_ROWS), "hide_every": str(HIDE_EVERY), "tail_rows": str(TAIL_ROWS),
            "queries": "1000", "warm_passes": "10", "timed_passes": "10", "k": "10", "ef": "100", "dim": "128"}


def states(wl: str, arm: str) -> list:
    """The two STATE lines a run must print, before and after the searches. Both arms must report the same layout."""
    hidden = SEGS * (SEG_ROWS // HIDE_EVERY) if wl.startswith("hidden") else 0
    tail = TAIL_ROWS if wl.endswith("-tail") else 0
    base = {"segments": str(SEGS), "seg_sizes": ",".join([str(SEG_ROWS)] * SEGS), "tail": str(tail), "hidden": str(hidden),
            "live": str(SEGS * SEG_ROWS - hidden + tail), "seals": str(SEGS), "merges": "0", "failures": "0"}
    return [{"when": when, **base} for when in ("before", "after")]


def fake_info(wl: str, arm: str) -> list:
    return ["INFO search_samples=10000 search_p99_ns=200000 search_mean_ns=110000.0 search_gc_collections=0 search_gc_ms=0",
            "INFO tier_bytes_held=1000000 hidden_deleted=0"]


def info_lines(fam: str, wl: str, by: dict, median) -> list:
    """Information only: medians over the runs of the clean rounds."""
    def m(arm: str, key: str) -> float:
        return median([float(r["data"]["info"][key]) for r in by[arm]])
    return [f"{fam} {wl} (medians over runs): p99 us A {m('A', 'search_p99_ns') / 1000:.1f}, B {m('B', 'search_p99_ns') / 1000:.1f}; "
            f"mean us A {m('A', 'search_mean_ns') / 1000:.1f}, B {m('B', 'search_mean_ns') / 1000:.1f}; "
            f"collections in the timed searches A {m('A', 'search_gc_collections'):.0f}, B {m('B', 'search_gc_collections'):.0f}; "
            f"bytes held by the tier A {m('A', 'tier_bytes_held'):.0f}, B {m('B', 'tier_bytes_held'):.0f}"]


def decision_lines(labels: list) -> list:
    cost = [f"{f} {g}" for f, g, label in labels if label == "COST"]
    return ["MEASUREMENT COMPLETE: the acceptance line of #163 (the cost on the query path with no writes is measured and reported) has its figures. "
            + ("No figure is COST." if not cost else "COST in " + ", ".join(cost) + ".") + " The merge is a separate step, taken from the intervals."]
