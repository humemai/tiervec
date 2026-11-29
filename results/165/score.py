"""Judge and report the runs of tvnight-20261129 (tiervec#165). Rules: PREREG.md of this folder.

score.py judge RESULT.json NOISE.jsonl     adds "clean" and "why" to a timed result
score.py clean-rounds CELLDIR              number of search rounds whose two runs are clean
score.py clean-reopen DIR                  number of clean reopen runs
score.py report OUT MODE                   writes OUT/summary.md (MODE smoke: pass or fail only, no figure)
"""
import json
import math
import os
import random
import statistics
import sys
from pathlib import Path

CELLS = ["n1000r200", "n1000r2000", "n10000r200", "n10000r20", "skew", "n100r200", "n100r2000", "n1000r20", "n100r20"]
SHAPES_THAT_DECIDE = ["n1000r200", "n1000r2000", "n10000r200"]
REOPEN_ROWS = ["20", "200", "2000"]


def load(p):
    try:
        return json.loads(Path(p).read_text())
    except (OSError, ValueError):
        return None


def judge(result, noise):
    j = load(result)
    regions = list(j["regions"].values()) if "regions" in j else [j["timed"]]
    start = min(r["start"] for r in regions)
    end = max(r["end"] for r in regions)
    why = []
    for r in regions:
        for key in ("coreThrottleMs", "packageThrottleMs"):
            if r[key] < 0:
                why.append(f"{key} unreadable")
            elif r[key] > 10 * r["seconds"]:
                why.append(f"{key} {r[key]} in {r['seconds']:.1f} s")
    rows = []
    try:
        with open(noise, "rb") as f:
            f.seek(0, 2)
            f.seek(max(0, f.tell() - 4_000_000))
            for line in f.read().decode(errors="ignore").splitlines()[1:]:
                try:
                    x = json.loads(line)
                except ValueError:
                    continue
                if start <= x.get("ts", 0) <= end + 5:
                    rows.append(x)
    except OSError:
        pass
    # a region shorter than the sampling period may hold no row: the first row after it covers it
    if not rows:
        why.append("no noise sample")
    if any(x.get("noisy") for x in rows):
        why.append("noisy: foreign CPU, camera, or sleep")
    if any(x.get("other_bench_cores", 0) > 0.5 for x in rows):
        why.append("another benchmark or build on other cores")
    if any(x.get("timed_trees", 0) >= 2 for x in rows):
        why.append("a second job on the timed cores")
    j["clean"] = not why
    j["why"] = sorted(set(why))
    j["noiseSamples"] = rows
    tmp = Path(str(result) + ".tmp")
    tmp.write_text(json.dumps(j) + "\n")
    os.replace(tmp, result)
    print("clean" if not why else "unclean: " + "; ".join(j["why"]))


def rounds(cell):
    out = []
    for done in sorted(Path(cell).glob("r*.done")):
        r = done.name[:-5]
        per, sh = load(Path(cell) / f"{r}-per.json"), load(Path(cell) / f"{r}-shared.json")
        if per and sh:
            out.append((r, per, sh))
    return out


def clean_rounds(cell):
    return sum(1 for _, a, b in rounds(cell) if a.get("clean") and b.get("clean"))


def reopen_runs(d):
    return [j for j in (load(p) for p in sorted(Path(d).glob("run*.json"))) if j]


def geo(xs):
    return math.exp(sum(math.log(x) for x in xs) / len(xs))


def interval(ratios):
    rng = random.Random(1)
    n = len(ratios)
    b = sorted(geo([ratios[rng.randrange(n)] for _ in range(n)]) for _ in range(10_000))
    return b[249], b[9749]


def mib(x):
    return x / 1048576


def heap_delta(j):
    return j["held"]["heapBytes"] - j["baseline"]["heapBytes"]


def table(head, rows):
    return ["| " + " | ".join(head) + " |", "|" + " --- |" * len(head)] + ["| " + " | ".join(map(str, r)) + " |" for r in rows]


