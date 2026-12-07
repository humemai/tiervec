"""scale_report.py: the fix2 reading of the rules S1 and S2 (README, "Scale and resource rules"), by script, from the rows tagged own-vector-20261107-fix2.

    uv run --no-project python -I scale_report.py [--results DIR] [--out FILE]      DIR default ~/build-scratch/own-vector-20261107/results
    uv run --no-project python -I scale_report.py --selftest

S2: every flat fix2 row has reload_equal true and reload_recall10 equal to recall10 at 4 decimals; 10 flat recall rows per dataset (1 NONE, 5 SQ8, 4 BINARY); a recall_fail row is a failure.
S1: at 1M the graph tier reaches recall@10 >= 0.95 at some efSearch (fp32 and sq8 variants separately); flat F1 re-read (exact 1.0, SQ8 >= 0.99, binary >= 0.95).
Then the 100k against 1M table of the same configurations (descriptive; the ratios are scaling observations at n=1, not speed claims, DECISIONS #240).
A dataset with no fix2 rows is "not run", which is neither a pass nor a failure. Only the newest row of a configuration is used.
"""
import json
import sys
import tempfile
from pathlib import Path

TAG = "own-vector-20261107-fix2"
RESULTS = Path("~/build-scratch/own-vector-20261107/results")
FAMILIES = [("sift128", "sift128m"), ("dbpedia1536", "dbpedia1536m")]
FLAT_DATASETS = ["sift128", "dbpedia768", "dbpedia1536", "sift128m", "dbpedia1536m"]
FLAT_EXPECTED = 10


def load(dirpath):
    rows = {"recall": [], "recall_fail": []}
    for name in rows:
        p = Path(dirpath) / (name + ".jsonl")
        if not p.exists():
            continue
        for line in p.read_text().splitlines():
            if not line.strip():
                continue
            r = json.loads(line)
            if r.get("cmd") == name and r.get("harness") == TAG:
                rows[name].append(r)
    return rows


def latest(rows):
    """the newest row of every configuration (file order)"""
    d = {}
    for r in rows:
        d[(r["dataset"], r["index"], r.get("ctor", ""), r.get("sweep_key", ""), r.get("sweep_val", ""))] = r
    return list(d.values())


def reload_ok(r):
    if r.get("reload_equal") is not True:
        return False
    try:
        return round(float(r["recall10"]) * 1e4) == round(float(r["reload_recall10"]) * 1e4)
    except (KeyError, TypeError, ValueError):
        return False


def report_s2(rows):
    out, ok = [], True
    flat = {}
    for r in latest(rows["recall"]):
        if r["index"] == "flat":
            flat.setdefault(r["dataset"], []).append(r)
    for ds in FLAT_DATASETS:
        rs = flat.get(ds, [])
        nfail = sum(1 for f in rows["recall_fail"] if f["dataset"] == ds)
        if not rs and not nfail:
            out.append("S2 %s: not run" % ds)
            continue
        bad = [r for r in rs if not reload_ok(r)]
        if nfail or bad:
            ok = False
            out.append("S2 %s: FAIL (%d recall_fail rows, %d rows without an equal reload)" % (ds, nfail, len(bad)))
        elif len(rs) != FLAT_EXPECTED:
            ok = False
            out.append("S2 %s: MISSING (%d of %d rows)" % (ds, len(rs), FLAT_EXPECTED))
        else:
            out.append("S2 %s: ok (%d rows, every reload equal at 4 decimals)" % (ds, len(rs)))
    return out, ok


def first_reaching(rs, thr, key):
    for r in sorted(rs, key=key):
        if r["recall10"] >= thr:
            return r
    return None


def report_s1(rows):
    out, ok = [], True
    rs = latest(rows["recall"])
    for ds in ("sift128m", "dbpedia1536m"):
        g = [r for r in rs if r["dataset"] == ds and r["index"] == "graph"]
        f = [r for r in rs if r["dataset"] == ds and r["index"] == "flat"]
        if not g and not f:
            out.append("S1 %s: not run" % ds)
            continue
        for variant in sorted({r["ctor"] for r in g}):
            vr = [r for r in g if r["ctor"] == variant]
            hit = first_reaching(vr, 0.95, lambda r: float(r["sweep_val"]))
            label = "graph %s" % (variant or "fp32")
            if hit is None:
                ok = False
                out.append("S1 %s %s: recall@10 >= 0.95 NOT REACHED (best %.4f at efSearch %s): FAIL for this variant" % (ds, label, max(r["recall10"] for r in vr), max(vr, key=lambda r: r["recall10"])["sweep_val"]))
            else:
                out.append("S1 %s %s: recall@10 >= 0.95 at efSearch %s (recall %.4f, p50 %.1f us, p99 %.1f us, build %.1f s)" % (ds, label, hit["sweep_val"], hit["recall10"], hit["p50_us"], hit["p99_us"], hit["build_s"]))
        for quant, thr in (("NONE", 0.9999), ("SQ8", 0.99), ("BINARY", 0.95)):
            q = [r for r in f if r["ctor"].startswith("quant=" + quant)]
            if not q:
                continue
            hit = first_reaching(q, thr, lambda r: r["p50_us"])
            out.append("F1 %s flat %s: %s (best recall %.4f)" % (ds, quant, ("reaches %.4f" % thr) if hit else "does NOT reach %.4f" % thr, max(r["recall10"] for r in q)))
    return out, ok


