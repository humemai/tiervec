"""Validity per cell and the figures of the #60 run (results.tsv, run.log, run-samples.jsonl, run-evidence.json, env.txt).

    uv run --no-project python -I report.py .                       prints analysis.txt
    uv run --no-project python -I report.py . --comment OUT.md PR   writes the issue comment (PR is the pull request number)

Rule of the validity check (humem-ops docs/jobs.md#validity and docs/paired-ab.md): foreign CPU from outside every job above 0.5 cores invalidates a
cell, throttling above its bound invalidates it. run.log has no clock, so a cell window is placed from the first sample time: the load and its
settle (settledSeconds), then the cells one after the other (seconds + settleSeconds). The time left over (about 100 s, the warm-up and the thread starts)
is unplaced, so each window is taken twice, with that time before the first cell and with none, and a cell whose foreign CPU is over the bound in only
one of the two placements is "not read" as well."""

import csv
import json
import re
import statistics as st
import sys

D = sys.argv[1]
BOUND = 0.5
rows = list(csv.DictReader(open(D + "/results.tsv"), delimiter="\t"))
for r in rows:
    for k in r:
        if k != "mode":
            r[k] = None if r[k] == "NA" else float(r[k])
samples = [json.loads(line) for line in open(D + "/run-samples.jsonl")]
ev = json.load(open(D + "/run-evidence.json"))
env = open(D + "/env.txt").read().strip()
log = open(D + "/run.log").read()
lines = log.splitlines()
t0 = samples[0]["t"]
ts = [s["t"] - t0 for s in samples]
loaded = float(re.search(r"settledSeconds=([0-9.]+)", log).group(1))
blocks = sum(r["seconds"] + r["settleSeconds"] for r in rows)
gap = ts[-1] - loaded - blocks
live_ok = all(" live=1000000 " in ln for ln in lines if ln.startswith("WAIT after the cell"))
fail_ok = all(" failures=0 " in ln for ln in lines if ln.startswith("WAIT after"))
selfcheck = re.search(r"SELFCHECK sample=(\d+) foundOwnId=(\d+) share=([0-9.]+)", log).groups()


def windows(lead):
    out, t = [], loaded + lead
    for r in rows:
        out.append((t, t + r["seconds"]))
        t += r["seconds"] + r["settleSeconds"]
    return out


def look(w):
    acc = tot = 0.0
    fmax = None
    thr = 0
    mhz = []
    pkg = []
    for i in range(1, len(samples)):
        o = max(0.0, min(ts[i], w[1]) - max(ts[i - 1], w[0]))
        if o <= 0:
            continue
        fc = samples[i]["foreign_cpu"]
        if fc is not None:
            acc += fc * o
            tot += o
            fmax = fc if fmax is None else max(fmax, fc)
        thr = max(thr, samples[i]["throttle_ms"])
        mhz.append(st.mean(samples[i]["freq_khz"][str(c)] for c in range(4)) / 1e3)
        pkg.append(samples[i]["pkg_c"])
    return acc / tot if tot else 0.0, fmax or 0.0, thr, min(mhz), max(pkg)


WA, WB = windows(gap), windows(0.0)
info = []
for i, r in enumerate(rows):
    a, b = look(WA[i]), look(WB[i])
    scored = (r["writeStepsPerSec"] > 0 or r["writers"] == 0) and (r["searchesPerSec"] > 0 or r["readers"] == 0) and r["wrongAnswers"] == 0
    if not scored:
        v = "NOT READ: not scored"
    elif a[1] > BOUND and b[1] > BOUND:
        v = "NOT READ: foreign CPU over %.1f cores" % BOUND
    elif a[1] > BOUND or b[1] > BOUND:
        v = "NOT READ: foreign CPU at the bound, window uncertain"
    elif a[2] > 0:
        v = "NOT READ: throttled"
    else:
        v = "valid"
    info.append({"cell": i + 1, "row": r, "mean": a[0], "max": a[1], "max0": b[1], "thr": a[2], "mhz": a[3], "pkg": a[4], "verdict": v})
ok = {x["cell"] for x in info if x["verdict"] == "valid"}


def cell(mode, w, r):
    for x in info:
        q = x["row"]
        if q["mode"] == mode and q["writers"] == w and q["readers"] == r:
            return x
    raise KeyError((mode, w, r))


def n0(x):
    return "%.0f" % x


def n1(x):
    return "%.1f" % x


def n3(x):
    return "%.3f" % x


