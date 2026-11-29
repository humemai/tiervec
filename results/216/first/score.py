#!/usr/bin/env python3
"""tv217m: judges the runs and applies the posted rules. `score.py report OUT` writes OUT/summary.md; `score.py judge RUN` prints one line."""
import re
import sys
from pathlib import Path
from statistics import median

CELLS = {"cand": "candidate policy, sift128, 200k base, 60k adds at 400/s",
         "def": "default policy, sift128, 200k base, 40k adds at 400/s (control)",
         "defdel": "default policy, sift128, 300k base, 31% deleted, 25k adds at 500/s",
         "dbdel": "default policy, dbpedia768, 100k base, 31% deleted, 16k adds at 500/s"}
CONTROL = "def"
THROTTLE_MAX, FOREIGN_MAX, MIN_PAIRS = 0.05, 0.5, 3


def kv(line):
    return dict(re.findall(r"(\w+)=(\S+)", line))


def parse(path):
    d = {"add": {}, "search": {}, "merges": [], "fixed": [], "matched": []}
    for line in Path(path).read_text().splitlines():
        head, _, _ = line.partition(" ")
        if head == "STREAM":
            d["stream"] = kv(line)
        elif head == "HOST":
            d["host"] = kv(line)
        elif head == "ADD":
            d["add"][kv(line)["scope"]] = kv(line)
        elif head == "SEARCH":
            d["search"][kv(line)["scope"]] = kv(line)
        elif head == "MERGE":
            d["merges"].append(kv(line))
        elif head == "FIXED":
            d["fixed"].append(kv(line))
        elif head == "MATCHED":
            d["matched"].append(kv(line))
        elif head == "TV217M-SUMMARY":
            d["status"] = kv(line)["status"]
    return d


def validity(d):
    """(counted, why)"""
    if d.get("status") != "OK" or "stream" not in d or "host" not in d:
        return False, "status is not OK"
    h = d["host"]
    thr = float(h["throttleMs"]) / 1000 / float(h["wallSeconds"])
    foreign = float(h["foreignCores"])
    why = []
    if thr > THROTTLE_MAX:
        why.append(f"throttle {thr:.1%}")
    if foreign > FOREIGN_MAX:
        why.append(f"other processes {foreign:.2f} cores")
    return not why, ", ".join(why) or f"throttle {thr:.1%}, other processes {foreign:.2f} cores"


def figures(d):
    s, a = d["stream"], d["add"]["all"]
    f = {"delay p50 ms": float(a["delayP50ms"]), "delay p99 ms": float(a["delayP99ms"]), "longest delay ms": float(a["delayMaxMs"]),
         "time in add p99 ms": float(a["callP99ms"]), "longest time in add ms": float(a["callMaxMs"]), "adds late over 100 ms": float(a["delayedOver100ms"]),
         "back-pressure waits": float(s["backpressureWaits"]), "seals beside a merge": float(s["sealsBeside"]), "long merges": float(s["longMerges"]),
         "longest merge s": max([float(m["seconds"]) for m in d["merges"]] or [0.0]), "merges": float(s["merges"]), "stream s": float(s["seconds"]),
         "drain s": float(s["drainSeconds"]), "peak MB held": float(s["peakBytesHeld"]) / 1e6}
    for scope, tag in (("all", "all"), ("longmerge", "long")):
        q = d["search"][scope]
        f[f"{tag} searches"] = float(q["n"])
        f[f"{tag} p50 us"] = float(q["p50us"])
        f[f"{tag} p99 us"] = float(q["p99us"])
        f[f"{tag} recall"] = float(q["recall"]) if q["recall"] != "NA" else float("nan")
        f[f"{tag} segments mean"] = float(q["segmentsMean"])
        f[f"{tag} segments max"] = float(q["segmentsMax"])
        f[f"{tag} tail mean"] = float(q["tailMean"])
    return f


def fmt(v):
    if v != v:
        return "NA"
    if abs(v) >= 100:
        return f"{v:,.0f}"
    if abs(v) >= 1:
        return f"{v:.2f}"
    return f"{v:.4f}"


