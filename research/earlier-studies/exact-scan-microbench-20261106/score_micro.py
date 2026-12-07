#!/usr/bin/env python3
"""REMOVE WHEN: the exact-scan-microbench-20261106 study is reported or dropped. score_micro.py OUTDIR [PROBE_SUMMARY]: OUTDIR/r<rep>/jdk<v>/<kind>-t<T>-n<N>-d<dim>/{run.txt,ids.txt,sc/sidecar.summary} -> OUTDIR/score.md.
Descriptive only (README: information study, NO verdict): per JDK and N, one row per arm with the median over reps and [min, max] of the figures; every number is generated from the files here (DECISIONS #240 point 9).
JDKs are never pooled. The SQL-function scan (arm d) is a COPY of the timed study's probe figures (x_us_per_row, native and JVM packages), printed as its own rows with the source named; it is not measured here.
The numpy arm (kind numpyb<B>, directory r<rep>/numpy/) is JDK-independent and has its own section: a REFERENCE YARDSTICK over an array already in RAM, not an ArcadeDB path; rows are never pooled with a JDK's.
Stdlib only: run with `uv run --no-project python -I score_micro.py OUTDIR`."""
import glob, os, re, statistics, sys

O = os.path.abspath(sys.argv[1])
PROBE = sys.argv[2] if len(sys.argv) > 2 else os.path.join(os.path.dirname(os.path.abspath(__file__)), "../exact-vs-graph-agent-memory-20261101/probe-summary.txt")
cells = {}   # (jdk, kind, T, N, dim) -> list of dict per rep
bad = []
for run in sorted(glob.glob(f"{O}/r*/jdk*/*/run.txt") + glob.glob(f"{O}/r*/numpy/*/run.txt")):
    d = os.path.dirname(run); m = re.match(r".*/r(\d+)/(?:jdk(\d+)|(numpy))/(\w+)-t(\d+)-n(\d+)-d(\d+)$", d)
    if not m: continue
    rep, jdk, kind, T, N, dim = int(m[1]), (m[2] or "np"), m[4], int(m[5]), int(m[6]), int(m[7])
    txt = open(run, errors="replace").read()
    if not re.search(r"^CHECK ok", txt, re.M): bad.append(f"{d}: no CHECK ok"); continue
    res = {a: float(b) for a, b in re.findall(r"^RESULT (\S+) (\S+)", txt, re.M)}
    ph = {}
    for line in re.findall(r"^PHASE .*$", txt, re.M):
        f = line.split(); ph[f[1]] = {f[i]: float(f[i + 1]) for i in range(2, len(f) - 1, 2) if re.match(r"^-?[\d.]+$", f[i + 1])}
    sc = {}
    p = f"{d}/sc/sidecar.summary"
    if os.path.exists(p):
        sc = dict(kv.split("=", 1) for kv in open(p).read().split() if "=" in kv)
    ids = {}
    if os.path.exists(f"{d}/ids.txt"):
        for l in open(f"{d}/ids.txt"):
            a = l.split(); ids[(a[0], int(a[1]))] = set(int(x) for x in a[2].split(",") if x != "-1")
    info = {a: b for a, b in re.findall(r"^INFO (\S+) (.*)$", txt, re.M)}
    cells.setdefault((jdk, kind, T, N, dim), []).append({"rep": rep, "res": res, "ph": ph, "sc": sc, "ids": ids, "info": info, "txt": txt, "dir": d})

def med(v):
    v = [x for x in v if x is not None]
    return (statistics.median(v), min(v), max(v), len(v)) if v else None
def fmt(t, nd=2):
    if t is None: return "-"
    return f"{t[0]:.{nd}f} [{t[1]:.{nd}f}, {t[2]:.{nd}f}]"
def kb(x): return None if x is None else x / 1024.0

probe = {}
try:
    for l in open(PROBE):
        m = re.match(r"(\w+) n(\d+) RESULT x_us_per_row ([\d.]+) us RESULT q_p50_ms ([\d.]+) ms", l)
        if m: probe[(m[1], int(m[2]))] = (float(m[3]), float(m[4]))
except OSError: pass

HDR = "| arm | threads | n | p50 us | p95 us | us per row (p50) | q/s | process CPU ms per query | peak RSS MiB (inproc) | settled RSS MiB | settled anon / file MiB | PSS peak MiB (sidecar) | graph build s |"
def label_of(kind):
    if kind == "scalar": return "scalar loop"
    if kind == "vec": return "jvector VectorUtil"
    if kind == "graph": return "jvector graph"
    m = re.match(r"numpyb(\d+)$", kind)
    return f"numpy float32 B={m[1]} (per query = batch / B)" if m else kind
