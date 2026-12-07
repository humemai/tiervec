#!/usr/bin/env python3
"""REMOVE WHEN: the exact-vs-graph-memory-profile-20261106 study is reported or dropped. score.py OUTDIR...: OUTDIR/r<rep>/<pkg>-d<dim>-n<N>/<mode>-<arm>/{run.txt,sc/sidecar.summary} -> OUTDIR/score.md (one table per package, dimension and size).
Descriptive only (README: information study, NO verdict, no speed claim). Medians over reps with [min, max]; packages never pooled; every figure is generated from the files (DECISIONS #240 point 9).
Definitions (README "Memory definitions"): floor = in-process RSS settled at phase engine_up (engine started, no database); marginal = a settled RSS minus that floor; bytes per vector = marginal / N;
overhead over raw = marginal / (N x dim x 4). Stdlib only: `uv run --no-project python -I score.py OUTDIR...`."""
import glob, os, re, statistics, sys

def med(v):
    v = [x for x in v if x is not None]
    return (statistics.median(v), min(v), max(v), len(v)) if v else None
def fmt(t, nd=1):
    return "-" if t is None else f"{t[0]:.{nd}f} [{t[1]:.{nd}f}, {t[2]:.{nd}f}]"

def parse(d):
    t = open(f"{d}/run.txt", errors="replace").read()
    if not re.search(r"^CHECK ok", t, re.M): return None
    ph = {}
    for line in re.findall(r"^PHASE .*$", t, re.M):
        f = line.split(); ph[f[1]] = {f[i]: float(f[i + 1]) for i in range(2, len(f) - 1, 2) if re.match(r"^-?[\d.]+$", f[i + 1])}
    res = {a: float(b) for a, b in re.findall(r"^RESULT (\S+) (\S+)", t, re.M)}
    info = " ".join(re.findall(r"^INFO cell .*$", t, re.M)); sc = {}
    if os.path.exists(f"{d}/sc/sidecar.summary"): sc = dict(kv.split("=", 1) for kv in open(f"{d}/sc/sidecar.summary").read().split() if "=" in kv)
    return {"ph": ph, "res": res, "info": info, "sc": sc}

def mb(x): return None if x is None else x / 1024.0
def g(c, p, k): return None if c is None else mb(c["ph"].get(p, {}).get(k))
def marg(c, p, k="vmrss_kb"):
    a, f = g(c, p, k), g(c, "engine_up", "vmrss_kb")
    return None if a is None or f is None else a - f

