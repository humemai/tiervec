"""Score the small-memory gates of #331: python -I research/331-small-memory-gates/score.py BARS RUN_DIR [RUN_DIR ...]

BARS is results/331/bars.properties. A RUN_DIR holds the result of one run of the Rust program `small_gate` (rust/examples/small_gate.rs):
`gates.tsv` (gate, check, value, op, bar, status, note) and `result.txt`. The program writes the bar of every check into the row; this script
works the bar out again from the bars file and the run's own shape (dimension, collections of each size, the sum of `bytes_held`), compares it
with the bar in the row and the status with the value, and checks that every check that the run had to make is there. Nothing is typed twice:
a number of a bar comes from the bars file, a number of the run from its files.

Exit code 0: every check of every run passed. 1: a check failed. 3: none failed, but a check was not measured or a gate was not run (never
counted as a pass). 2: a row is not what the bars say, a check is missing or unknown, or a file is malformed."""
import csv
import math
import re
import sys
from pathlib import Path

SIZES = (20, 200, 2000, 20000)


def props(path):
    out = {}
    for line in Path(path).read_text().splitlines():
        line = line.strip()
        if not line or line[0] in "#!":
            continue
        k, _, v = line.partition("=")
        out[k.strip()] = v.strip()
    return out


def shape(text):
    """dimension, collections, rows of each size, bytes_held sum, smoke, kills asked, from the lines of result.txt"""
    start = re.search(r"SMALLGATE-START dim=(\d+) collections=(\d+) rows=(\d+) perSize=\[([\d, ]+)\].* smoke=(true|false)", text)
    data = re.search(r"SMALLGATE-START .* data=(\S+)", text)
    if not start:
        raise ValueError("result.txt has no SMALLGATE-START line")
    per = dict(zip(SIZES, (int(x) for x in start.group(4).split(","))))
    held = re.search(r"SMALLGATE-HELD collections=(\d+) heapOpenMinusClosedBytes=(-?\d+) bytesHeldSum=(\d+)", text)
    asked = re.search(r"SMALLGATE-CRASH kills=\d+ collections=\d+ .*requested=(\d+)", text)
    return {
        "dim": int(start.group(1)),
        "n": int(start.group(2)),
        "per": per,
        "smoke": start.group(5) == "true",
        "data": data.group(1) if data else "unknown",
        "held": int(held.group(3)) if held else None,
        "asked": int(asked.group(1)) if asked else None,
    }