def report(out):
    out = Path(out)
    t = ["# tv217m summary", ""]
    verdicts, p1_read, p1_pass, p2_fail, p3 = {}, [], [], [], None
    for cell, what in CELLS.items():
        rounds = []
        for done in sorted((out / "runs").glob(f"{cell}.r*.done")):
            n = done.name.split(".")[1]
            pair = {}
            for b in ("base", "head"):
                pair[b] = parse(out / "runs" / f"{cell}.{n}.{b}.txt")
            rounds.append((n, pair))
        if not rounds:
            continue
        t += [f"## {cell}: {what}", ""]
        counted = []
        for n, pair in rounds:
            v = {b: validity(pair[b]) for b in pair}
            ok = all(x[0] for x in v.values())
            t.append(f"- {n}: {'counted' if ok else 'NOT counted'} (main: {v['base'][1]}; PR: {v['head'][1]})")
            if ok:
                counted.append((n, figures(pair["base"]), figures(pair["head"])))
        allr = [(n, figures(p["base"]), figures(p["head"])) for n, p in rounds if all("stream" in p[b] for b in p)]
        use = counted if len(counted) >= MIN_PAIRS else allr
        read = len(counted) >= MIN_PAIRS
        t += ["", f"{len(counted)} counted pairs of {len(rounds)}: {'READ' if read else 'NOT READ (figures below are of all pairs, information only)'}", "",
              "| figure (median over pairs) | main | PR | PR / main per pair: median (min to max) |", "| --- | ---: | ---: | ---: |"]
        if not use:
            continue
        for k in use[0][1]:
            bs, hs = [u[1][k] for u in use], [u[2][k] for u in use]
            r = [h / b for b, h in zip(bs, hs) if b]
            rs = f"{median(r):.3f} ({min(r):.3f} to {max(r):.3f})" if r else ""
            t.append(f"| {k} | {fmt(median(bs))} ({fmt(min(bs))} to {fmt(max(bs))}) | {fmt(median(hs))} ({fmt(min(hs))} to {fmt(max(hs))}) | {rs} |")
        t.append("")
        if not read:
            verdicts[cell] = "not read"
            continue
        lines = []
        if cell == CONTROL:
            p3 = all(h["seals beside a merge"] == 0 and h["back-pressure waits"] == 0 and b["back-pressure waits"] == 0 for _, b, h in counted)
            lines.append(f"P3 (no seal beside a merge, no wait, in every counted run): {'PASS' if p3 else 'FAIL'}")
        elif not all(b["back-pressure waits"] > 0 for _, b, h in counted):
            lines.append("P1 not applicable: main did not wait in every counted pair, so no rebuild outlasted the tail")
        else:
            worst_d = max(h["longest delay ms"] / b["longest delay ms"] for _, b, h in counted)
            worst_w = max(h["back-pressure waits"] / b["back-pressure waits"] for _, b, h in counted)
            ok = worst_d <= 0.25 and worst_w <= 0.10
            p1_read.append(cell)
            if ok:
                p1_pass.append(cell)
            lines.append(f"P1 (worst pair: longest delay {worst_d:.4f} of main's, bound 0.25; waits {worst_w:.4f} of main's, bound 0.10): {'PASS' if ok else 'FAIL'}")
        for tag, name in (("all", "P2a, all searches during the writes"), ("long", "P2b, searches during long merges")):
            if not all(b[f"{tag} searches"] >= 100 and h[f"{tag} searches"] >= 100 for _, b, h in counted):
                lines.append(f"{name}: not applicable (fewer than 100 such searches in a run)")
                continue
            p50 = median(h[f"{tag} p50 us"] / b[f"{tag} p50 us"] for _, b, h in counted)
            p99 = median(h[f"{tag} p99 us"] / b[f"{tag} p99 us"] for _, b, h in counted)
            rec = median(h[f"{tag} recall"] - b[f"{tag} recall"] for _, b, h in counted)
            ok = p50 <= 1.10 and p99 <= 1.25 and rec >= -0.005
            if not ok:
                p2_fail.append(f"{cell} {tag}")
            lines.append(f"{name}: p50 ratio {p50:.3f} (bound 1.10), p99 ratio {p99:.3f} (bound 1.25), recall difference {rec:+.5f} (bound -0.005): {'PASS' if ok else 'FAIL'}")
        verdicts[cell] = "; ".join(lines)
        t += lines + [""]
    t += ["## Decision by the posted rules", ""]
    if p3 is None or not p1_read:
        dec = "NOT DECIDED: the control cell or every long-merge cell is not read"
    elif p3 and not p2_fail and p1_pass:
        dec = "A (on by default)"
    else:
        dec = "B (opt-in)"
    t += [f"- P3: {p3}; P1 passes in {p1_pass} of the applicable {p1_read}; P2 failures: {p2_fail or 'none'}", f"- {dec}", ""]
    lay = sorted((out / "runs").glob("layout-*.txt"))
    if lay:
        t += ["## Layouts (information only)", "", "| file | layout | split beam | recall at ef 100 | p50 us at ef 100 | p50 us at recall 0.95 | at 0.99 |", "| --- | --- | --- | ---: | ---: | ---: | ---: |"]
        for p in lay:
            d = parse(p)
            for x in d["fixed"]:
                m = {y["target"]: y.get("p50us", y.get("status")) for y in d["matched"] if y["label"] == x["label"] and y["split"] == x["split"]}
                t.append(f"| {p.stem} | {x['label']} | {x['split']} | {x['recall']} | {x['p50us']} | {m.get('0.95', '')} | {m.get('0.99', '')} |")
    (out / "summary.md").write_text("\n".join(t) + "\n")


if __name__ == "__main__":
    if sys.argv[1] == "report":
        report(sys.argv[2])
    else:
        d = parse(sys.argv[2])
        ok, why = validity(d)
        s = d.get("stream", {})
        a = d.get("add", {}).get("all", {})
        print(f"{'ok' if ok else 'NOT COUNTED'} ({why}); waits {s.get('backpressureWaits')}; sealsBeside {s.get('sealsBeside')}; longMerges {s.get('longMerges')}; longest delay {a.get('delayMaxMs')} ms")