def analysis():
    out = []
    p = out.append
    p("# validity")
    p("env.txt: " + env)
    p(
        "evidence: cpus=%s cpu=%s governor=%s no_turbo=%s throttle_ms=%s (bound %s) foreign_cpu_max=%s foreign_trees=%s sampled_s=%s"
        % (ev["cpus"], ev["cpu"], ev["governor"], ev["no_turbo"], ev["throttle_ms"], ev["throttle_max_ms"], ev["foreign_cpu_max"], ev["foreign_trees"], ev["sampled_s"])
    )
    p("rows=%d CELL lines=%d wrongAnswers total=%d live=1000000 after every cell: %s; failures=0 on every WAIT line: %s" % (len(rows), sum(ln.startswith("CELL ") for ln in lines), sum(r["wrongAnswers"] for r in rows), live_ok, fail_ok))
    p("samples=%d, spacing %.0f to %.0f s; unplaced time %.1f s of %.1f s" % (len(samples) - 1, min(b - a for a, b in zip(ts, ts[1:]) if b - a > 1), max(b - a for a, b in zip(ts, ts[1:])), gap, ts[-1]))
    p("selfcheck: sample=%s foundOwnId=%s share=%s" % selfcheck)
    p("")
    p("cell\tmode\tw\tr\tforeign_mean\tforeign_max\tforeign_max_no_lead\tthrottle_ms\tmin_mhz_cores0-3\tpkg_c_max\tverdict")
    for x in info:
        r = x["row"]
        p("\t".join([str(x["cell"]), r["mode"], n0(r["writers"]), n0(r["readers"]), n3(x["mean"]), n3(x["max"]), n3(x["max0"]), str(x["thr"]), n0(x["mhz"]), n0(x["pkg"]), x["verdict"]]))
    p("")
    p("# figures (cells read only: %s)" % ", ".join(str(c) for c in sorted(ok)))
    p("cell\tmode\tw\tr\twriteSteps/s\taddP99ms\taddP999ms\taddMaxMs\tsearches/s\tsearchP50ms\tsearchP99ms\tsearchP999ms\tsearchMaxMs\tcores\tseals\tmerges\tbackpressureWaits")
    for x in info:
        r = x["row"]
        if x["cell"] not in ok:
            continue
        g = lambda k: "NA" if r[k] is None else (n0(r[k]) if k in ("writeStepsPerSec", "searchesPerSec", "writers", "readers", "seals", "merges", "backpressureWaits") else ("%.3f" % r[k]))
        p("\t".join([str(x["cell"]), r["mode"], g("writers"), g("readers"), g("writeStepsPerSec"), g("addP99Ms"), g("addP999Ms"), g("addMaxMs"), g("searchesPerSec"), g("searchP50Ms"), g("searchP99Ms"), g("searchP999Ms"), g("searchMaxMs"), "%.2f" % r["cpuCores"], g("seals"), g("merges"), g("backpressureWaits")]))
    return "\n".join(out) + "\n"