def want_rows(ctx, rows_by_name):
    """the checks that this run had to make"""
    per = ctx["per"]
    names = ["closedHeapBytesPerCollection", "openFilesAfterClose", "emptyHeapBytesPerCollection", "idleHeapBytesAllOpen", "usedHeapOverHeld",
             "peakAnonymousGiB", "threadsAdded", "openFilesPerCollection", "hitsFromOtherCollections"]
    for r in SIZES:
        c = per[r]
        if c == 0:
            continue
        names += [f"idleHeapBytes.rows{r}", f"activeHeapBytes.rows{r}", f"unloadChangedP50Ms.rows{r}", f"unloadChangedP99Ms.rows{r}"]
        if any(n.startswith("unloadWritten") for n in rows_by_name):  # a program from before #710 has no such rows
            names += [f"unloadWrittenP50Ms.rows{r}", f"unloadWrittenP99Ms.rows{r}"]  # the collections of gate 4
        names += [f"coldOpenFirstSearchP50Ms.rows{r}"]
        if rows_by_name.get(f"coldOpenFirstSearchP50Ms.rows{r}", {}).get("status") in ("PASS", "FAIL", "REPORTED"):
            names += [f"coldOpenFirstSearchP99Ms.rows{r}"]
        want = min(max(c // 2, 1), 5)
        if c > want:  # a collection that the gate 4 did not write to: unchanged unload, and a recall
            names += [f"unloadUnchangedP50Ms.rows{r}", f"unloadUnchangedP99Ms.rows{r}", f"recallAt10.rows{r}"]
    if "mixedLoadOneHour" in rows_by_name:
        names += ["mixedLoadOneHour"]
    else:
        if not ctx["smoke"]:  # the mix opens collections of both classes (the smoke has no collection of 20,000 rows)
            names += ["mixedSearchThatOpensP99Ms.small", "mixedSearchThatOpensP99Ms.large"]
        names += ["mixedSearchOpenP50Ms", "mixedSearchOpenP99Ms", "mixedAddP99Ms", "mixedAddMaxMs", "mixedFailedSealsOrMerges", "mixedErrors",
                  "mixedSearchesDoneOfOffered", "mixedAddsDoneOfOffered", "mixedDeletesDoneOfOffered"]
    if "crashSafetyManyCollections" in rows_by_name:
        names += ["crashSafetyManyCollections"]
    else:
        names += ["crashKills", "crashOpenFailures", "crashCheckpointedRowsLost", "crashDeletedIdsReturned", "crashChildEarlyExits"]
    return names


def expected(name, ctx, b):
    """(op, bar) of a check from the bars file, or None for a reported figure that has no bar"""
    f = lambda k: float(b[k])
    dim, per, n = ctx["dim"], ctx["per"], ctx["n"]
    m = re.fullmatch(r"(.+)\.rows(\d+)", name)
    base, rows = (m.group(1), int(m.group(2))) if m else (name, None)
    large = rows is not None and rows >= 20000
    idle = lambda r: f("idle.heapFactor") * r * dim * 4 + f("idle.slackBytes")
    if base == "closedHeapBytesPerCollection":
        return "<=", f("closed.maxHeapBytesPerCollection")
    if base == "openFilesAfterClose":
        return "<=", f("closed.maxOpenFiles")
    if base == "emptyHeapBytesPerCollection":
        return "<=", f("empty.maxHeapBytes")
    if base == "idleHeapBytes":
        return "<=", idle(rows)
    if base == "idleHeapBytesAllOpen":
        return "<=", sum(per[r] * idle(r) for r in SIZES)
    if base == "activeHeapBytes":
        return "<=", f("active.heapFactor") * rows * dim * 4 + f("active.slackBytes")
    if base == "usedHeapOverHeld":
        return "<=", f("memory.heldFactor") * ctx["held"] + f("memory.slackBytesPerCollection") * n
    if base == "peakAnonymousGiB":
        return "<=", f("memory.peakAnonMaxGiB")
    if base == "coldOpenFirstSearchP50Ms":
        return "<=", f("open.large.p50MaxMs" if large else "open.small.p50MaxMs")
    if base == "coldOpenFirstSearchP99Ms":
        return "<=", f("open.large.p99MaxMs" if large else "open.small.p99MaxMs")
    if base in ("unloadUnchangedP50Ms", "unloadChangedP50Ms", "unloadWrittenP50Ms"):
        return "<=", f("unload.p50MaxMs")
    if base in ("unloadUnchangedP99Ms", "unloadChangedP99Ms", "unloadWrittenP99Ms"):
        return "<=", f("unload.p99MaxMs")
    if base == "mixedSearchOpenP50Ms":
        return "<=", f("mixed.searchP50MaxMs")
    if base == "mixedSearchOpenP99Ms":
        return "<=", f("mixed.searchP99MaxMs")
    if name == "mixedSearchThatOpensP99Ms.small":
        return "<=", f("open.small.p99MaxMs") + f("mixed.openExtraMs")
    if name == "mixedSearchThatOpensP99Ms.large":
        return "<=", f("open.large.p99MaxMs") + f("mixed.openExtraMs")
    if name == "mixedAddP99Ms":
        return "<=", f("mixed.addP99MaxMs")
    if name in ("mixedAddMaxMs", "mixedDeleteMaxMs"):
        return "<=", f("mixed.addMaxMs")
    if name in ("mixedDeleteP99Ms", "mixedUnloadP99Ms"):
        return None
    if name == "mixedFailedSealsOrMerges":
        return "<=", f("mixed.failedMaintenance")
    if name == "mixedErrors":
        return "<=", 0.0
    if name in ("mixedSearchesDoneOfOffered", "mixedAddsDoneOfOffered", "mixedDeletesDoneOfOffered"):
        return ">=", f("mixed.operationsDoneMin")
    if base == "recallAt10":
        return ">=", f("recall.min")
    if name == "hitsFromOtherCollections":
        return "<=", 0.0
    if name == "threadsAdded":
        return "<=", f("threads.maxAdded")
    if name == "openFilesPerCollection":
        return "<=", f("files.maxPerCollection")
    if name == "crashKills":
        # only the smoke asks for all of its own kills
        want = min(f("crash.minKills"), ctx["asked"]) if ctx["smoke"] and ctx["asked"] is not None else f("crash.minKills")
        return ">=", want
    if name in ("crashOpenFailures", "crashCheckpointedRowsLost", "crashDeletedIdsReturned", "crashChildEarlyExits"):
        return "<=", 0.0
    raise KeyError(name)


def close(a, b):
    return math.isclose(a, b, rel_tol=2e-6, abs_tol=1e-6)


def score(bars, run):
    """returns (verdict_code, lines)"""
    run = Path(run)
    problems, lines, over = [], [], []
    try:
        ctx = shape((run / "result.txt").read_text())
        rows = list(csv.DictReader((run / "gates.tsv").open(newline=""), delimiter="\t"))
    except (OSError, ValueError) as x:
        return 2, [f"{run}: {x}"]
    if not rows:
        return 2, [f"{run}: gates.tsv has no rows"]
    by = {}
    for r in rows:
        if r["check"] in by:
            problems.append(f"check {r['check']} twice")
        by[r["check"]] = r
    for r in rows:
        name, status = r["check"], r["status"]
        if status not in ("PASS", "FAIL", "NOT-MEASURED", "NOT-RUN", "REPORTED"):
            problems.append(f"{name}: status {status}")
            continue
        if status in ("NOT-MEASURED", "NOT-RUN", "REPORTED") and r["op"] == "none":
            if status == "REPORTED" and name not in ("mixedDeleteP99Ms", "mixedUnloadP99Ms") and not (
                ctx["smoke"] and name == "closedHeapBytesPerCollection"
            ):
                problems.append(f"{name}: a reported figure that has a bar")
            continue
        try:
            exp = expected(name, ctx, bars)
        except KeyError:
            problems.append(f"{name}: a check that the scoring does not know")
            continue
        except TypeError:
            problems.append(f"{name}: the run did not say what its bar needs (bytes held)")
            continue
        if exp is None:
            continue
        op, bar = exp
        value, got_bar = float(r["value"]), float(r["bar"])
        if r["op"] != op or not close(got_bar, bar):
            problems.append(f"{name}: the row says {r['op']} {r['bar']}, the bars file gives {op} {bar:g}")
        ok = not math.isnan(value) and (value <= got_bar if r["op"] == "<=" else value >= got_bar)
        if status == "REPORTED":
            # a smoke reports its timing bars (a busy host is not a fault of the plumbing); any other run keeps them
            if not (ctx["smoke"] and (re.search(r"Ms", name) or "DoneOfOffered" in name)):
                problems.append(f"{name}: a reported figure that has a bar")
            elif not ok:
                over.append(f"  smoke, reported only: {name} value={r['value']} {r['op']} {r['bar']} is over its bar")
            continue
        if (status == "PASS") != ok:
            problems.append(f"{name}: value {r['value']} {r['op']} {r['bar']} is {'a pass' if ok else 'a fail'}, the row says {status}")
    for name in want_rows(ctx, by):
        if name not in by:
            problems.append(f"{name}: the run has no such check")
    count = {s: sum(1 for r in rows if r["status"] == s) for s in ("PASS", "FAIL", "NOT-MEASURED", "NOT-RUN", "REPORTED")}
    gates = sorted({r["gate"] for r in rows}, key=int)
    missing_gates = [str(g) for g in range(1, 12) if str(g) not in gates]
    if missing_gates:
        problems.append(f"no check of gate {', '.join(missing_gates)}")
    lines.append(
        f"{run}: dim={ctx['dim']} collections={ctx['n']} data={ctx['data']} PASS={count['PASS']} FAIL={count['FAIL']} "
        f"NOT-MEASURED={count['NOT-MEASURED']} NOT-RUN={count['NOT-RUN']} REPORTED={count['REPORTED']}"
    )
    for r in rows:
        if r["status"] in ("FAIL", "NOT-MEASURED", "NOT-RUN"):
            lines.append(f"  gate {r['gate']} {r['check']}: {r['status']} value={r['value']} {r['op']} {r['bar']} {r['note']}".rstrip())
    lines.extend(over)
    for p in problems:
        lines.append(f"  PROBLEM {p}")
    if problems:
        return 2, lines
    rehearsal = ctx["data"] == "generated" and not ctx["smoke"]
    if rehearsal:
        lines.append("  generated data: a rehearsal, not the gate (the gate runs on the published vectors, --data)")
    if count["FAIL"]:
        return 1, lines
    if count["NOT-MEASURED"] or count["NOT-RUN"] or rehearsal:
        return 3, lines
    return 0, lines


def main(argv):
    if len(argv) < 3:
        print(__doc__, file=sys.stderr)
        return 2
    bars = props(argv[1])
    worst = 0
    order = {0: 0, 3: 1, 1: 2, 2: 3}  # a malformed run outranks a failed one, which outranks an incomplete one
    for run in argv[2:]:
        try:
            code, lines = score(bars, run)
        except (KeyError, ValueError, TypeError, AttributeError) as x:  # a row that is not what the file format says: not a verdict
            code, lines = 2, [f"{run}: malformed result files: {x!r}"]
        print("\n".join(lines))
        if order[code] > order[worst]:
            worst = code
    return worst


if __name__ == "__main__":
    sys.exit(main(sys.argv))