def report_reopen(out):
    lines = ["## Reopen: one tier, checkpoint, close, open, first search (milliseconds)", ""]
    rows, verdicts = [], []
    for r in REOPEN_ROWS:
        runs = reopen_runs(out / "reopen" / f"r{r}")
        clean = [j for j in runs if j.get("clean")]
        if len(clean) < 3:
            verdicts.append(f"- R={r}: not read ({len(clean)} clean runs of {len(runs)}, 3 needed)")
            continue
        t = {k: (statistics.median(j["times"][k]["p50us"] for j in clean) / 1e3,
                 statistics.median(j["times"][k]["p99us"] for j in clean) / 1e3) for k in clean[0]["times"]}
        first = [j["times"]["coldOpenAndFirstSearch"]["p50us"] for j in clean]
        spread = max(first) / min(first)
        if spread > 1.25:
            verdicts.append(f"- R={r}: not read (p50 of cold open and first search differs by {spread:.2f} between runs, limit 1.25)")
            continue
        for k, v in t.items():
            rows.append([r, k, f"{v[0]:.3f}", f"{v[1]:.3f}"])
        p50, p99 = t["coldOpenAndFirstSearch"]
        cheap = p50 <= 10 and p99 <= 50
        unload = (t["checkpointAfterOneAdd"][0] + t["closeAfterCheckpoint"][0] <= 20
                  and t["checkpointUnchanged"][0] + t["closeAfterCheckpoint"][0] <= 20)
        one = clean[0]["oneTier"]
        verdicts.append(f"- R={r}: {len(clean)} clean runs, spread {spread:.2f}, {one['files']} files, {one['fileBytes']} bytes per tier. "
                        f"Cold open and first search p50 {p50:.3f} ms, p99 {p99:.3f} ms: reopen {'CHEAP' if cheap else 'TOO SLOW'} "
                        f"(bar 10 ms and 50 ms). Unload by checkpoint and close: {'CHEAP' if unload else 'TOO SLOW'} (bar 20 ms).")
    return lines + verdicts + [""] + (table(["rows", "step", "p50", "p99"], rows) if rows else []) + [""]


def report_foot(out):
    rows = []
    for p in sorted((out / "foot").glob("*.json")):
        j = load(p)
        shape, layout, state = p.stem.split("-")
        tiers, n = j["tiers"], j["rows"]
        h = heap_delta(j)
        rss = j["held"]["rssBytes"] - j["baseline"]["rssBytes"]
        after = j["afterSearch"]["heapBytes"] - j["baseline"]["heapBytes"]
        rows.append([shape, layout, state, tiers, n, f"{mib(h):.1f}", f"{h / tiers / 1024:.1f}", f"{h / n:.0f}" if n else "-",
                     f"{mib(after):.1f}", f"{mib(rss):.1f}", f"{rss / tiers / 1024:.1f}", f"{rss / n:.0f}" if n else "-",
                     j["held"]["javaThreads"] - j["baseline"]["javaThreads"], j["held"]["osThreads"] - j["baseline"]["osThreads"],
                     j.get("files", "-"), j.get("fileBytes", "-"), f"{mib(j['bytesHeldReported']):.1f}",
                     " ".join(f"{k}={v}" for k, v in j["permits"].items())])
    head = ["shape", "layout", "state", "tiers", "rows", "heap MiB", "heap KiB/tier", "heap B/row", "heap after search MiB", "RSS MiB",
            "RSS KiB/tier", "RSS B/row", "Java threads", "OS threads", "files", "file bytes", "bytesHeld MiB", "permits"]
    lines = ["## Footprint (growth over the baseline of the same JVM, after full collections; not timed)", ""]
    lines += table(head, rows) if rows else ["no run yet"]
    builds = []
    for p in sorted((out / "build").glob("*.json")):
        j = load(p)
        builds.append([p.stem, j["rows"], f"{j['buildSeconds']:.0f}", f"{j['checkpointSeconds']:.1f}",
                       " ".join(f"{k}={v}" for k, v in j["permits"].items())])
    lines += ["", "## Builds (information only, never compared)", ""]
    lines += table(["cell", "rows", "build s", "checkpoint s", "permits"], builds) if builds else ["no build yet"]
    return lines + [""]