out = ["# exact-vs-graph-memory-profile-20261106: score (information only, NO verdict)\n"]; bad = []
for O in sys.argv[1:]:
    O = os.path.abspath(O); groups = {}
    for run in glob.glob(f"{O}/r*/*-d*-n*/*/run.txt"):
        d = os.path.dirname(run); m = re.match(r".*/r(\d+)/(\w+)-d(\d+)-n(\d+)/(\w+)-(\w)$", d)
        if not m: continue
        c = parse(d)
        if c is None: bad.append(d); continue
        groups.setdefault((m[2], int(m[3]), int(m[4])), {}).setdefault((m[5], m[6]), []).append(c)
    for (pkg, dim, N), cs in sorted(groups.items()):
        raw = N * dim * 4 / 1048576.0
        first = next(iter(cs.values()))[0]["info"]
        out += [f"\n## {pkg}, {dim}-d, N = {N} (raw vectors N x d x 4 = {raw:.1f} MiB; stage `{os.path.basename(O)}`)\n", f"`{first[:330]}`\n",
                "| cell | n | marginal RSS settled after open+warm MiB | marginal settled after queries MiB | bytes per vector | overhead over raw (x) | peak RSS in queries MiB | anon / file settled MiB | PSS peak MiB (sidecar) | q p50 ms | db dir on disk MiB (apparent / allocated, after close) |", "|---|---|---|---|---|---|---|---|---|---|---|"]
        for (mode, arm), reps in sorted(cs.items()):
            if mode != "query": continue
            q = lambda f: med([f(c) for c in reps])
            ds = [c for (m_, a_), r in cs.items() if m_ == "build" and a_ == ("X" if arm == "X" else "G") for c in r]
            out.append(f"| query {arm} | {len(reps)} | {fmt(q(lambda c: marg(c, 'warmed')), 1)} | {fmt(q(lambda c: marg(c, 'queried')), 1)} | {fmt(q(lambda c: None if marg(c, 'queried') is None else marg(c, 'queried') * 1048576.0 / N), 0)} | {fmt(q(lambda c: None if marg(c, 'queried') is None else marg(c, 'queried') / raw), 2)} | {fmt(q(lambda c: g(c, 'query_end', 'vmhwm_kb')), 0)} | {fmt(q(lambda c: g(c, 'queried', 'rssanon_kb')), 0)} / {fmt(q(lambda c: g(c, 'queried', 'rssfile_kb')), 0)} | {fmt(q(lambda c: float(c['sc']['pss_peak_mib']) if c['sc'].get('pss_peak_mib', 'NA') != 'NA' else None), 0)} | {fmt(q(lambda c: c['res'].get('q_p50_ms')), 2)} | {fmt(med([c['ph'].get('closed', {}).get('disk_apparent_mb') for c in ds]), 0)} / {fmt(med([c['ph'].get('closed', {}).get('disk_alloc_mb') for c in ds]), 0)} |")
        out += ["", "| build cell | n | load s | graph build s | peak RSS during load MiB | peak RSS during graph build MiB | marginal settled after build MiB | bytes per vector | overhead over raw (x) | disk apparent / allocated MiB (peak, sidecar) | PSS peak MiB (sidecar) |", "|---|---|---|---|---|---|---|---|---|---|---|"]
        for (mode, arm), reps in sorted(cs.items()):
            if mode != "build": continue
            q = lambda f: med([f(c) for c in reps])
            out.append(f"| build {arm} | {len(reps)} | {fmt(q(lambda c: c['res'].get('load_s')), 1)} | {fmt(q(lambda c: c['res'].get('build_s')), 1)} | {fmt(q(lambda c: g(c, 'load_end', 'vmhwm_kb')), 0)} | {fmt(q(lambda c: g(c, 'index_end', 'vmhwm_kb')), 0)} | {fmt(q(lambda c: marg(c, 'built')), 1)} | {fmt(q(lambda c: None if marg(c, 'built') is None else marg(c, 'built') * 1048576.0 / N), 0)} | {fmt(q(lambda c: None if marg(c, 'built') is None else marg(c, 'built') / raw), 2)} | {fmt(q(lambda c: float(c['sc']['disk_peak_mib']) if c['sc'].get('disk_peak_mib', 'NA') != 'NA' else None), 0)} | {fmt(q(lambda c: float(c['sc']['pss_peak_mib']) if c['sc'].get('pss_peak_mib', 'NA') != 'NA' else None), 0)} |")
        # recall of G against the exact X ids of the same rep (sanity link only)
        rec = []
        for run in sorted(glob.glob(f"{O}/r*/{pkg}-d{dim}-n{N}")):
            try:
                x = [set(map(int, l.split(","))) for l in open(f"{run}/query-X/ids.txt") if l.strip()]; gg = [set(map(int, l.split(","))) for l in open(f"{run}/query-G/ids.txt") if l.strip()]
                rec.append(statistics.mean(len(a & b) / 10.0 for a, b in zip(gg, x)))
            except OSError: pass
        if rec: out.append(f"\nSanity: mean overlap of the graph's top-10 with the exact scan's top-10 over the timed queries, per rep: {', '.join(f'{r:.4f}' for r in rec)} (recall@10, efSearch 100; not a quality claim).")
if bad: out += ["\n## Cells without CHECK ok (kept on disk, not in the tables)\n"] + [f"- {b}" for b in bad]
open(os.path.join(os.path.abspath(sys.argv[1]), "score.md"), "w").write("\n".join(out) + "\n"); print(f"score.md written: {len(out)} lines, {len(bad)} bad cells")