def fmt(v, spec="%.4g"):
    return "null" if v is None else spec % v


def ratio(a, b):
    return "null" if a is None or b is None or a == 0 else "%.2f" % (b / a)


def report_compare(rows):
    rs = latest(rows["recall"])
    idx = {(r["dataset"], r["index"], r.get("ctor", ""), r.get("sweep_key", ""), r.get("sweep_val", "")): r for r in rs}
    out = ["| index | ctor | sweep | recall 100k | recall 1M | p50 us 100k | p50 us 1M | p50 x | p99 x | build_s x | rss anon after build MB 100k | 1M | disk MB 100k | 1M | reopen load s 100k | 1M |",
           "|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|"]
    n = 0
    for small, big in FAMILIES:
        for (ds, index, ctor, sk, sv), b in sorted(idx.items(), key=lambda kv: (kv[0][1], kv[0][2], kv[0][4])):
            if ds != big:
                continue
            a = idx.get((small, index, ctor, sk, sv))
            if a is None:
                continue
            n += 1
            out.append("| %s | %s | %s | %s | %s | %s | %s | %s | %s | %s | %s | %s | %s | %s | %s | %s |" % (
                index, ctor or "-", ("%s=%s" % (sk, sv)) if sk else "-", fmt(a["recall10"], "%.4f"), fmt(b["recall10"], "%.4f"), fmt(a["p50_us"]), fmt(b["p50_us"]),
                ratio(a["p50_us"], b["p50_us"]), ratio(a["p99_us"], b["p99_us"]), ratio(a["build_s"], b["build_s"]),
                fmt(a.get("rss_after_build_anon_mb")), fmt(b.get("rss_after_build_anon_mb")), fmt(a.get("disk_mb")), fmt(b.get("disk_mb")), fmt(a.get("reopen_load_s")), fmt(b.get("reopen_load_s"))))
    if n == 0:
        out.append("| no pair of a 100k and a 1M fix2 row yet | | | | | | | | | | | | | | | |")
    out.append("")
    out.append("Descriptive, n=1 per configuration: a x column is the large set over the 100k set (sift128m: 1000000 vectors, 10x; dbpedia1536m: 999000 vectors, 9.99x, the 1M-vector dataset minus its held-out queries, amendment 2); no claim without the DECISIONS #240 repetitions. null = not measured (graph has no serializer).")
    return out


def report(dirpath):
    rows = load(dirpath)
    s2, ok2 = report_s2(rows)
    s1, ok1 = report_s1(rows)
    lines = ["# Scale and resource report (fix2 rows of %s)" % dirpath, "", "## S2: the reload equals the original", ""] + s2 + ["", "## S1: the graph tier at 1M, and F1 re-read", ""] + s1
    lines += ["", "## 100k against 1M, same configuration", ""] + report_compare(rows)
    lines += ["", "S2 %s, S1 %s (a dataset that was not run counts for neither)" % ("OK" if ok2 else "FAIL", "OK" if ok1 else "FAIL")]
    return lines, ok1 and ok2