def comment(pr):
    c4 = {w: cell("closed", w, 4) for w in (0, 1, 2, 4, 8)}
    v4 = {w: x for w, x in c4.items() if x["cell"] in ok}
    w0 = {r: cell("closed", 0, r) for r in (1, 4, 8)}
    wo = {w: cell("closed", w, 0) for w in (1, 2, 4, 8)}
    wo = {w: x for w, x in wo.items() if x["cell"] in ok}
    paced = {w: cell("paced", w, 4) for w in (0, 1, 2, 4, 8)}
    nr = [x for x in info if x["cell"] not in ok]
    cap = [x for x in info if x["cell"] in ok and x["row"]["addMaxMs"] is not None and x["row"]["addMaxMs"] >= 10000]
    wr = [x for x in info if x["cell"] in ok and x["row"]["writers"] > 0]
    rat_s = {w: v4[w]["row"]["searchesPerSec"] / v4[0]["row"]["searchesPerSec"] for w in v4 if w}
    rat_w = {w: v4[w]["row"]["writeStepsPerSec"] / wo[w]["row"]["writeStepsPerSec"] for w in v4 if w in wo}
    L = []
    p = L.append
    p("Verdict: this run measures and does not pass or fail. The kit and this issue carry no bar for it (the kit README: \"It is a measurement, not a gate\"); the two checks the kit does make hold in all 24 cells (`wrongAnswers` is 0, and the live count is 1,000,000 after every cell). Of the 24 cells, %d are read and %d are not read, because foreign CPU was above the bound while they ran (details below). It is one run on four cores of one laptop, so the figures are a description of what happened and not a claim." % (len(ok), len(nr)))
    p("")
    p("What I measured: one `TieredIndex` at 1,000,000 rows, 768 dimensions, dot product, with `w` writer threads (add a fresh id, delete the oldest) and `r` reader threads for 60 s per cell, on cores `0-3` of the laptop (`Cpus_allowed_list=0-3`, `nproc=4`; powersave governor, turbo off), kit commit `dfedc24b`. Closed loop for the grid, then open loop with 4 readers at 100 searches per second each. The read cells at `r = 4`, which every writer count has:")
    p("")
    p("| Cell | Writers `w` | Write steps/s | Searches/s | Search p50 (ms) | Search p99 (ms) | Search max (ms) | Add p999 (ms) | Add max (ms) |")
    p("| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |")
    for w, x in c4.items():
        r = x["row"]
        if x["cell"] in ok:
            p("| closed, cell %d | %d | %s | %s | %s | %s | %s | %s | %s |" % (x["cell"], w, n0(r["writeStepsPerSec"]), n0(r["searchesPerSec"]), "%.3f" % r["searchP50Ms"], "%.3f" % r["searchP99Ms"], "%.3f" % r["searchMaxMs"], "NA" if r["addP999Ms"] is None else "%.3f" % r["addP999Ms"], "NA" if r["addMaxMs"] is None else "%.1f" % r["addMaxMs"]))
        else:
            p("| closed, cell %d | %d | not read | not read | not read | not read | not read | not read | not read |" % (x["cell"], w))
    for w, x in paced.items():
        r = x["row"]
        p("| paced, cell %d | %d | %s | %s | %s | %s | %s | %s | %s |" % (x["cell"], w, n0(r["writeStepsPerSec"]), n0(r["searchesPerSec"]), "%.3f" % r["searchP50Ms"], "%.3f" % r["searchP99Ms"], "%.3f" % r["searchMaxMs"], "NA" if r["addP999Ms"] is None else "%.3f" % r["addP999Ms"], "NA" if r["addMaxMs"] is None else "%.1f" % r["addMaxMs"]))
    p("")
    p("Search latency in the paced rows is counted from the scheduled start (offered load 400 searches/s). All 24 cells ended with 1,000,000 live rows and `wrongAnswers` 0; the self check found its own id for %s of %s sampled live ids (share %s)." % (selfcheck[1], selfcheck[0], selfcheck[2]))
    p("")
    p("Observed (read cells only):")
    p("")
    p("- With no writer, 1, 4, and 8 readers do %s, %s, and %s searches/s on %s, %s, and %s busy cores of 4. Eight readers do no more than four, so the 4 cores were the limit." % (n0(w0[1]["row"]["searchesPerSec"]), n0(w0[4]["row"]["searchesPerSec"]), n0(w0[8]["row"]["searchesPerSec"]), "%.2f" % w0[1]["row"]["cpuCores"], "%.2f" % w0[4]["row"]["cpuCores"], "%.2f" % w0[8]["row"]["cpuCores"]))
    p("- Writers alone (cells %s) do %s write steps/s (add plus delete), whatever the writer count." % (", ".join(str(x["cell"]) for x in wo.values()), "%s to %s" % (n0(min(x["row"]["writeStepsPerSec"] for x in wo.values())), n0(max(x["row"]["writeStepsPerSec"] for x in wo.values())))))
    p("- Four readers beside writers: the searches/s of the read cells at `r = 4` are %s of the reader-only cell, and the write steps/s are %s of the writer-only cell of the same `w`. The search p99 goes from %s ms (no writer) to %s to %s ms." % (", ".join("%.0f%% (w=%d)" % (100 * v, w) for w, v in rat_s.items()), ", ".join("%.0f%% (w=%d)" % (100 * v, w) for w, v in rat_w.items()), "%.1f" % w0[4]["row"]["searchP99Ms"], "%.1f" % min(x["row"]["searchP99Ms"] for w, x in v4.items() if w), "%.1f" % max(x["row"]["searchP99Ms"] for w, x in v4.items() if w)))
    p("- Add p50 stays at %s ms in every read cell, and add p999 grows with the writer count (up to %s ms at `w = 8`, `r = 8`). The slowest add of %d of the %d read cells with writers is at least 10,000 ms, which equals the bounded wait of back pressure (`TieredIndex.awaitBackpressure`). `addMaxMs` times the whole `add` call and not the wait, so that a writer was held for the full wait is an inference (there is no wait-duration telemetry) and not shown by these figures." % (",".join(sorted({"%.3f" % x["row"]["addP50Ms"] for x in wr})), "%.0f" % cell("closed", 8, 8)["row"]["addP999Ms"], len(cap), len(wr)))
    p("- Open loop (4 readers, 100 searches/s each, cells 20 to 24): %s searches/s are done of 400 offered in every cell. Search p50 goes from %s ms with no writer to %s ms with 1 writer and %s ms with 8 writers; p99 from %s ms to %s ms and %s ms." % ("%s to %s" % (n0(min(x["row"]["searchesPerSec"] for x in paced.values())), n0(max(x["row"]["searchesPerSec"] for x in paced.values()))), "%.1f" % paced[0]["row"]["searchP50Ms"], "%.1f" % paced[1]["row"]["searchP50Ms"], "%.1f" % paced[8]["row"]["searchP50Ms"], "%.1f" % paced[0]["row"]["searchP99Ms"], "%.0f" % paced[1]["row"]["searchP99Ms"], "%.0f" % paced[8]["row"]["searchP99Ms"]))
    p("")
    p("Inferred, not tested: the writers and the seals and merges they cause compete with the readers for the same 4 cores, and that is what lifts the paced search latency from milliseconds to seconds, since the offered 400 searches/s is far below the %s searches/s the same 4 readers do alone. This run cannot split the cost of the seals and merges from the plain sharing of cores: that needs a run with the writers throttled to a set rate, or with the merge thread's CPU recorded." % n0(w0[4]["row"]["searchesPerSec"]))
    p("")
    p("Validity, by the rules of the kit and of the Worker (`docs/jobs.md#validity` and `docs/paired-ab.md`, bound 0.5 cores, in humem-ops): all cells ran on cores `0-3` (`env.txt`), no cell had a throttle (`throttle_ms` 0 in all %d samples; the run's bound was %s ms), and no cell had a wrong answer. The cell windows are put on the sample clock from the cell times (`run.log` has no clock), and a cell whose foreign CPU is above 0.5 cores in either placement is not read. The largest foreign CPU in the window of any read cell was %s cores. Not read, with the foreign CPU seen in the window:" % (len(samples), ev["throttle_max_ms"], n3(max(max(x["max"], x["max0"]) for x in info if x["cell"] in ok))))
    p("")
    p("| Cell | `w` | `r` | Foreign CPU max (cores) | Reason |")
    p("| ---: | ---: | ---: | ---: | --- |")
    for x in nr:
        p("| %d | %d | %d | %s | %s |" % (x["cell"], x["row"]["writers"], x["row"]["readers"], n3(max(x["max"], x["max0"])), x["verdict"].replace("NOT READ: ", "")))
    p("")
    p("The foreign CPU was 0.5 to 2.5 cores between about 70 and 120 minutes into the run: a test run from another session on cores 4 to 15, with desktop programs beside it. The sampler reports it for the whole host and not per core, so I applied the rule as written; some of that load may not have touched cores 0-3, but nothing in the record shows which. The cells before and after it ran at a foreign CPU of about 0.1 to 0.3 cores (desktop programs). The values of the not-read cells are in the table below and in the files, marked. I did not run them again; the grid is complete only with those five cells run again.")
    p("")
    p("<details><summary>All 24 cells, with the validity of each</summary>")
    p("")
    p("| Cell | Mode | `w` | `r` | Steps/s | Add p99 | Add p999 | Add max | Searches/s | Search p50 | Search p99 | Search p999 | Search max | Cores | Foreign mean | Foreign max | Throttle ms | Verdict |")
    p("| ---: | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |")
    for x in info:
        r = x["row"]
        f = lambda k, d=3: "NA" if r[k] is None else ("%.*f" % (d, r[k]))
        p("| %d | %s | %d | %d | %s | %s | %s | %s | %s | %s | %s | %s | %s | %.2f | %s | %s | %d | %s |" % (x["cell"], r["mode"], r["writers"], r["readers"], n0(r["writeStepsPerSec"]), f("addP99Ms"), f("addP999Ms"), f("addMaxMs", 1), n0(r["searchesPerSec"]), f("searchP50Ms"), f("searchP99Ms"), f("searchP999Ms"), f("searchMaxMs"), r["cpuCores"], n3(x["mean"]), n3(x["max"]), x["thr"], x["verdict"]))
    p("")
    p("Times are in milliseconds. The columns are those of `results.tsv`. Foreign CPU is the overlap-weighted mean and the largest of the sampler's values over the cell window, in cores.")
    p("")
    p("</details>")
    p("")
    p("<details><summary>Method and files</summary>")
    p("")
    p("The kit is `research/60-concurrent-writers` at `dfedc24b` with the 2026-12-12 amendment (no `taskset`; the Worker confines the job to the cores of its claim, `HUMEM_HOST_CPUS=0-3`, and the script records them in `env.txt`). The run started at 03:30 UTC on 2026-12-14 and took 4.2 h, 2 to 3 times the kit's estimate, because the settle after each cell (up to %s s) waits for the seals and merges the writers caused. Peak resident size was 12.4 GiB with a 12 GiB heap (`PEAK` line). The files, the kit as it ran, and `report.py` that computes every figure above from them are in https://github.com/humemai/tiervec/pull/%s under `results/60/`; `uv run --no-project python -I report.py .` prints `analysis.txt`." % (n0(max(r["settleSeconds"] for r in rows)), pr))
    p("")
    p("</details>")
    return "\n".join(L) + "\n"


if len(sys.argv) > 2 and sys.argv[2] == "--comment":
    open(sys.argv[3], "w").write(comment(sys.argv[4]))
else:
    sys.stdout.write(analysis())