def report_search(out):
    lines = ["## Search: one tier per collection against one shared tier with a filter (microseconds)", ""]
    rows, notes, classes, verdicts = [], [], [], {}
    for cell in CELLS:
        d = out / "search" / cell
        rs = rounds(d)
        if not rs:
            continue
        clean = [x for x in rs if x[1].get("clean") and x[2].get("clean")]
        if len(clean) < 4:
            notes.append(f"- {cell}: not read ({len(clean)} clean rounds of {len(rs)}, 4 needed)")
            continue
        arms = {"per": [a["modes"]["own"] for _, a, _ in clean], "shared sized": [b["modes"]["sized"] for _, _, b in clean]}
        if "plain" in clean[0][2]["modes"]:
            arms["shared plain"] = [b["modes"]["plain"] for _, _, b in clean]
        spreads = {k: max(m["p50us"] for m in v) / min(m["p50us"] for m in v) for k, v in arms.items()}
        wide = {k: s for k, s in spreads.items() if s > 1.15}
        if wide:
            notes.append(f"- {cell}: not read (p50 max/min over clean rounds above 1.15: "
                         + ", ".join(f"{k} {s:.2f}" for k, s in wide.items()) + ")")
            continue
        for k, v in arms.items():
            ratio = "-"
            if k != "per":
                q = [m["p50us"] / p["p50us"] for m, p in zip(v, arms["per"])]
                lo, hi = interval(q)
                ratio = f"{geo(q):.3f} [{lo:.3f}, {hi:.3f}]"
            rows.append([cell, k, len(clean), f"{geo([m['p50us'] for m in v]):.1f}",
                         f"{statistics.median(m['p99us'] for m in v):.1f}", f"{statistics.mean(m['recall'] for m in v):.4f}",
                         f"{min(m['minRecall'] for m in v):.2f}", f"{statistics.mean(m['exactShare'] for m in v):.3f}", ratio])
            if cell.startswith("skew"):
                for size in sorted(v[0]["byRows"], key=int):
                    c = [m["byRows"][size] for m in v]
                    classes.append([k, size, c[0]["count"], f"{geo([x['p50us'] for x in c]):.1f}",
                                    f"{statistics.median(x['p99us'] for x in c):.1f}", f"{statistics.mean(x['recall'] for x in c):.4f}"])
        fp, fs = load(out / "foot" / f"{cell}-per-open.json"), load(out / "foot" / f"{cell}-shared-open.json")
        if not (fp and fs):
            notes.append(f"- {cell}: latency read, layout rule not applied (a footprint run is missing)")
            continue
        hp, hs = heap_delta(fp), heap_delta(fs)
        pp = geo([m["p50us"] for m in arms["per"]])
        ps = geo([m["p50us"] for m in arms["shared sized"]])
        rp = statistics.mean(m["recall"] for m in arms["per"])
        rsh = statistics.mean(m["recall"] for m in arms["shared sized"])
        if rp >= rsh - 0.01 and pp <= 1.10 * ps and hp <= 2 * hs:
            verdict = "PER-TIER"
        elif rsh >= 0.95 and ps <= 2 * pp and 2 * hs <= hp:
            verdict = "SHARED"
        else:
            verdict = "TRADE-OFF"
        verdicts[cell] = verdict
        notes.append(f"- {cell}: {verdict} (recall per {rp:.4f}, shared {rsh:.4f}; p50 per/shared {pp / ps:.3f}; heap per/shared {hp / hs:.3f})")
    got = [verdicts.get(c) for c in SHAPES_THAT_DECIDE]
    if None in got:
        overall = "not decided yet: " + ", ".join(c for c in SHAPES_THAT_DECIDE if c not in verdicts) + " not read"
    elif set(got) == {"PER-TIER"}:
        overall = "the documentation recommends one tier per collection"
    elif set(got) == {"SHARED"}:
        overall = "the documentation recommends one shared tier with a filter"
    else:
        overall = "no single recommendation: the documentation states the trade-off per size"
    lines += notes + ["", f"Layout decision: {overall}.", ""]
    if rows:
        lines += table(["cell", "arm", "clean rounds", "p50", "p99", "recall@10", "min recall", "exact share", "p50 shared/per [95%]"], rows)
    if classes:
        lines += ["", "### Skewed mix by collection size", ""] + table(["arm", "rows", "queries", "p50", "p99", "recall@10"], classes)
    return lines + [""]


def report_runs(out):
    lines = ["## Runs that were unclean or failed", ""]
    for p in sorted(out.glob("search/*/*.json")) + sorted(out.glob("reopen/*/run*.json")):
        j = load(p)
        if j and not j.get("clean"):
            lines.append(f"- unclean {p.relative_to(out)}: {'; '.join(j.get('why', ['not judged']))}")
    for p in sorted((out / "fail").glob("*")):
        lines.append(f"- failed {p.name}: {len(p.read_text().splitlines())} time(s), log logs/{p.name}.log")
    return lines + ([] if len(lines) > 2 else ["none"]) + [""]


def report(out, mode):
    out = Path(out)
    if mode == "smoke":
        lines = ["# SMOKE of tvnight-20261129: a setup check, never a result; no figure is printed", ""]
        ok = [p for p in out.rglob("*.json") if (load(p) or {}).get("ok")]
        for kind in ("build", "foot", "search", "reopen"):
            lines.append(f"- {kind}: {sum(1 for p in ok if p.relative_to(out).parts[0] == kind)} runs passed their checks")
        lines += [""] + report_runs(out)
    else:
        lines = ["# tvnight-20261129: many small collections (tiervec#165)", "",
                 "Rules: PREREG.md. A cell that is 'not read' reports no figure.", ""]
        lines += report_reopen(out) + report_search(out) + report_foot(out) + report_runs(out)
    tmp = out / "summary.md.tmp"
    tmp.write_text("\n".join(lines) + "\n")
    os.replace(tmp, out / "summary.md")


if __name__ == "__main__":
    cmd, *a = sys.argv[1:]
    if cmd == "judge":
        judge(a[0], a[1])
    elif cmd == "clean-rounds":
        print(clean_rounds(a[0]))
    elif cmd == "clean-reopen":
        print(sum(1 for j in reopen_runs(a[0]) if j.get("clean")))
    elif cmd == "report":
        report(a[0], a[1])
    else:
        sys.exit(f"unknown command {cmd}")