def rowline(kind, T, reps, metric):
    g = lambda k: med([r["res"].get(f"{metric}_{k}") for r in reps])
    peak = med([kb(r["ph"].get(f"{metric}_timed_end", {}).get("vmhwm_kb")) for r in reps])
    sett = med([kb(r["ph"].get("end_gc", {}).get("vmrss_kb")) for r in reps])
    san = med([kb(r["ph"].get("end_gc", {}).get("rssanon_kb")) for r in reps]); sfl = med([kb(r["ph"].get("end_gc", {}).get("rssfile_kb")) for r in reps])
    pss = med([float(r["sc"]["pss_peak_mib"]) if r["sc"].get("pss_peak_mib", "NA") not in ("NA", "") else None for r in reps])
    bt = med([r["res"].get("build_s") for r in reps]) if kind == "graph" else None
    cpu = g("cpu_s_per_query"); cpu = None if cpu is None else tuple(x * 1e3 for x in cpu[:3]) + (cpu[3],)
    return f"| {label_of(kind)} {metric} | {T} | {len(reps)} | {fmt(g('lat_p50_us'), 1)} | {fmt(g('lat_p95_us'), 1)} | {fmt(g('us_per_row_p50'), 4)} | {fmt(g('qps'), 1)} | {fmt(cpu, 2)} | {fmt(peak, 0)} | {fmt(sett, 0)} | {fmt(san, 0)} / {fmt(sfl, 0)} | {fmt(pss, 0)} | {fmt(bt, 1)} |"

out = ["# exact-scan-microbench-20261106: score (information only, NO verdict, no claim beyond the hosts and JDKs listed)\n",
       f"Source: `{O}`. Medians over reps with [min, max]; n = number of reps in the cell. Latency = one top-10 query over N in-memory 768-d float vectors. Peak RSS = VmHWM reset at the start of the timed loop (in-process, `inproc`); settled RSS = after System.gc() at the end (`inproc`); PSS = `sidecar` peak.\n"]
for jdk in sorted({k[0] for k in cells if k[0] != "np"}):
    host = [c for k, v in cells.items() if k[0] == jdk for c in v][0]["info"]
    out += [f"\n## JDK {jdk}\n", f"- runtime `{host.get('java', '?')}`; jvector provider `{host.get('jvector_provider', '?')}`; Vector API species `{host.get('vector_api_species_preferred', '?')}`; {host.get('cpu_model', '?')}; ISA `{host.get('cpu_isa', '?')}`; affinity of the first cell `{host.get('cpus_seen', '?')}`; flags `{host.get('jvm_args', '?')}`; vmflag UseAVX {host.get('vmflag', '?')}"]
    for N in sorted({k[3] for k in cells if k[0] == jdk}):
        raw_mb = N * 768 * 4 / 1048576.0
        out += [f"\n### N = {N} (raw vectors {raw_mb:.1f} MiB = N x 768 x 4 bytes)\n", HDR, "|---|---|---|---|---|---|---|---|---|---|---|---|---|"]
        exact_ref = {}
        for (j, kind, T, n, dim), reps in sorted(cells.items(), key=lambda kv: (kv[0][1] != "scalar", kv[0][1], kv[0][2])):
            if j != jdk or n != N: continue
            for metric in (["graph"] if kind == "graph" else ["cos", "dot"]):
                out.append(rowline(kind, T, reps, metric))
        # agreement of ids with the scalar cosine arm of the same rep (exact arms: 1.0 up to ties; graph: recall@10)
        out.append("")
        ref = {r["rep"]: r["ids"] for r in cells.get((jdk, "scalar", 1, N, 768), [])}
        for (j, kind, T, n, dim), reps in sorted(cells.items()):
            if j != jdk or n != N or kind == "scalar" or not ref: continue
            for metric in (["graph"] if kind == "graph" else ["cos"]):
                vals = []
                for r in reps:
                    rr = ref.get(r["rep"]);
                    if not rr: continue
                    ov = [len(r["ids"][(metric, i)] & rr[("cos", i)]) / 10.0 for i in range(50) if (metric, i) in r["ids"] and ("cos", i) in rr]
                    if ov: vals.append(statistics.mean(ov))
                out.append(f"- {kind} T{T} {metric}: mean overlap of top-10 with the scalar cosine arm over the first 50 queries, per rep: {', '.join(f'{v:.4f}' for v in vals)}" + (" (recall@10 of the graph, efSearch 100)" if kind == "graph" else " (an exact arm should read 1.0 up to float32 ties; dot equals cosine only for unit-norm vectors)"))
        for pkg in ("native", "jvm"):
            if (pkg, N) in probe:
                u, q = probe[(pkg, N)]; out.append(f"- arm d, SQL function scan, {pkg} wheel, COPIED from the timed study probe ({os.path.basename(PROBE)}): {u:.4f} us per row, p50 {q:.3f} ms per query (12-turn probe, the scan is parallel inside the engine; the host, cores and JDK differ from this study)")
        for pkg in ("native", "jvm"):
            qs = []
            for f in glob.glob(os.path.expanduser(f"~/repos/humemai/arcadedb-embedded-python/.notes/bench/repros/exact-vs-graph-memory-profile-20261106/out-*/r*/{pkg}-d768-n{N}/query-X/run.txt")):
                m = re.search(r"^RESULT q_p50_ms (\S+)", open(f, errors="replace").read(), re.M)
                if m: qs.append(float(m[1]))
            if qs: out.append(f"- arm d, SQL function scan, {pkg} wheel, MEASURED in the memory-profile study (query X cells, cores 8-13, 6 cores for the engine's parallel scan, 100 queries, other process and JDK setup): p50 {statistics.median(qs):.3f} ms per query over reps {', '.join(f'{x:.3f}' for x in qs)}, {statistics.median(qs) * 1e3 / N:.4f} us per row")
        if not any((p, N) in probe for p in ("native", "jvm")) and probe and N in (1000, 3000):
            u = probe.get(("native", 10000)) or probe.get(("jvm", 10000))
            out.append("- arm d (SQL function scan): no probe at this N; the probe figures are per row (0.58 to 0.87 us at 10k to 100k), so N x that per row would be a derived number: not printed as a measurement.")