def selftest():
    fails = []

    def check(name, cond, detail=""):
        print(("PASS " if cond else "FAIL ") + name + ("" if cond else " " + detail))
        if not cond:
            fails.append(name)

    def row(ds, index, ctor, sk="", sv="", rec=1.0, rrec=None, eq=True, p50=100.0, p99=200.0, build=1.0, tag=TAG, **extra):
        r = {"cmd": "recall", "dataset": ds, "index": index, "ctor": ctor, "sweep_key": sk, "sweep_val": sv, "recall10": rec, "reload_recall10": rec if rrec is None else rrec, "reload_equal": eq,
             "p50_us": p50, "p99_us": p99, "build_s": build, "harness": tag}
        r.update(extra)
        return r

    def flat_rows(ds, **kw):
        cs = ["quant=NONE"] + ["quant=SQ8,rerankFactor=%d" % x for x in (1, 5, 20, 100, 500)] + ["quant=BINARY,rerankFactor=%d" % x for x in (10, 50, 200, 500)]
        return [row(ds, "flat", c, **kw) for c in cs]

    with tempfile.TemporaryDirectory() as td:
        def write(recall, fail=()):
            (Path(td) / "recall.jsonl").write_text("\n".join(json.dumps(r) for r in [{"cmd": "header"}] + list(recall)) + "\n")
            (Path(td) / "recall_fail.jsonl").write_text("\n".join(json.dumps(r) for r in fail) + ("\n" if fail else ""))

        write(flat_rows("sift128"))
        s2, ok = report_s2(load(td))
        check("S2: ten equal rows are ok", ok and "S2 sift128: ok" in s2[0])
        check("S2: the other datasets are 'not run', not a failure", s2[1] == "S2 dbpedia768: not run")
        rs = flat_rows("sift128")
        rs[3]["reload_recall10"] = 0.9
        write(rs)
        s2, ok = report_s2(load(td))
        check("S2: one reload recall that differs is FAIL", (not ok) and "FAIL (0 recall_fail rows, 1 rows" in s2[0])
        rs = flat_rows("sift128")
        rs[2]["reload_equal"] = None
        write(rs)
        check("S2: reload_equal null on a flat row is FAIL", not report_s2(load(td))[1])
        write(flat_rows("sift128")[:9])
        s2, ok = report_s2(load(td))
        check("S2: nine rows are MISSING", (not ok) and "MISSING (9 of 10" in s2[0])
        write(flat_rows("sift128"), fail=[{"cmd": "recall_fail", "dataset": "sift128", "harness": TAG}])
        check("S2: a recall_fail row is FAIL", not report_s2(load(td))[1])
        write(flat_rows("sift128", tag="own-vector-20261107-fix2-test") + flat_rows("dbpedia768", tag=None))
        check("S2: rows with another tag or none are ignored", report_s2(load(td))[0][0] == "S2 sift128: not run")
        a = row("sift128", "flat", "quant=NONE", rec=0.99996, rrec=0.99998)
        check("reload_ok: 0.99996 and 0.99998 are both 1.0000 at 4 decimals", reload_ok(a))
        check("reload_ok: 0.9999 and 1.0 are not equal", not reload_ok(row("sift128", "flat", "quant=NONE", rec=0.9999, rrec=1.0)))

        g = [row("sift128m", "graph", "", "efSearch", str(e), rec=r) for e, r in ((20, 0.90), (50, 0.94), (100, 0.96), (200, 0.98), (400, 0.99))]
        g += [row("sift128m", "graph", "sq8=true", "efSearch", str(e), rec=r) for e, r in ((20, 0.80), (50, 0.85), (100, 0.9), (200, 0.93), (400, 0.94))]
        write(g)
        s1, ok = report_s1(load(td))
        check("S1: fp32 reaches 0.95 at efSearch 100", any("graph fp32: recall@10 >= 0.95 at efSearch 100" in x for x in s1))
        check("S1: sq8 never reaches 0.95 and the verdict fails", any("sq8=true: recall@10 >= 0.95 NOT REACHED (best 0.9400 at efSearch 400)" in x for x in s1) and not ok)

        write([row("sift128", "graph", "", "efSearch", "100", rec=0.97, p50=200.0, p99=300.0, build=30.0, rss_after_build_anon_mb=100.0),
               row("sift128m", "graph", "", "efSearch", "100", rec=0.96, p50=1000.0, p99=1500.0, build=450.0, rss_after_build_anon_mb=900.0)])
        cmp_lines = report_compare(load(td))
        check("compare: p50 ratio 5.00, p99 ratio 5.00, build ratio 15.00", any("| 5.00 | 5.00 | 15.00 |" in x for x in cmp_lines), "\n".join(cmp_lines))
        check("compare: a missing reading prints null", any("| null | null |" in x for x in cmp_lines))
        write([])
        check("compare: no pair prints the placeholder line", any("no pair of a 100k and a 1M fix2 row yet" in x for x in report_compare(load(td))))
    print("SCALE REPORT SELFTEST failures=%d" % len(fails))
    return 1 if fails else 0


def main(argv):
    if argv == ["--selftest"]:
        return selftest()
    d, out, i = RESULTS, None, 0
    while i < len(argv):
        if argv[i] == "--results":
            d = Path(argv[i + 1]); i += 2
        elif argv[i] == "--out":
            out = Path(argv[i + 1]); i += 2
        else:
            raise SystemExit("usage: scale_report.py [--results DIR] [--out FILE] | --selftest")
    lines, ok = report(d)
    text = "\n".join(lines) + "\n"
    if out is not None:
        out.write_text(text)
    print(text)
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