npk = sorted({k for k in cells if k[0] == "np"})
if npk:
    h = [c for k, v in cells.items() if k[0] == "np" for c in v][0]["info"]
    out += ["\n## numpy arm (JDK-independent, one process per cell, never pooled with a JDK section)\n",
            "- REFERENCE YARDSTICK, NOT AN ArcadeDB PATH: this arm times only the scan over an array already in RAM. Reading the vectors out of ArcadeDB into numpy first (the transfer cost) is not included and is a separate finding. No claim about ArcadeDB follows from the numpy rows alone.",
            f"- python `{h.get('python', '?')}`; numpy `{h.get('numpy', '?')}`; BLAS build `{h.get('numpy_blas_build', '?')}`; BLAS in force (threadpoolctl) `{h.get('threadpool', '?')}`; numpy SIMD `{h.get('numpy_simd', '?')}`; {h.get('cpu_model', '?')}; ISA `{h.get('cpu_isa', '?')}`; env `{h.get('blas_env', '?')}`; affinity of the last cell `{h.get('cpus_seen', '?')}`",
            "- threads = BLAS threads (OPENBLAS/OMP/MKL_NUM_THREADS), one core each on 8-11 as the Java arms. B = queries per batch; latency per query = (time of the whole batch) / B, a per-batch figure divided by B, not the latency one caller sees (that is the batch time, `batch p50` below). Percentiles are over batches (B = 8 and 32: at least 5 timed batches). Score buffer preallocated float32 (B, N); cos = base inverse norms computed once outside the timed loop and applied in the timed step, query norms outside; top-10 by `np.argpartition` plus a sort of 10. Peak/settled RSS are in-process (`inproc`), as the Java arms, but Python has no heap-after-GC: settled = after `gc.collect()`."]
    for N in sorted({k[3] for k in npk}):
        out += [f"\n### N = {N} (raw vectors {N * 768 * 4 / 1048576.0:.1f} MiB = N x 768 x 4 bytes)\n", HDR, "|---|---|---|---|---|---|---|---|---|---|---|---|---|"]
        xs = []
        for (j, kind, T, n, dim), reps in sorted(cells.items(), key=lambda kv: (int(re.sub(r"\D", "", kv[0][1]) or 0), kv[0][2])):
            if j != "np" or n != N: continue
            for metric in ("cos", "dot"):
                out.append(rowline(kind, T, reps, metric))
                g = lambda k: med([r["res"].get(f"{metric}_{k}") for r in reps])
                xs.append(f"| {label_of(kind)} {metric} | {T} | {fmt(g('batch_p50_us'), 1)} | {fmt(g('score_us_per_query'), 1)} | {fmt(g('topk_us_per_query'), 1)} | {fmt(g('score_gbps'), 2)} | {fmt(g('lat_p99_us'), 1)} | {fmt(g('ref_overlap10'), 4)} |")
        out += ["", "| arm | threads | batch p50 us | score part us per query (matmul, cos scaling) | top-k part us per query | score GB/s (N x 768 x 4 bytes of the base per batch / score time) | p99 us per query | overlap of top-10 with the float64 reference (first 10 queries) |", "|---|---|---|---|---|---|---|---|"] + xs + [""]
        for jdk in sorted({k[0] for k in cells if k[0] != "np" and k[1] == "scalar" and k[3] == N}):
            ref = {r["rep"]: r["ids"] for r in cells.get((jdk, "scalar", 1, N, 768), [])}
            for (j, kind, T, n, dim), reps in sorted(cells.items()):
                if j != "np" or n != N or not ref: continue
                vals = []
                for r in reps:
                    rr = ref.get(r["rep"])
                    if not rr: continue
                    ov = [len(r["ids"][("cos", i)] & rr[("cos", i)]) / 10.0 for i in range(50) if ("cos", i) in r["ids"] and ("cos", i) in rr]
                    if ov: vals.append(statistics.mean(ov))
                if vals: out.append(f"- {kind} T{T} cos: mean overlap of top-10 with the JDK {jdk} scalar cosine arm (same rep) over the first 50 queries, per rep: {', '.join(f'{v:.4f}' for v in vals)} (1.0 up to float32 ties)")
if bad: out += ["\n## Cells without CHECK ok (kept on disk, not in the tables)\n"] + [f"- {b}" for b in bad]
open(f"{O}/score.md", "w").write("\n".join(out) + "\n"); print("\n".join(out[:12])); print(f"score.md written, {len(cells)} cell groups, {len(bad)} bad")
